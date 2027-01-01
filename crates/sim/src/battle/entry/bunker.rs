//! The vehicle keeps its identity, locomotor and weapons while parked.
//! The structure supplies the apron, wall animation and firing modifiers.
use super::{Battle, Order, TICKS_PER_SECOND};
use crate::battle::{
    Agent, CombatVisualKind, KIND_BASE, MOBILITY_LAND,
    abilities::UnitAbility,
    turret::{YAW_CIRCLE, turn_toward, yaw32_from_delta},
};

/// Shortest authored range that reaches a vehicle behind the walls. Weapons
/// for close combat cannot be aimed at it.
const SHELTER_REACH: i32 = 384;

/// A vehicle drawn between the walls of a tank bunker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BerthPose {
    pub vehicle: u32,
    /// Bearing of the hull.
    pub hull: u16,
    /// Bearing of the turret and the visual assembly of the active weapon.
    pub mount: Option<(u16, u16)>,
}

#[derive(Clone, Copy)]
pub(super) struct Track {
    unit: u32,
    building: u32,
    exiting: bool,
    start: u32,
    duration: u32,
    offset: (i16, i16),
}

impl Track {
    fn sample(self, now: u32) -> (i16, i16) {
        let paid = now.saturating_sub(self.start).min(self.duration);
        let d = i64::from(self.duration);
        let t = i64::from(paid);
        let project = |v, n| (i64::from(v) * n / (d * d)) as i16;
        if self.exiting {
            // Turn off the pad with a tangent along the outgoing lane.
            (
                project(self.offset.0, d * d - t * t),
                project(self.offset.1, (d - t) * (d - t)),
            )
        } else {
            (project(self.offset.0, t * d), project(self.offset.1, t * d))
        }
    }
}

pub(super) struct Departure {
    building: u32,
    unit: u32,
    lowered: Option<u32>,
    exit: (i32, i32),
    moving_until: Option<u32>,
    heading: u16,
}

impl Battle {
    /// The other half of an occupied bunker: the vehicle of a structure, or
    /// the structure around a vehicle.
    pub(in crate::battle) fn berth_peer(&self, ui: usize) -> Option<usize> {
        if !self.has_berth_tracks() {
            return None;
        }
        let peer = self.agents[ui].quarters.as_ref()?.berth_partner?;
        self.index_of(peer).filter(|&i| self.units[i].hp > 0)
    }

    /// The structure in the way of a shell aimed at `ui`: the target itself or
    /// the bunker around it. Such a target never moves away from its centre.
    pub(in crate::battle) fn struck_foundation(&self, ui: usize) -> Option<usize> {
        if self.units[ui].kind == KIND_BASE {
            Some(ui)
        } else {
            self.berth_peer(ui)
        }
    }

    /// A bunker and the vehicle inside stand on the same spot, and a warhead
    /// damages only one of them. The walls stop all warheads except those that
    /// penetrate a bunker. Either half takes full damage once the other is lost.
    pub(in crate::battle) fn bunker_spares(&self, ui: usize, penetrates: bool) -> bool {
        self.berth_peer(ui).is_some() && penetrates == (self.units[ui].kind == KIND_BASE)
    }

    /// Close combat, gas and explosives planted by hand do not work against a
    /// vehicle in a bunker.
    pub(in crate::battle) fn bunker_bars_weapon(
        &self,
        ti: usize,
        (traits, attacker): (&UnitAbility, &Agent),
        slot: u8,
        range_256: i32,
    ) -> bool {
        self.bunker_vehicle_link(ti).is_some()
            && (range_256 < SHELTER_REACH
                || attacker.ballistics[usize::from(slot)].sabotage_cursor
                || traits.psychedelic_slots & (1 << slot) != 0)
    }

    /// The infantryman would plant explosives on this vehicle if it stood in
    /// the open. A click inspects the vehicle instead of being refused.
    pub(in crate::battle) fn bunker_stops_planter(&self, ui: usize, ti: usize) -> bool {
        self.bunker_vehicle_link(ti).is_some()
            && self.candidate_weapon(ui, ti).is_some_and(|(slot, _, _)| {
                self.agents[ui].ballistics[usize::from(slot)].sabotage_cursor
            })
    }

    /// Temporal and lifting beams and airstrike markers work on the bunker
    /// when they are aimed at the vehicle inside.
    pub(in crate::battle) fn claims_bunker(&self, ui: usize) -> bool {
        let id = self.units[ui].id;
        let [primary, secondary] = [0, 1].map(|slot| self.warhead_effects(id, slot));
        primary.temporal
            || secondary.temporal
            || primary.is_locomotor
            || self.agents[ui].ballistics.iter().any(|gun| gun.designate)
    }

