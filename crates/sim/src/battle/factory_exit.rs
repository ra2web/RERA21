//! Vehicle production exits, with separate apron and vertical launch paths.
//! The delivery owns the lane up to the door. Normal movement takes over outside.

use super::{
    Battle, KIND_BASE, KIND_TANK, MOBILITY_AMPHIBIOUS, MOBILITY_LAND, Order, Unit, idle_agent,
    infantry_scatter::scatter_delta, maneuvers::Maneuver,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LaneStage {
    OpenDoor,
    ClearBib,
    AwaitDeployment,
    Drive,
}

/// One in-progress factory delivery (sparse; sorted by `producer`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct FactoryExit {
    pub producer: u32,
    pub vehicle: u32,
    pub start_tick: u32,
    pub delay: u32,
    pub end_x: i32,
    pub lane_y: i32,
    pub start_x: i32,
    pub mode: u8,
    pub unload_rate: u32,
    pub visit: u32,
    stage: LaneStage,
    ramp: Option<Ramp>,
    /// Initial roof heading or a parking destination awaiting a clear path.
    /// A direct player order cancels this transfer.
    pending_goal: Option<(i32, i32)>,
    /// Optional post-door rally; `i32::MIN` means none.
    pub rally_x: i32,
    pub rally_y: i32,
}

/// How a producer hands over one finished vehicle.
struct Handover {
    producer: u32,
    /// Column where the lane ends.
    end_x: i32,
    /// Ticks before the vehicle leaves.
    delay: u32,
    /// Ticks between two visits of the door controller, or zero without a door.
    unload_rate: u32,
    /// Holding position on the exit ramp. Other lanes start at the unit's cell.
    rest: Option<[i16; 3]>,
}

/// The forced drive follows the producer, independently of the holding pose.
/// Longitudinal and lateral travel in leptons, measured back from the door.
/// One track sample advances ten leptons out and one across. The final
/// alignment sample straightens the hull before regular movement takes over.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Ramp {
    rest: [i16; 3],
    paid: u16,
    pace: u16,
}

impl Ramp {
    const RUN: i32 = 680;
    const STEP: i32 = 10;
    const COST: i32 = 7;
    const ALIGN: i32 = Self::RUN / Self::STEP + 1;

    fn complete(paid: u16) -> bool {
        i32::from(paid) > Self::ALIGN * Self::COST
    }

    fn position(paid: u16) -> (i32, i32) {
        if Self::complete(paid) {
            return (0, 0);
        }
        let travel = i32::from(paid);
        let x = (travel * Self::STEP / Self::COST - Self::RUN).min(0);
        let y = (travel / Self::COST - Self::ALIGN).min(-1);
        (x, y)
    }
}

impl Battle {
    pub(super) fn stamp_factory_exits(&self, stamp: &mut super::SyncStamp) {
        stamp.word(self.factory_exits.len() as u32);
        for e in &self.factory_exits {
            for n in [
                e.producer,
                e.vehicle,
                e.start_tick,
                e.delay,
                e.unload_rate,
                e.visit,
                u32::from(e.mode),
                e.stage as u32,
            ] {
                stamp.word(n);
            }
            stamp.point((e.start_x, e.lane_y));
            stamp.word(e.end_x as u32);
            stamp.point((e.rally_x, e.rally_y));
            stamp.word(u32::from(e.pending_goal.is_some()));
            if let Some(goal) = e.pending_goal {
                stamp.point(goal);
            }
            stamp.word(u32::from(e.ramp.is_some()));
            if let Some(ramp) = e.ramp {
                for n in ramp.rest {
                    stamp.word(n as u32);
                }
                stamp.word(u32::from(ramp.paid));
            }
        }
    }

    fn ramp_at(&self, ui: usize) -> Option<(&FactoryExit, Ramp)> {
        let producer = self.agents[ui].factory_producer?;
        let e = self.factory_exit_by_producer(producer)?;
        Some((e, e.ramp?))
    }

    pub(super) fn ramp_height(&self, ui: usize) -> i32 {
        self.ramp_at(ui).map_or(0, |(_, r)| i32::from(r.rest[2]))
    }

    pub(super) fn ramp_offsets(&self, ui: usize) -> Option<[(i16, i16); 2]> {
        let (e, r) = self.ramp_at(ui)?;
        if r.paid == 0 {
            return Some([(r.rest[0], r.rest[1]); 2]);
        }
        let u = self.units[ui];
        let at = |paid| {
            let (x, y) = Ramp::position(paid);
            let x = x.max((e.start_x - e.end_x) * 256 - 128);
            ((x + (e.end_x - u.x) * 256) as i16, y as i16)
        };
        let now = at(r.paid);
        let next = at(r.paid.saturating_add(r.pace));
        Some([now, next])
    }