    /// The object that an attack on `target` is directed at.
    pub(in crate::battle) fn attack_subject(&self, ui: usize, target: u32) -> u32 {
        self.bunker_host(target)
            .filter(|_| self.claims_bunker(ui))
            .unwrap_or(target)
    }

    pub(super) fn bunker_goal(&self, ui: usize, ti: usize) -> (i32, i32) {
        let (u, b) = (self.units[ui], self.units[ti]);
        let (w, h) = self.footprint(b.id).map_or((1, 1), |f| (f.w, f.h));
        (u.x.clamp(b.x, b.x + w - 1), u.y.clamp(b.y, b.y + h - 1))
    }

    fn berth_offset(&self, ui: usize, ti: usize) -> (i16, i16) {
        let (u, b) = (self.units[ui], self.units[ti]);
        let (w, h) = self.footprint(b.id).map_or((1, 1), |f| (f.w, f.h));
        (
            ((b.x - u.x) * 256 + (w - 1) * 128) as i16,
            ((b.y - u.y) * 256 + (h - 1) * 128) as i16,
        )
    }

    fn start_berth_track(&mut self, ui: usize, ti: usize, exiting: bool) -> u32 {
        let offset = self.berth_offset(ui, ti);
        let speed = self.agents[ui].spec.map_or(0, |spec| spec.speed);
        let base = (speed.min(100) * 256 / 100).min(255);
        let pace = self.veteran_speed_at(ui).apply_u16(base);
        let diagonal = offset.0 != 0 && offset.1 != 0;
        let span = i32::from(offset.0.abs().max(offset.1.abs()));
        // The same seven-unit track samples as a full drive leg, truncated
        // at the geometric centre of the foundation.
        let cost =
            span * if diagonal && exiting {
                36
            } else if diagonal {
                32
            } else {
                24
            } * 7
                / 256;
        let duration = if pace != 0 {
            crate::battle::motion::track_budget(0, pace, cost, 0).0
        } else {
            self.unit_move_period(ui)
        };
        let unit = self.units[ui].id;
        let track = Track {
            unit,
            building: self.units[ti].id,
            exiting,
            start: self.tick,
            duration: u32::from(duration).max(1),
            offset,
        };
        let tracks = &mut self.entries.tracks;
        match tracks.binary_search_by_key(&unit, |t| t.unit) {
            Ok(i) => tracks[i] = track,
            Err(i) => tracks.insert(i, track),
        }
        self.agents[ui].motion.berthed = true;
        track.start.saturating_add(track.duration)
    }

    pub(super) fn clear_berth_track(&mut self, unit: u32) {
        let tracks = &mut self.entries.tracks;
        if let Ok(i) = tracks.binary_search_by_key(&unit, |t| t.unit) {
            let track = tracks.remove(i);
            self.leave_track(unit);
            self.cancel_lift(track.building, unit);
        }
    }

    fn leave_track(&mut self, unit: u32) {
        if let Some(i) = self.index_of(unit) {
            self.agents[i].motion.berthed = false;
        }
    }

    fn berth_track(&self, unit: u32) -> Option<Track> {
        let tracks = &self.entries.tracks;
        if tracks.is_empty() {
            return None;
        }
        Some(tracks[tracks.binary_search_by_key(&unit, |t| t.unit).ok()?])
    }

    // The gun has already detached when it drives out. Keep its visible
    // hull inside the wall layers only while its exit track is still live.
    pub(in crate::battle) fn leaving_berth(&self, unit: u32) -> Option<u32> {
        if self.entries.departures.is_empty() {
            return None;
        }
        let track = self.berth_track(unit)?;
        if !track.exiting {
            return None;
        }
        let host = self.units[self.index_of(track.building)?];
        let vehicle = self.units[self.index_of(unit)?];
        (host.hp > 0 && vehicle.hp > 0 && host.side == vehicle.side).then_some(host.id)
    }

    pub fn departing_vehicle(&self, building: u32) -> Option<BerthPose> {
        let unit = self
            .entries
            .departures
            .iter()
            .find(|d| d.building == building && d.moving_until.is_some())?
            .unit;
        if self.leaving_berth(unit) != Some(building) {
            return None;
        }
        self.berth_hull(unit)
    }

    fn clear_bunker_apron(&mut self, ui: usize, ti: usize) -> bool {
        let b = self.units[ti];
        let (w, h) = self.footprint(b.id).map_or((1, 1), |f| (f.w, f.h));
        let mut clear = true;
        for y in b.y..b.y + h {
            for x in b.x..b.x + w {
                let Some(c) = self.cell_index(x, y) else {
                    continue;
                };
                let Some(mark) = self.layer_mark(c, MOBILITY_LAND).checked_sub(1) else {
                    continue;
                };
                let i = mark as usize;
                if i == ui || i == ti {
                    continue;
                }
                clear = false;
                if self.unit_mobile(i) && matches!(self.agents[i].order, Order::Idle) {
                    let (dx, dy) = self.berth_offset(i, ti);
                    let yaw = yaw32_from_delta(-i32::from(dx), -i32::from(dy));
                    let start = crate::battle::infantry_scatter::scatter_octant(yaw);
                    if let Some((x, y)) = self.scatter_neighbor(i, Some(ti), start) {
                        self.agents[i].order = Order::Move { x, y };
                    }
                }
            }
        }
        clear
    }

    fn park_facing(&mut self, ui: usize, desired: u16) -> bool {
        let next = self.agents[ui].body.map_or(desired, |b| {
            if b.step32 == 0 {
                desired
            } else {
                turn_toward(b.yaw32, desired, b.step32)
            }
        });
        self.set_rolling_heading(ui, next);
        next == desired
    }

    pub(super) fn tick_berth(&mut self, ui: usize, ti: usize, i: usize) -> bool {
        let goal = self.bunker_goal(ui, ti);
        let u = self.units[ui];
        if (u.x, u.y) != goal {
            if self.entries.pending[i].landed.take().is_some() {
                self.clear_berth_track(u.id);
            }
            self.agents[ui].order = Order::Move {
                x: goal.0,
                y: goal.1,
            };
            return false;
        }
        if self.agents[ui].move_cooldown != 0 {
            return false;
        }
        self.agents[ui].order = Order::Idle;
        let Some(landed) = self.entries.pending[i].landed else {
            self.clear_bunker_apron(ui, ti);
            self.entries.pending[i].landed = Some(self.tick);
            return false;
        };
        let age = self.tick.saturating_sub(landed);
        if age < TICKS_PER_SECOND {
            return false;
        }
        let Some(track) = self.berth_track(u.id) else {
            if !self.clear_bunker_apron(ui, ti) {
                self.entries.pending[i].landed = Some(self.tick);
                return false;
            }
            let (dx, dy) = self.berth_offset(ui, ti);
            let ready =
                (dx, dy) == (0, 0) || self.park_facing(ui, yaw32_from_delta(dx.into(), dy.into()));
            if ready && age >= 2 * TICKS_PER_SECOND && age % TICKS_PER_SECOND == 0 {
                self.start_berth_track(ui, ti, false);
            }
            return false;
        };
        let parked = self.tick.saturating_sub(track.start);
        if parked < track.duration.max(TICKS_PER_SECOND) {
            return false;
        }
        // The bunker starts lifting its walls on one mission visit. The next
        // visit commits the crew and clears the vehicle's selection. Its
        // weapon and orders stay independent throughout the lift.
        let building = self.units[ti].id;
        if let Some(q) = self.agents[ti].quarters.as_ref()
            && q.raising_with == Some(u.id)
        {
            return q
                .facility_start
                .is_some_and(|start| self.tick.saturating_sub(start) >= TICKS_PER_SECOND);
        }
        if self.park_facing(ui, YAW_CIRCLE / 2)
            && parked >= 2 * TICKS_PER_SECOND
            && parked.is_multiple_of(TICKS_PER_SECOND)
        {
            for (index, peer) in [(ti, u.id), (ui, building)] {
                if let Some(q) = self.agents[index].quarters.as_mut() {
                    q.raising_with = Some(peer);
                    q.facility_start = Some(self.tick);
                }
            }
        }
        false
    }

    fn cancel_lift(&mut self, building: u32, unit: u32) {
        for (id, peer) in [(building, unit), (unit, building)] {
            if let Some(i) = self.index_of(id)
                && let Some(q) = self.agents[i].quarters.as_mut()
                && q.raising_with == Some(peer)
            {
                q.raising_with = None;
                q.facility_start = None;
            }
        }
    }

    pub(in crate::battle) fn berth_samples(&self, id: u32) -> Option<[(i16, i16); 2]> {
        let track = self.berth_track(id)?;
        Some([self.tick, self.tick.saturating_add(1)].map(|now| track.sample(now)))
    }

    pub fn bunker_lowering(&self, id: u32) -> Option<u32> {
        let start = self
            .entries
            .departures
            .iter()
            .find(|d| d.building == id)?
            .lowered?;
        Some(self.tick.saturating_sub(start))
    }