    /// Mark a reserved living kind-2 footprint as a bib apron factory.
    /// Easternmost column stays clear of structure occupancy (vehicles may pass)
    /// while placement still rejects that column via footprint / apron checks.
    pub fn set_factory_apron(&mut self, id: u32) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 || self.units[ui].kind != KIND_BASE {
            return false;
        }
        let Some(fp) = self.footprint(id) else {
            return false;
        };
        if fp.w <= 0 || fp.h <= 0 {
            return false;
        }
        if self.register_factory_apron(id) {
            self.repaint_footprint(ui, (fp.w, fp.h), (fp.w, fp.h));
            if fp.w > 1 {
                self.discard_marches();
            }
        }
        true
    }

    /// Record apron ownership once. The caller repaints the entire site
    /// after committing its dimensions and door configuration.
    pub(super) fn register_factory_apron(&mut self, id: u32) -> bool {
        let Err(pos) = self.factory_aprons.binary_search(&id) else {
            return false;
        };
        self.factory_aprons.insert(pos, id);
        true
    }

    /// Exact-cell ground factory exit. `unit.x/y` is the lane start; `end_x` is the door.
    /// The start is exact. An idle ally may be asked to vacate the door.
    /// An explicit rally takes precedence over automatic parking.
    pub fn spawn_factory_vehicle(
        &mut self,
        unit: Unit,
        mode: u8,
        producer: u32,
        end_x: i32,
        delay: u32,
        rally: Option<(i32, i32)>,
    ) -> bool {
        self.spawn_factory_vehicle_timed(unit, mode, producer, end_x, (delay, 0), rally)
    }

    /// The door controller checks its lane on unload visits. A zero rate
    /// admits direct deliveries with only a deployment delay.
    pub fn spawn_factory_vehicle_timed(
        &mut self,
        unit: Unit,
        mode: u8,
        producer: u32,
        end_x: i32,
        (delay, unload_rate): (u32, u32),
        rally: Option<(i32, i32)>,
    ) -> bool {
        if !self.factory_spawn_mode_ok(mode) {
            return false;
        }
        let handover = Handover {
            producer,
            end_x,
            delay,
            unload_rate,
            rest: None,
        };
        self.spawn_factory_product(unit, mode, handover, rally)
    }

    /// A configured ground producer holds its product at ExitCoord. Its exit
    /// track ends at the middle of the last foundation column. Bib controls
    /// passability of that column, not the direction of travel.
    pub fn spawn_factory_vehicle_on_ramp(
        &mut self,
        unit: Unit,
        mode: u8,
        producer: u32,
        rest: [i16; 3],
        (delay, unload_rate): (u32, u32),
        rally: Option<(i32, i32)>,
    ) -> bool {
        let Some(pi) = self.index_of(producer) else {
            return false;
        };
        let Some(fp) = self.footprint(producer) else {
            return false;
        };
        if !self.factory_spawn_mode_ok(mode) {
            return false;
        }
        let handover = Handover {
            producer,
            end_x: self.units[pi].x + fp.w - 1,
            delay,
            unload_rate,
            rest: Some(rest),
        };
        self.spawn_factory_product(unit, mode, handover, rally)
    }

    /// Reserve the launch cell inside the producer. The aircraft starts
    /// on the ground and acquires an air slot only at actual liftoff.
    pub fn spawn_factory_aircraft(
        &mut self,
        unit: Unit,
        producer: u32,
        delay: u32,
        unload_rate: u32,
        destination: (i32, i32),
    ) -> bool {
        if !self.in_bounds(destination.0, destination.1) {
            return false;
        }
        let handover = Handover {
            producer,
            end_x: unit.x,
            delay,
            unload_rate,
            rest: None,
        };
        self.spawn_factory_product(unit, super::MOBILITY_FLY, handover, Some(destination))
    }

    fn spawn_factory_product(
        &mut self,
        unit: Unit,
        mode: u8,
        handover: Handover,
        rally: Option<(i32, i32)>,
    ) -> bool {
        let Handover {
            producer,
            end_x,
            delay,
            unload_rate,
            rest,
        } = handover;
        let roof = mode == super::MOBILITY_FLY;
        if unit.hp <= 0 || unit.kind == KIND_BASE {
            return false;
        }
        // Aircraft-type pad products and infantry have separate admission.
        if unit.kind != KIND_TANK {
            return false;
        }
        if unit.x == i32::MIN || unit.y == i32::MIN || unit.x == i32::MAX || unit.y == i32::MAX {
            return false;
        }
        if end_x == i32::MIN || end_x == i32::MAX {
            return false;
        }
        if unit.x > end_x {
            return false;
        }
        if self.index_of(unit.id).is_some() || self.is_carried(unit.id) {
            return false;
        }
        let max_id = self.max_roster_or_passenger_id();
        if unit.id <= max_id {
            return false;
        }
        if self.factory_exit_by_producer(producer).is_some() {
            return false;
        }
        let Some(pi) = self.index_of(producer) else {
            return false;
        };
        let factory = self.units[pi];
        if factory.hp <= 0 || factory.kind != KIND_BASE {
            return false;
        }
        if factory.side != unit.side {
            return false;
        }
        if self.building_up(pi) {
            return false;
        }
        let Some(fp) = self.footprint(producer) else {
            return false;
        };
        if fp.w <= 0 || fp.h <= 0 {
            return false;
        }
        // Start on producer footprint; door = x+w-int(apron).
        if !cell_in_factory(factory.x, factory.y, fp.w, fp.h, unit.x, unit.y) {
            return false;
        }
        if !self.in_bounds(end_x, unit.y) {
            return false;
        }
        let door_x = factory_door_x(factory.x, fp.w, self.has_factory_apron(producer));
        if !roof && rest.is_none() && end_x != door_x {
            return false;
        }

        if unit.id == 0 {
            return false;
        }
        let id = unit.id;
        let sx = unit.x;
        let sy = unit.y;
        let (rally_x, rally_y) = rally.unwrap_or((i32::MIN, i32::MIN));
        let (start_x, lane_y) = if rest.is_some() {
            let back = (Ramp::RUN + 128) / 256;
            ((end_x - back).max(factory.x), factory.y + fp.h / 2)
        } else {
            (sx, sy)
        };
        let exit = FactoryExit {
            producer,
            vehicle: id,
            start_tick: self.tick,
            delay,
            end_x,
            lane_y,
            start_x,
            ramp: rest.map(|rest| Ramp {
                rest,
                paid: 0,
                pace: 0,
            }),
            mode,
            unload_rate,
            visit: 1,
            stage: if !roof && unload_rate != 0 {
                LaneStage::OpenDoor
            } else {
                LaneStage::Drive
            },
            pending_goal: None,
            rally_x,
            rally_y,
        };
        self.ensure_occupancy();
        if roof {
            let Some(cell) = self.cell_index(sx, sy) else {
                return false;
            };
            if self.layer_mark(cell, MOBILITY_LAND) != (pi + 1) as u32
                || self.occ_covered.contains_key(&cell)
                || !self.spawn_cell_open_ready(sx, sy, super::MOBILITY_FLY)
            {
                return false;
            }
        } else if !self.factory_lane_clear(&exit, start_x, unload_rate == 0)
            || (rest.is_some()
                && (!self.factory_cell_passable(sx, sy, mode)
                    || self
                        .factory_lane_blocker(sx, sy, mode, producer, id)
                        .is_some()))
        {
            return false;
        }

        let pos = self.units.partition_point(|u| u.id < id);
        self.units.insert(pos, unit);
        let mut agent = idle_agent();
        agent.mobility = if roof { MOBILITY_LAND } else { mode };
        agent.factory_producer = Some(producer);
        self.agents.insert(pos, agent);
        self.note_spawned_id(id);
        self.occ_note_insert_stacked(pos, sx, sy);
        let _ = self.register_spawned_unit(id);

        let epos = self
            .factory_exits
            .partition_point(|e| e.producer < producer);
        self.factory_exits.insert(epos, exit);
        true
    }

    /// A completed vehicle starts aligned with the factory outlet, even
    /// after scenario setup when map-facing initialization no longer applies.
    pub fn face_factory_exit(&mut self, id: u32) {
        if let Some(ui) = self.index_of(id) {
            self.set_rolling_heading(ui, super::turret::yaw32_from_delta(1, 0));
        }
    }

    /// Active delivery for factory `id`: `(vehicle_id, elapsed_ticks)`.
    pub fn factory_delivery(&self, id: u32) -> Option<(u32, u32)> {
        let e = self.factory_exit_by_producer(id)?;
        let elapsed = self.tick.saturating_sub(e.start_tick);
        Some((e.vehicle, elapsed))
    }

    pub fn factory_roof_open(&self, id: u32) -> bool {
        self.factory_exit_by_producer(id)
            .is_some_and(|exit| exit.mode == super::MOBILITY_FLY)
    }

    /// Whether the factory still directs this unit. The index is into `units()`.
    #[inline]
    pub fn factory_delivering(&self, ui: usize) -> bool {
        self.agents
            .get(ui)
            .is_some_and(|a| a.factory_producer.is_some())
    }

    pub(super) fn has_factory_apron(&self, id: u32) -> bool {
        self.factory_aprons.binary_search(&id).is_ok()
    }

    /// Eastern bib column of an apron factory (placement still held).
    pub(super) fn is_factory_apron_cell(&self, id: u32, x: i32, y: i32) -> bool {
        self.has_factory_apron(id) && self.apron_owner_at(id, x, y).is_some()
    }

    /// Living owner of a registered apron whose east column covers the cell.
    /// The caller vouches for the registration. Rows are tested before the
    /// footprint lookup, since most aprons on a large map miss there.
    fn apron_owner_at(&self, id: u32, x: i32, y: i32) -> Option<&Unit> {
        let u = &self.units[self.index_of(id)?];
        if u.hp <= 0 || y < u.y {
            return None;
        }
        let fp = self.footprint(id)?;
        let east = u.x.saturating_add(fp.w).saturating_sub(1);
        (x == east && y < u.y.saturating_add(fp.h)).then_some(u)
    }

    /// Placement hold for apron east columns that are absent from ground `occ`.
    pub(super) fn apron_east_held(&self, x: i32, y: i32, ignore_id: Option<u32>) -> bool {
        self.apron_held_where(x, y, |unit| Some(unit.id) != ignore_id)
    }

    /// Visit owners in id order and stop at the first accepted one. Read live
    /// units and footprints: `apron_cells` lags behind while occupancy is dirty.
    pub(super) fn apron_held_where(&self, x: i32, y: i32, include: impl Fn(&Unit) -> bool) -> bool {
        self.factory_aprons
            .iter()
            .any(|&id| self.apron_owner_at(id, x, y).is_some_and(&include))
    }

    pub(super) fn prune_dead_factory_aprons(&mut self) {
        if self.factory_aprons.is_empty() {
            return;
        }
        let units = &self.units;
        let structures = &self.structures;
        self.factory_aprons.retain(|&id| {
            units
                .binary_search_by_key(&id, |u| u.id)
                .ok()
                .map(|i| units[i].hp > 0 && units[i].kind == KIND_BASE)
                .unwrap_or(false)
                && structures.binary_search_by_key(&id, |s| s.id).is_ok()
        });
    }

    /// Advance delays, lane steps, door waits, and yield nudges. Call before movement.
    pub(super) fn tick_factory_exits(&mut self) {
        self.prune_factory_exits();
        let mut i = 0;
        while i < self.factory_exits.len() {
            let before = self.factory_exits.len();
            self.tick_one_factory_exit(i);
            if self.factory_exits.len() < before {
                // Entry removed; next item shifted into `i`.
                continue;
            }
            i = i.saturating_add(1);
        }
    }

    pub(super) fn send_factory_product(&mut self, vi: usize, x: i32, y: i32) {
        let u = self.units[vi];
        if u.side == super::SIDE_PLAYER {
            self.move_to(&[u.id], x, y);
        } else {
            self.issue_side_move(u.side, &[u.id], x, y, super::MoveSource::Automatic);
        }
    }

    fn next_unload_visit(&mut self, slot: usize, elapsed: u32) {
        let rate = self.factory_exits[slot].unload_rate;
        if rate != 0 {
            let interval = rate.saturating_add(self.scenario_rng.range(0..=2));
            self.factory_exits[slot].visit = elapsed.saturating_add(interval);
        }
    }

    fn tick_one_factory_exit(&mut self, slot: usize) {
        let exit = self.factory_exits[slot];
        let producer = exit.producer;
        let Some(vi) = self.index_of(exit.vehicle) else {
            self.clear_factory_exit(producer);
            return;
        };
        if self.units[vi].hp <= 0 {
            self.clear_factory_exit(producer);
            return;
        }
        // Lost / dead producer: drop delivery bookkeeping; vehicle stays where it is.
        let Some(pi) = self.index_of(producer) else {
            self.clear_factory_exit(producer);
            return;
        };
        if self.units[pi].hp <= 0 {
            self.clear_factory_exit(producer);
            return;
        }

        let elapsed = self.tick.saturating_sub(exit.start_tick);
        if exit.mode == super::MOBILITY_FLY {
            // Transfer from the door axis to the outbound leg at half
            // flying height. This happens on a movement step, independently
            // of the producer's next unload visit.
            if let Some((x, y)) = exit.pending_goal {
                let a = &self.agents[vi];
                if a.order != (Order::Move { x, y }) || a.motion.jet == 0 {
                    self.factory_exits[slot].pending_goal = None;
                } else if a.motion.air_height > self.jet_profile(vi).height / 2 {
                    self.factory_exits[slot].pending_goal = None;
                    self.send_factory_product(vi, exit.rally_x, exit.rally_y);
                }
            }
            if elapsed < exit.visit {
                return;
            }
            // The producer samples release AND clearance on its unload
            // visits. Roof height affects the flight path, but the hatch
            // waits for the craft to gain its normal flying clearance.
            if elapsed >= exit.delay {
                if self.agents[vi].factory_producer.take().is_some() {
                    let mut goal = (exit.rally_x, exit.rally_y);
                    if self.agents[vi].motion.jet != 0
                        && self.jet_profile(vi).balloon_hover
                        && let Some(fp) = self.footprint(producer)
                    {
                        // Non-landing craft rise along the lane before
                        // steering. Derive it from the actual apron.
                        let door = factory_door_x(
                            self.units[pi].x,
                            fp.w,
                            self.has_factory_apron(producer),
                        );
                        if door > exit.start_x {
                            goal = (door, exit.lane_y);
                            self.factory_exits[slot].pending_goal = Some(goal);
                        }
                    }
                    self.send_factory_product(vi, goal.0, goal.1);
                }
                let m = &self.agents[vi].motion;
                let left = (self.units[vi].x, self.units[vi].y) != (exit.start_x, exit.lane_y);
                if left
                    || (m.air_height > 0
                        && (m.jet == 0 || m.air_height >= self.jet_profile(vi).height))
                {
                    self.clear_factory_exit(producer);
                    return;
                }
            }
            self.next_unload_visit(slot, elapsed);
            return;
        }
        if exit.stage != LaneStage::Drive {
            if elapsed < exit.visit {
                return;
            }
            let stage = match exit.stage {
                LaneStage::OpenDoor => LaneStage::ClearBib,
                LaneStage::ClearBib if self.factory_lane_clear(&exit, exit.start_x, true) => {
                    LaneStage::AwaitDeployment
                }
                LaneStage::AwaitDeployment if elapsed >= exit.delay => LaneStage::Drive,
                stage => stage,
            };
            self.factory_exits[slot].stage = stage;
            if stage != LaneStage::Drive {
                self.next_unload_visit(slot, elapsed);
                return;
            }
        } else if elapsed < exit.delay {
            let _ = self.factory_lane_clear(&exit, exit.start_x, true);
            return;
        }
        if self.agents[vi].move_cooldown > 0 {
            return;
        }
        if let Some(ramp) = exit.ramp {
            self.drive_factory_ramp(slot, vi, exit, ramp);
            return;
        }
        let ux = self.units[vi].x;
        let uy = self.units[vi].y;
        if uy != exit.lane_y {
            // Forced off-lane (should not happen); end delivery.
            self.clear_factory_exit(producer);
            return;
        }
        if ux >= exit.end_x {
            // Keep the lane reservation through this frame's movement pass.
            return;
        }
        let nx = ux.saturating_add(1);
        if !self.factory_step_ok(&exit, ux, uy, nx, uy) {
            let _ = self.factory_lane_clear(&exit, ux, true);
            return;
        }
        self.delivery_vacate_cell(vi, ux, uy);
        self.delivery_claim_cell(vi, nx, uy);
        self.units[vi].x = nx;
        self.units[vi].y = uy;
        self.note_turret_body_step(vi, 1, 0);
        self.agents[vi].move_cooldown = self.commit_move_stride(vi, false);
    }

    fn drive_factory_ramp(&mut self, slot: usize, vi: usize, e: FactoryExit, mut ramp: Ramp) {
        let speed = self.agents[vi].spec.map_or(0, |s| s.speed);
        if Ramp::complete(ramp.paid) {
            return;
        }
        let pace = self.ground_track_pace(vi, speed);
        let paid = ramp.paid.saturating_add(pace);
        let (dx, _) = Ramp::position(paid);
        let nx = (e.end_x + (dx + 128).div_euclid(256)).max(e.start_x);
        let (ux, uy) = (self.units[vi].x, self.units[vi].y);
        if ramp.paid == 0 && !self.factory_lane_clear(&e, e.start_x, true) {
            return;
        }
        if (nx, e.lane_y) != (ux, uy) {
            if ramp.paid != 0 {
                for x in ux + 1..=nx {
                    if !self.factory_step_ok(&e, x - 1, uy, x, uy) {
                        let _ = self.factory_lane_clear(&e, ux, true);
                        ramp.pace = 0;
                        self.factory_exits[slot].ramp = Some(ramp);
                        return;
                    }
                }
            }
            self.delivery_vacate_cell(vi, ux, uy);
            self.delivery_claim_cell(vi, nx, e.lane_y);
            self.units[vi].x = nx;
            self.units[vi].y = e.lane_y;
            self.note_turret_body_step(vi, 1, 0);
            self.finish_cell_step(vi);
        }
        // The handoff to the track keeps the producer's elevation. Ground
        // following starts with the first advance from a track position.
        if ramp.paid != 0 {
            ramp.rest[2] = 0;
        }
        ramp.pace = pace;
        ramp.paid = paid;
        self.factory_exits[slot].ramp = Some(ramp);
    }

    /// A stride into the door and a step out of it cannot share a movement
    /// turn. Pick a destination after all movers have updated their occupancy.
    pub(super) fn finish_factory_arrivals(&mut self) {
        let mut slot = 0;
        while slot < self.factory_exits.len() {
            let exit = self.factory_exits[slot];
            if exit.mode != super::MOBILITY_FLY
                && exit.stage == LaneStage::Drive
                && exit.ramp.is_none_or(|r| Ramp::complete(r.paid))
                && self.tick.saturating_sub(exit.start_tick) >= exit.delay
                && let Some(vi) = self.index_of(exit.vehicle)
                && self.units[vi].x == exit.end_x
                && self.units[vi].y == exit.lane_y
                && self.agents[vi].move_cooldown == 0
            {
                // A command issued during delivery supersedes the producer's
                // orders. No separate next-frame rally can overwrite it.
                if self.units[vi].hp <= 0 || self.agents[vi].order != Order::Idle {
                    self.clear_factory_exit(exit.producer);
                } else if exit.rally_x != i32::MIN && exit.rally_y != i32::MIN {
                    self.clear_factory_exit(exit.producer);
                    self.send_factory_product(vi, exit.rally_x, exit.rally_y);
                } else {
                    let elapsed = self.tick.saturating_sub(exit.start_tick);
                    if elapsed < exit.visit {
                        slot += 1;
                        continue;
                    }
                    self.ensure_occupancy();
                    let goal = exit
                        .pending_goal
                        .filter(|&(x, y)| self.spawn_cell_open_ready(x, y, exit.mode))
                        .or_else(|| self.factory_scatter_destination(vi));
                    if let Some(cell) = goal
                        && self.factory_egress_open(vi, exit.producer, cell)
                    {
                        self.clear_factory_exit(exit.producer);
                        self.yield_to_cell(vi, cell);
                    } else {
                        // Keep the chosen destination while the blocker turns.
                        // The occupied lane prevents another delivery stacking.
                        self.factory_exits[slot].pending_goal = goal;
                        self.next_unload_visit(slot, elapsed);
                        slot += 1;
                    }
                }
                continue;
            }
            slot += 1;
        }
    }

    /// Bib cells are valid path steps but not parking places. The frame
    /// selects among the nearest open squares without drawing random numbers.
    fn factory_scatter_destination(&self, ui: usize) -> Option<(i32, i32)> {
        let mode = self.agents[ui].mobility;
        self.nearby_ground_destination(ui, self.tick.saturating_sub(1), |x, y| {
            self.cell_index(x, y).is_some_and(|c| {
                self.layer_mark(c, mode) == 0 && !self.apron_cells.contains_key(&c)
            })
        })
    }

    /// A lateral step along a bib is not an exit. Visit only its connected
    /// walkable cells. If the entire boundary is occupied, ask one parked
    /// ally in the direction of travel for room. Other orders remain intact.
    fn factory_egress_open(&mut self, ui: usize, producer: u32, goal: (i32, i32)) -> bool {
        let unit = self.units[ui];
        let Some(origin) = self.cell_index(unit.x, unit.y) else {
            return false;
        };
        let mode = self.agents[ui].mobility;
        let diagonal = self.uses_ground_edges(ui, unit.x, unit.y);
        let mut candidate = None;
        let mut traffic = false;
        self.begin_cell_search();
        self.bfs_queue.clear();
        self.bfs_seen[origin] = self.bfs_stamp;
        self.bfs_queue.push_back(origin as i32);
        while let Some(from) = self.bfs_queue.pop_front() {
            let (cx, cy) = self.cell_xy(from as usize);
            for heading in 0..8 {
                if !diagonal && heading % 2 != 0 {
                    continue;
                }
                let (dx, dy) = scatter_delta(heading, 0);
                let (x, y) = (cx + dx, cy + dy);
                let Some(cell) = self.cell_index(x, y) else {
                    continue;
                };
                if self.bfs_seen[cell] == self.bfs_stamp || !self.cell_playable(x, y) {
                    continue;
                }
                if let Some(mark) = self.layer_mark(cell, mode).checked_sub(1) {
                    let i = mark as usize;
                    let peer = self.units[i];
                    if peer.kind == KIND_BASE || !self.allied(unit.side, peer.side) {
                        continue;
                    }
                    let a = &self.agents[i];
                    if a.move_cooldown != 0 || a.body.is_some_and(|body| body.turning) {
                        traffic = true;
                        continue;
                    }
                    let distance =
                        u64::from(x.abs_diff(goal.0)).pow(2) + u64::from(y.abs_diff(goal.1)).pow(2);
                    if candidate.is_none_or(|(best, _, _)| distance < best)
                        && self.can_yield_to_factory(i, unit.side)
                        && self
                            .factory_neighbor_destination(i, heading, &[goal])
                            .is_some()
                    {
                        candidate = Some((distance, i, heading));
                    }
                    continue;
                }
                if !self.ground_edge_ok(from as usize, cell, mode, unit.id) {
                    continue;
                }
                if self.apron_cells.get(&cell) != Some(&producer) {
                    self.bfs_queue.clear();
                    return true;
                }
                self.bfs_seen[cell] = self.bfs_stamp;
                self.bfs_queue.push_back(cell as i32);
            }
        }
        if !traffic {
            if let Some((_, i, heading)) = candidate {
                let _ = self.nudge_factory_neighbor(i, heading, &[goal]);
            } else {
                self.request_exit_clearance(producer, (unit.x, unit.y));
            }
        }
        false
    }

    fn factory_neighbor_destination(
        &self,
        i: usize,
        start: usize,
        excluded: &[(i32, i32)],
    ) -> Option<(i32, i32)> {
        let u = self.units[i];
        let diagonal = self.uses_ground_edges(i, u.x, u.y);
        (0..8).find_map(|offset| {
            let (sx, sy) = scatter_delta(start, offset);
            let (x, y) = (u.x + sx, u.y + sy);
            ((diagonal || sx == 0 || sy == 0)
                && !excluded.contains(&(x, y))
                && self.open_scatter_step(i, x, y)
                && !self.apron_cells.contains_key(&self.cell_index(x, y)?))
            .then_some((x, y))
        })
    }

    fn nudge_factory_neighbor(
        &mut self,
        i: usize,
        heading: usize,
        excluded: &[(i32, i32)],
    ) -> Option<(i32, i32)> {
        let start = (heading + 7 + self.scenario_rng.range(0..=2) as usize) % 8;
        let cell = self.factory_neighbor_destination(i, start, excluded)?;
        self.yield_to_cell(i, cell);
        Some(cell)
    }

    fn yield_to_cell(&mut self, ui: usize, (x, y): (i32, i32)) {
        let agent = &mut self.agents[ui];
        agent.order = Order::Move { x, y };
        agent.maneuver = Maneuver::GuardMove;
        agent.retaliate = false;
        agent.path_outside = false;
    }

    fn factory_spawn_mode_ok(&self, mode: u8) -> bool {
        matches!(mode, MOBILITY_LAND | MOBILITY_AMPHIBIOUS)
    }

    fn factory_exit_by_producer(&self, producer: u32) -> Option<&FactoryExit> {
        self.factory_exits
            .binary_search_by_key(&producer, |e| e.producer)
            .ok()
            .map(|i| &self.factory_exits[i])
    }

    /// Once another controller takes the vehicle, the factory must neither
    /// advance its ramp track nor issue a delayed parking or rally order.
    pub(super) fn release_factory_product(&mut self, vi: usize) {
        if let Some(producer) = self.agents[vi].factory_producer {
            self.clear_factory_exit(producer);
        }
    }

    fn clear_factory_exit(&mut self, producer: u32) {
        if let Ok(i) = self
            .factory_exits
            .binary_search_by_key(&producer, |e| e.producer)
        {
            let vehicle = self.factory_exits[i].vehicle;
            self.factory_exits.remove(i);
            if let Some(vi) = self.index_of(vehicle)
                && self.agents[vi].factory_producer == Some(producer)
            {
                self.agents[vi].factory_producer = None;
            }
        }
    }

    fn prune_factory_exits(&mut self) {
        let mut i = 0;
        while i < self.factory_exits.len() {
            let producer = self.factory_exits[i].producer;
            let vehicle = self.factory_exits[i].vehicle;
            let vehicle_ok = self
                .index_of(vehicle)
                .map(|ui| self.units[ui].hp > 0)
                .unwrap_or(false);
            let producer_ok = self
                .index_of(producer)
                .map(|ui| self.units[ui].hp > 0 && self.units[ui].kind == KIND_BASE)
                .unwrap_or(false);
            if vehicle_ok && producer_ok {
                i = i.saturating_add(1);
            } else {
                self.clear_factory_exit(producer);
            }
        }
    }

    /// A timed delivery can reserve the interior while any mobile stands on
    /// the door cell. The unload visit itself requires a clear lane.
    fn factory_lane_clear(
        &mut self,
        exit: &FactoryExit,
        from_x: i32,
        yield_blockers: bool,
    ) -> bool {
        let mut clear = true;
        let mut x = exit.end_x;
        while x >= from_x {
            if !self.factory_cell_passable(x, exit.lane_y, exit.mode) {
                clear = false;
            } else if let Some(blocker) =
                self.factory_lane_blocker(x, exit.lane_y, exit.mode, exit.producer, exit.vehicle)
            {
                let pending_bib = !yield_blockers
                    && x == exit.end_x
                    && x > from_x
                    && self
                        .index_of(blocker)
                        .is_some_and(|bi| self.units[bi].kind != KIND_BASE);
                if !pending_bib {
                    clear = false;
                    if yield_blockers {
                        self.try_yield_factory_door(exit, from_x, blocker);
                    }
                }
            }
            if x > from_x {
                let px = x.saturating_sub(1);
                if let (Some(from), Some(to)) = (
                    self.cell_index(px, exit.lane_y),
                    self.cell_index(x, exit.lane_y),
                ) {
                    if !self.factory_height_ok(from, to) {
                        clear = false;
                    }
                } else {
                    clear = false;
                }
            }
            if x == from_x {
                break;
            }
            x = x.saturating_sub(1);
        }
        clear
    }

    fn factory_step_ok(
        &self,
        exit: &FactoryExit,
        from_x: i32,
        from_y: i32,
        to_x: i32,
        to_y: i32,
    ) -> bool {
        if !self.factory_cell_passable(to_x, to_y, exit.mode) {
            return false;
        }
        if self
            .factory_lane_blocker(to_x, to_y, exit.mode, exit.producer, exit.vehicle)
            .is_some()
        {
            return false;
        }
        let Some(from) = self.cell_index(from_x, from_y) else {
            return false;
        };
        let Some(to) = self.cell_index(to_x, to_y) else {
            return false;
        };
        self.factory_height_ok(from, to)
    }

    fn factory_cell_passable(&self, x: i32, y: i32, mode: u8) -> bool {
        if !self.in_bounds(x, y) {
            return false;
        }
        if !self.cell_playable(x, y) {
            return false;
        }
        self.terrain_passable(x, y, mode)
    }

    fn factory_height_ok(&self, from: usize, to: usize) -> bool {
        if self.ground_levels.is_empty() {
            return true;
        }
        let a = self.ground_levels[from];
        let b = self.ground_levels[to];
        a.abs_diff(b) <= 1
    }

    /// Occupant that blocks the lane cell, if any. Own factory / product are allowed.
    fn factory_lane_blocker(
        &self,
        x: i32,
        y: i32,
        mode: u8,
        producer: u32,
        product: u32,
    ) -> Option<u32> {
        let Some(c) = self.cell_index(x, y) else {
            return Some(0);
        };
        let mark = self.layer_mark(c, mode);
        if mark == 0 {
            // Covered prior marks do not block when the top is empty.
            return None;
        }
        let ui = (mark as usize).saturating_sub(1);
        let u = self.units.get(ui)?;
        if u.hp <= 0 {
            return None;
        }
        if u.id == producer || u.id == product {
            return None;
        }
        Some(u.id)
    }

    fn can_yield_to_factory(&self, ui: usize, side: u8) -> bool {
        let u = self.units[ui];
        let a = &self.agents[ui];
        u.hp > 0
            && self.allied(u.side, side)
            && self.unit_mobile(ui)
            && a.order == Order::Idle
            && a.maneuver == Maneuver::None
            && a.move_cooldown == 0
            && !a.sleeping
            && !a.hunting
            && !a.worker
            && !self.factory_delivering(ui)
            && !self.is_deployed(u.id)
            && !self.changing_deployment(ui)
            && !self.facility_contact(u.id)
            && self.boarding_destination(u.id).is_none()
            && self.unit_order_depth(u.id) == 0
    }

    fn try_yield_factory_door(&mut self, exit: &FactoryExit, from_x: i32, blocker_id: u32) {
        let Some(bi) = self.index_of(blocker_id) else {
            return;
        };
        let Some(pi) = self.index_of(exit.producer) else {
            return;
        };
        let side = self.units[pi].side;
        let (bx, by) = (self.units[bi].x, self.units[bi].y);
        if by != exit.lane_y
            || bx < from_x
            || bx > exit.end_x
            || !self.can_yield_to_factory(bi, side)
        {
            return;
        }

        // Ask the occupant first, then scatter parked neighbors outward.
        // Reserve destinations locally until the normal movement pass.
        let mut claims = [(0, 0); 9];
        let mut n = 0;
        if let Some(cell) = self.factory_scatter_destination(bi) {
            self.yield_to_cell(bi, cell);
            claims[n] = cell;
            n += 1;
        }
        for heading in 0..8 {
            let (dx, dy) = scatter_delta(heading, 0);
            let Some(cell) = self.cell_index(bx + dx, by + dy) else {
                continue;
            };
            let Some(mark) = self.layer_mark(cell, exit.mode).checked_sub(1) else {
                continue;
            };
            let i = mark as usize;
            if !self.can_yield_to_factory(i, side) {
                continue;
            }
            if let Some(cell) = self.nudge_factory_neighbor(i, heading, &claims[..n]) {
                claims[n] = cell;
                n += 1;
            }
        }
        if n == 0 {
            self.request_exit_clearance(exit.producer, (bx, by));
        }
    }

    /// A parked ally leaves by normal pathfinding. Search from the
    /// blocker so a second rank can clear when the apron is crowded.
    fn clear_production_lane(&mut self, ui: usize, excluded: impl Fn(i32, i32) -> bool) -> bool {
        let mode = self.agents[ui].mobility;
        let unit = self.units[ui];
        let Some(from) = self.cell_index(unit.x, unit.y) else {
            return false;
        };
        let diagonal = self.uses_ground_edges(ui, unit.x, unit.y);
        let legal = |x: i32, y: i32| {
            (diagonal || x == unit.x || y == unit.y)
                && !excluded(x, y)
                && self.cell_playable(x, y)
                && self.spawn_cell_open_ready(x, y, mode)
                && self
                    .cell_index(x, y)
                    .is_some_and(|to| self.ground_edge_ok(from, to, mode, unit.id))
        };
        // An empty square outside a solid ring is not a free first step.
        // Leave a boxed-in blocker alone and inspect the next parked ally.
        if !(0..8).any(|direction| {
            let (dx, dy) = scatter_delta(direction, 0);
            legal(unit.x + dx, unit.y + dy)
        }) {
            return false;
        }
        let destination =
            self.nearby_ground_destination(ui, self.tick.saturating_sub(1), |x, y| {
                unit.x.abs_diff(x) <= 1 && unit.y.abs_diff(y) <= 1 && legal(x, y)
            });
        let Some((x, y)) = destination else {
            return false;
        };
        let agent = &mut self.agents[ui];
        agent.order = Order::Move { x, y };
        agent.retaliate = false;
        agent.path_outside = false;
        true
    }

    /// Soft preference for an already legal land foundation. It cannot overlap
    /// a registered apron, so only its west edge can cut an eastbound exit.
    /// The dock also needs the incoming edge to its preferred queue cell.
    /// Never reserve cells or issue movement orders from a placement probe.
    pub fn ai_site_blocks_exit(&self, side: u8, x: i32, y: i32, h: i32) -> bool {
        if !self.ai_exit_assist()
            || self.apron_cells.is_empty()
            || !self.ai_team_active(side)
            || x <= 0
            || x >= self.width
            || y < 0
            || h <= 0
            || h > self.height - y
        {
            return false;
        }
        for row in y..y + h {
            let Some(approach) = self.cell_index(x - 1, row) else {
                continue;
            };
            // Look up the door or the berth behind the queue, independent of
            // the number of factories and other houses on the map.
            for door in [x - 1, x - 2] {
                let Some(cell) = self.cell_index(door, row) else {
                    continue;
                };
                let Some(&id) = self.apron_cells.get(&cell) else {
                    continue;
                };
                let Some(i) = self.index_of(id) else { continue };
                let owner = self.units[i];
                if owner.side != side || owner.hp <= 0 {
                    continue;
                }
                let Some(fp) = self.footprint(id) else {
                    continue;
                };
                if row != owner.y + fp.h / 2 {
                    continue;
                }
                if cell != approach {
                    if !self.has_refinery_dock(id) || self.apron_cells.contains_key(&approach) {
                        continue;
                    }
                    // Stationary structures can close the queue. A passing
                    // miner or an idle defender does not alter the layout.
                    if self
                        .layer_mark(approach, MOBILITY_LAND)
                        .checked_sub(1)
                        .and_then(|mark| self.units.get(mark as usize))
                        .is_some_and(|u| u.kind == KIND_BASE && u.hp > 0)
                    {
                        continue;
                    }
                }
                if self.exit_approach_open(door, x, row) {
                    return true;
                }
            }
        }
        false
    }

    /// Test the continuous ground route for one vehicle class at a time.
    /// Slopes and resources may forbid construction while still allowing travel.
    fn exit_approach_open(&self, door: i32, end: i32, row: i32) -> bool {
        use crate::map::terrain::{EdgeLink, SpeedClass};
        let grid = self.terrain_grid();
        let mut wheel = true;
        let mut track = true;
        for x in door..=end {
            if !self.factory_cell_passable(x, row, MOBILITY_LAND) {
                return false;
            }
            if let Some(grid) = grid {
                if x != door
                    && grid.edge_ok((x - 1, row), false, (x, row), false) == EdgeLink::Blocked
                {
                    return false;
                }
                let open = |speed| grid.passable_speed(x, row, speed, false, false, false) != 0;
                wheel = wheel && open(SpeedClass::Wheel);
                track = track && open(SpeedClass::Track);
                if !wheel && !track {
                    return false;
                }
            } else if x != door {
                let Some(to) = self.cell_index(x, row) else {
                    return false;
                };
                if !self.factory_height_ok(to - 1, to) {
                    return false;
                }
            }
        }
        true
    }

    /// A congested exit first needs room in the outer rank. Do not
    /// redirect a group while a blocker is already walking away.
    fn request_exit_clearance(&mut self, producer: u32, door: (i32, i32)) {
        let Some(pi) = self.index_of(producer) else {
            return;
        };
        let building = self.units[pi];
        if building.kind != KIND_BASE || building.hp <= 0 {
            return;
        }
        self.ensure_occupancy();
        let (w, h) = self.structure_size(producer).unwrap_or((1, 1));
        let Some(start) = self.cell_index(door.0, door.1) else {
            return;
        };
        self.begin_cell_search();
        self.bfs_queue.clear();
        self.bfs_seen[start] = self.bfs_stamp;
        self.bfs_queue.push_back(start as i32);
        // Walk only the connected queue of parked allies. The first
        // mobile with a legal outward step opens one space. Re-evaluate
        // the live occupancy next visit rather than reserving a whole path.
        while let Some(origin) = self.bfs_queue.pop_front() {
            let (cx, cy) = self.cell_xy(origin as usize);
            let mut parked = [0usize; 8];
            let mut n = 0;
            for heading in 0..8 {
                let (dx, dy) = scatter_delta(4, heading);
                let Some(cell) = self.cell_index(cx + dx, cy + dy) else {
                    continue;
                };
                if self.bfs_seen[cell] == self.bfs_stamp {
                    continue;
                }
                let Some(i) = self.layer_mark(cell, MOBILITY_LAND).checked_sub(1) else {
                    continue;
                };
                let i = i as usize;
                let Some(unit) = self.units.get(i) else {
                    continue;
                };
                if unit.side != building.side
                    || unit.hp <= 0
                    || !self.unit_mobile(i)
                    || self.factory_delivering(i)
                    || self.agents[i].worker
                {
                    continue;
                }
                if origin as usize != start
                    && dx != 0
                    && dy != 0
                    && !self.uses_ground_edges(i, unit.x, unit.y)
                {
                    continue;
                }
                self.bfs_seen[cell] = self.bfs_stamp;
                let agent = &self.agents[i];
                if matches!(agent.order, Order::Move { .. }) || agent.move_cooldown != 0 {
                    if origin as usize == start {
                        return;
                    }
                    continue;
                }
                if !self.can_yield_to_factory(i, building.side) {
                    continue;
                }
                parked[n] = i;
                n += 1;
                self.bfs_queue.push_back(cell as i32);
            }
            for &i in &parked[..n] {
                if self.clear_production_lane(i, |x, y| {
                    (x >= building.x && x < building.x + w && y >= building.y && y < building.y + h)
                        || (x.abs_diff(door.0) <= 1 && y.abs_diff(door.1) <= 1)
                }) {
                    return;
                }
            }
        }
    }

    /// Insert occupancy with structure stack preserve (factory interior exit).
    pub(super) fn occ_note_insert_stacked(&mut self, pos: usize, x: i32, y: i32) {
        let pos_u = pos as u32;
        self.occ_shift_for_insert(pos);
        if let Some(c) = self.cell_index(x, y) {
            let mode = self.unit_occ_mode(pos);
            let mark = pos_u.saturating_add(1);
            let cur = self.layer_mark(c, mode);
            if mode != super::MOBILITY_FLY && cur != 0 && cur != mark {
                self.occ_covered.insert(c, cur);
            }
            self.set_layer_mark(c, mode, mark);
        }
        self.occ_dirty = false;
        // Keep dense ability rows aligned (same hook as [`Battle::occ_note_insert`]).
        self.on_unit_row_insert(pos);
    }

    fn delivery_vacate_cell(&mut self, ui: usize, x: i32, y: i32) {
        let Some(c) = self.cell_index(x, y) else {
            return;
        };
        let mode = self.unit_occ_mode(ui);
        let mark = (ui as u32).saturating_add(1);
        if mode == super::MOBILITY_FLY {
            self.release_air_mark(c, mark);
            return;
        }
        if self.layer_mark(c, mode) != mark {
            return;
        }
        if let Some(prev) = self.occ_covered.remove(&c) {
            self.set_layer_mark(c, mode, prev);
        } else {
            self.set_layer_mark(c, mode, 0);
        }
    }

    fn delivery_claim_cell(&mut self, ui: usize, x: i32, y: i32) {
        let Some(c) = self.cell_index(x, y) else {
            return;
        };
        let mode = self.unit_occ_mode(ui);
        let mark = (ui as u32).saturating_add(1);
        let cur = self.layer_mark(c, mode);
        if mode != super::MOBILITY_FLY && cur != 0 && cur != mark {
            self.occ_covered.insert(c, cur);
        }
        self.set_layer_mark(c, mode, mark);
    }
}

fn cell_in_factory(fx: i32, fy: i32, w: i32, h: i32, x: i32, y: i32) -> bool {
    x >= fx && y >= fy && x < fx.saturating_add(w) && y < fy.saturating_add(h)
}

/// Door / lane end: `factory.x + w - int(apron)` (bib keeps the east footprint column).
fn factory_door_x(factory_x: i32, w: i32, apron: bool) -> i32 {
    let bib = if apron { 1 } else { 0 };
    factory_x.saturating_add(w).saturating_sub(bib)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod apron_lookup_tests {
    use alloc::vec;
    use alloc::vec::Vec;
    use core::cell::RefCell;

    use super::*;
    use crate::battle::{SIDE_PLAYER, default_hp};

    const WIDTH: i32 = 12;
    const HEIGHT: i32 = 8;

    /// Aprons 1, 2 and 4 are wider than their bib. Apron 3 is only a bib.
    fn aprons() -> Battle {
        let sites = [
            (1, 1, 1, 3, 3),
            (2, 5, 1, 3, 3),
            (3, 5, 5, 1, 2),
            (4, 8, 4, 2, 2),
        ];
        let units = sites
            .iter()
            .map(|&(id, x, y, _, _)| Unit {
                id,
                side: SIDE_PLAYER,
                x,
                y,
                hp: default_hp(KIND_BASE),
                kind: KIND_BASE,
            })
            .collect();
        let mut b = Battle::new(WIDTH, HEIGHT, units, vec![false; (WIDTH * HEIGHT) as usize]);
        for (id, _, _, w, h) in sites {
            assert!(b.reserve_structure(id, w, h));
        }
        // Registration order must not leak into the visit order.
        for id in [4, 2, 3, 1] {
            assert!(b.set_factory_apron(id));
        }
        assert_eq!(b.factory_aprons, [1, 2, 3, 4]);
        b
    }

    /// The former nested walk: registration, unit and footprint, then the unit again.
    fn nested_cell(b: &Battle, id: u32, x: i32, y: i32) -> bool {
        b.factory_aprons.binary_search(&id).is_ok()
            && b.index_of(id).is_some_and(|i| {
                let u = b.units[i];
                u.hp > 0
                    && b.footprint(id).is_some_and(|fp| {
                        x == u.x.saturating_add(fp.w).saturating_sub(1)
                            && y >= u.y
                            && y < u.y.saturating_add(fp.h)
                    })
            })
    }

    fn nested_held(b: &Battle, x: i32, y: i32, include: impl Fn(&Unit) -> bool) -> bool {
        b.factory_aprons.iter().any(|&id| {
            nested_cell(b, id, x, y) && b.index_of(id).is_some_and(|i| include(&b.units[i]))
        })
    }

    /// Result and the exact owners shown to the predicate, which accepts `stop`.
    fn visits(
        stop: Option<u32>,
        held: impl FnOnce(&dyn Fn(&Unit) -> bool) -> bool,
    ) -> (bool, Vec<u32>) {
        let seen = RefCell::new(Vec::new());
        let answer = held(&|u| {
            seen.borrow_mut().push(u.id);
            Some(u.id) == stop
        });
        (answer, seen.into_inner())
    }

    fn assert_matches_nested(b: &Battle, state: &str) {
        for y in -1..=HEIGHT {
            for x in -1..=WIDTH {
                for id in 0..=9 {
                    assert_eq!(
                        b.is_factory_apron_cell(id, x, y),
                        nested_cell(b, id, x, y),
                        "{state}: apron {id} at ({x},{y})"
                    );
                }
                for stop in [None, Some(1), Some(2), Some(3), Some(4)] {
                    assert_eq!(
                        visits(stop, |f| b.apron_held_where(x, y, f)),
                        visits(stop, |f| nested_held(b, x, y, f)),
                        "{state}: stop {stop:?} at ({x},{y})"
                    );
                }
            }
        }
    }

    #[test]
    fn apron_walk_covers_only_the_east_column_of_each_owner() {
        let b = aprons();
        assert_matches_nested(&b, "live");
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let owner = match (x, y) {
                    (3, 1..=3) => Some(1),
                    (7, 1..=3) => Some(2),
                    (5, 5..=6) => Some(3),
                    (9, 4..=5) => Some(4),
                    _ => None,
                };
                assert_eq!(b.apron_east_held(x, y, None), owner.is_some(), "({x},{y})");
                if owner.is_some() {
                    assert!(!b.apron_east_held(x, y, owner), "({x},{y})");
                }
            }
        }
    }

    #[test]
    fn overlapping_aprons_visit_owners_in_id_order_and_stop_early() {
        let mut b = aprons();
        b.set_campaign(true);
        // Both east columns now cover (3, 1..=3).
        b.units[1].x = b.units[0].x;
        assert_matches_nested(&b, "overlap");
        let at = |stop| visits(stop, |f| b.apron_held_where(3, 2, f));
        assert_eq!(at(None), (false, vec![1, 2]));
        assert_eq!(at(Some(1)), (true, vec![1]));
        assert_eq!(at(Some(2)), (true, vec![1, 2]));
        assert!(b.apron_east_held(3, 2, Some(1)));
        b.rebuild_occupancy();
        let cell = b.cell_index(3, 2).unwrap();
        assert_eq!(b.apron_cells.get(&cell), Some(&2));
        assert_eq!(b.sell_owned_structures(SIDE_PLAYER, &[2]), [2]);
        assert_eq!(b.apron_cells.get(&cell), Some(&1));
        assert!(b.structure_on_cell(3, 2));
        assert_eq!(b.sell_owned_structures(SIDE_PLAYER, &[1]), [1]);
        assert!(!b.structure_on_cell(3, 2));
    }

    #[test]
    fn inactive_aprons_release_their_cells_before_and_after_pruning() {
        let mut b = aprons();
        b.units[0].hp = 0;
        assert_matches_nested(&b, "dead owner");
        assert!(!b.apron_east_held(3, 2, None));

        b.structures.retain(|s| s.id != 2);
        assert_matches_nested(&b, "missing footprint");
        assert!(!b.apron_east_held(7, 2, None));

        b.factory_aprons.push(9);
        assert_matches_nested(&b, "missing unit");

        // The lookup never tested the kind. Only pruning drops this owner.
        b.units[3].kind = KIND_TANK;
        assert_matches_nested(&b, "converted owner");
        assert!(b.apron_east_held(9, 4, None));

        b.prune_dead_factory_aprons();
        assert_eq!(b.factory_aprons, [3]);
        assert_matches_nested(&b, "pruned");
        assert!(!b.apron_east_held(9, 4, None));
        assert!(b.apron_east_held(5, 5, None));
    }
}