    pub(super) fn request_departure(&mut self, ti: usize, unit: u32) -> bool {
        let b = self.units[ti];
        if self.entries.departures.iter().any(|d| d.building == b.id) {
            return false;
        }
        let (w, h) = self.footprint(b.id).map_or((1, 1), |f| (f.w, f.h));
        let goal = (b.x - 1, b.y + h / 2);
        let exit = if self.terrain_passable(goal.0, goal.1, MOBILITY_LAND)
            && self
                .cell_index(goal.0, goal.1)
                .is_some_and(|c| self.layer_mark(c, MOBILITY_LAND) == 0)
        {
            goal
        } else if let Some(cell) = self.first_entry_perimeter_free(b.x, b.y, w, h, MOBILITY_LAND) {
            cell
        } else {
            return false;
        };
        self.entries.departures.push(Departure {
            building: b.id,
            unit,
            lowered: None,
            exit,
            moving_until: None,
            heading: yaw32_from_delta(
                exit.0 - exit.0.clamp(b.x, b.x + w - 1),
                exit.1 - exit.1.clamp(b.y, b.y + h - 1),
            ),
        });
        true
    }

    fn unlink_berth(&mut self, building: u32, vehicle: u32) {
        for (id, partner) in [(building, vehicle), (vehicle, building)] {
            if let Some(i) = self.index_of(id)
                && let Some(q) = self.agents[i].quarters.as_mut()
                && q.berth_partner == Some(partner)
            {
                q.berth_partner = None;
                q.facility_start = None;
            }
        }
    }

    pub(super) fn tick_departures(&mut self) {
        // Only active tracks need inspection. Never scan the world for docked units.
        for n in (0..self.entries.tracks.len()).rev() {
            let t = self.entries.tracks[n];
            if t.exiting {
                continue;
            }
            if let (Some(a), Some(b)) = (self.index_of(t.unit), self.index_of(t.building))
                && self.units[a].side == self.units[b].side
                && self.units[a].hp > 0
                && self.units[b].hp > 0
            {
                continue;
            }
            self.cancel_lift(t.building, t.unit);
            self.unlink_berth(t.building, t.unit);
            self.entries.tracks.remove(n);
            self.leave_track(t.unit);
        }

        let mut i = 0;
        while i < self.entries.departures.len() {
            let d = &self.entries.departures[i];
            let (building, unit, exit) = (d.building, d.unit, d.exit);
            if let Some(until) = d.moving_until {
                if let Some(ui) = self.index_of(unit)
                    && let Some(track) = self.berth_track(unit)
                {
                    let age = self.tick.saturating_sub(track.start).min(track.duration);
                    let arc = i32::from(d.heading) - i32::from(YAW_CIRCLE / 2);
                    let yaw = i32::from(YAW_CIRCLE / 2) + arc * age as i32 / track.duration as i32;
                    self.set_rolling_heading(ui, yaw as u16);
                }
                if self.tick < until {
                    i += 1;
                    continue;
                }
                self.clear_berth_track(unit);
                if let Some(ui) = self.index_of(unit)
                    && matches!(self.agents[ui].order, Order::Idle)
                {
                    self.agents[ui].order = Order::Move {
                        x: exit.0,
                        y: exit.1,
                    };
                }
            } else if let Some(ti) = self.index_of(building)
                && let Some(ui) = self.index_of(unit)
                && self.bunker_vehicle_link(ui) == Some(building)
            {
                let b = self.units[ti];
                let (w, h) = self.footprint(b.id).map_or((1, 1), |f| (f.w, f.h));
                let pad = (
                    exit.0.clamp(b.x, b.x + w - 1),
                    exit.1.clamp(b.y, b.y + h - 1),
                );
                self.ensure_occupancy();
                let u = self.units[ui];
                if let (Some(from), Some(to)) =
                    (self.cell_index(u.x, u.y), self.cell_index(pad.0, pad.1))
                    && from != to
                {
                    let prior = self.layer_mark(to, MOBILITY_LAND);
                    if prior != 0 && prior != ti as u32 + 1 {
                        i += 1;
                        continue;
                    }
                    self.occ_vacate_ground(from, MOBILITY_LAND, ui as u32 + 1);
                    if prior != 0 {
                        self.occ_covered.insert(to, prior);
                    }
                    self.set_layer_mark(to, MOBILITY_LAND, ui as u32 + 1);
                    (self.units[ui].x, self.units[ui].y) = pad;
                }
                self.agents[ui].order = Order::Idle;
                self.unlink_berth(building, unit);
                self.entries.departures[i].lowered = Some(self.tick);
                if let Some(q) = self.agents[ti].quarters.as_mut() {
                    q.facility_start = Some(self.tick);
                }
                self.emit_visual(
                    ti,
                    CombatVisualKind::BunkerWalls {
                        raised: false,
                        vehicle: unit,
                    },
                );
                let until = self.start_berth_track(ui, ti, true);
                self.entries.departures[i].moving_until = Some(until);
                i += 1;
                continue;
            }
            self.entries.departures.remove(i);
        }
    }
}
