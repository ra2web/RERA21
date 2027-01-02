//! Vehicles drive onto a live service pad. They retain their id, selectable
//! body, ground occupancy and damage throughout the contact.
use super::{Battle, BuildingUse, KIND_BASE, KIND_TANK, Order, SIDE_PLAYER};
use crate::battle::{
    AirfieldSlot, DebitRepair, FacilityCue, MOBILITY_AMPHIBIOUS, RepairAccount, SyncStamp, Unit,
    abilities::AbilityPulse, barracks::exit_ring,
};

#[derive(Clone, Copy)]
pub(super) enum Visit {
    Handoff { previous: u32, due: u32 },
    RepairAt { site: (i32, i32), due: u32 },
    Depart(Option<(i32, i32)>),
}

impl Battle {
    pub(in crate::battle) fn stamp_service_visits(&self, state: &mut SyncStamp) {
        for job in &self.entries.hospital {
            state.word(job.building);
            state.word(job.patient);
            state.word(job.ready_at);
            if !job.training {
                state.word(u32::from(job.healed));
            }
        }
        for pending in &self.entries.pending {
            if pending.kind.single_bed() {
                state.word(pending.unit);
                state.word(pending.building);
            }
            if pending.kind != BuildingUse::Service {
                continue;
            }
            state.word(pending.unit);
            state.word(pending.building);
            state.word(u32::from(pending.side));
            state.word(u32::from(pending.player));
            state.word(u32::from(
                self.service_arm(pending.building)
                    .is_some_and(|(active, _)| active),
            ));
            if let Some((driver, depot)) = pending.service_houses {
                state.word(5);
                state.word(driver);
                state.word(depot);
            }
            match pending.next_service {
                None => state.word(0),
                Some(Visit::RepairAt { site, due }) => {
                    state.word(1);
                    state.point(site);
                    state.word(due);
                }
                Some(Visit::Handoff { previous, due }) => {
                    state.word(4);
                    state.word(previous);
                    state.word(due);
                }
                Some(Visit::Depart(None)) => state.word(2),
                Some(Visit::Depart(Some(exit))) => {
                    state.word(3);
                    state.point(exit);
                }
            }
        }
    }

    /// Only the first reservation is in contact. Waiting vehicles and
    /// unrelated traffic on the driveway are outside the repair mission.
    pub(in crate::battle) fn service_contact_in_range(
        &self,
        ti: usize,
        helipad: bool,
    ) -> Option<u32> {
        if !self.abilities.rows.get(ti)?.dock.enabled {
            return None;
        }
        let id = self.units[ti].id;
        // A sale may start and be interrupted by a hit before the next
        // facility visit has had a chance to prune its pending entries.
        if self
            .structure_completed_at(id)
            .is_some_and(|at| self.tick < at)
        {
            return None;
        }
        let job = self
            .entries
            .pending
            .iter()
            .find(|p| p.kind == BuildingUse::Service && p.building == id)?;
        let ui = self.index_of(job.unit)?;
        let [x, y, z] = self.object_center_256(ui);
        let [px, py, pz] = self.object_center_256(ti);
        let distance_sq =
            i64::from(x - px).pow(2) + i64::from(y - py).pow(2) + i64::from(z - pz).pow(2);
        (helipad || distance_sq < 256 * 256).then_some(job.unit)
    }

    pub fn configure_driveway(
        &mut self,
        id: u32,
        rows: Option<u16>,
        offset: Option<AirfieldSlot>,
        visit: u32,
    ) {
        if let Some(i) = self.index_of(id)
            && let Some(row) = self.abilities.rows.get_mut(i)
        {
            row.dock.impassable_rows = rows;
            row.dock.offset = offset;
            row.dock.first_visit = visit;
        }
    }

    /// Whether the arm is servicing a vehicle and age of the current phase.
    pub fn service_arm(&self, id: u32) -> Option<(bool, u32)> {
        let i = self.index_of(id)?;
        let (active, since) = self.abilities.rows.get(i)?.dock.arm?;
        Some((active, self.tick.saturating_sub(since)))
    }

    pub(super) fn release_entry(&mut self, index: usize) -> super::PendingEnter {
        let pending = self.entries.pending.remove(index);
        if matches!(pending.next_service, Some(Visit::Depart(_))) {
            self.entries.service_departures -= 1;
        }
        if (pending.kind.queued_ingress() || pending.kind == BuildingUse::Grinder)
            && let Some(ui) = self.index_of(pending.unit)
            && self.agents[ui].facility_ingress.take().is_some()
        {
            self.ground_path.discard_route(pending.unit);
            self.agents[ui].ingress_visit = 0;
            if let Some(ti) = self.index_of(pending.building)
                && self.on_shelter_footprint(ui, ti)
            {
                self.eject_ingress_to_door(ui, ti);
            }
        }
        if pending.landed.is_some() {
            self.clear_berth_track(pending.unit);
        }
        if pending.kind == BuildingUse::Service
            && pending.next_service.is_some()
            && let Some(i) = self.index_of(pending.building)
            && let Some(dock) = self.abilities.rows.get_mut(i).map(|r| &mut r.dock)
            && matches!(dock.arm, Some((true, _)))
        {
            dock.arm = Some((false, self.tick));
        }
        pending
    }

    /// Do not punch holes in placement or infantry occupancy. Only the
    /// vehicle evaluating this particular building may ignore its apron.
    pub(in crate::battle) fn vehicle_lane(&self, ti: usize, cell: usize, mover: u32) -> bool {
        let Some(target) = self.units.get(ti).filter(|u| u.kind == KIND_BASE) else {
            return false;
        };
        let Some(dock) = self.abilities.rows.get(ti).map(|r| &r.dock) else {
            return false;
        };
        let Some(west) = dock.impassable_rows else {
            return false;
        };
        if self.cell_xy(cell).0 - target.x < i32::from(west) {
            return false;
        }
        let empty_bunker = self.agents[ti]
            .quarters
            .as_ref()
            .is_some_and(|q| q.bunker && q.berth_partner.is_none());
        (dock.enabled || empty_bunker)
            && self
                .index_of(mover)
                .is_some_and(|i| self.units[i].kind == KIND_TANK)
    }

    /// Whether some vehicle can drive over a part of the foundation.
    pub(in crate::battle) fn has_driveway(&self, ti: usize) -> bool {
        self.abilities
            .rows
            .get(ti)
            .is_some_and(|row| row.dock.impassable_rows.is_some())
    }

    pub fn set_owner_only_depots(&mut self, enabled: bool) {
        self.entries.owner_only_depots = enabled;
    }

    fn depot_accepts_owner(&self, ti: usize, ui: usize) -> bool {
        // The armed vehicle's object action can preclude asking an allied
        // depot for service. An unarmed driver still gets the invitation.
        if self.entries.owner_only_depots && self.armed(ui) {
            self.same_owner(ti, ui)
        } else if self.campaign {
            self.declared_ally(ti, ui)
        } else {
            self.orders_allied(self.units[ti].side, self.units[ui].side)
        }
    }

    fn compatible_hull(&self, ui: usize, ti: usize) -> bool {
        self.units[ui].kind == KIND_TANK
            && (self.agents[ui].mobility == MOBILITY_AMPHIBIOUS
                || self.agents[ui].naval.naval == self.agents[ti].naval.naval)
    }

    /// Once both houses agree on a repair, a later diplomatic change only
    /// affects new requests. A change of owner ends the original agreement.
    pub(super) fn service_agreement(&self, ui: usize, ti: usize) -> Option<(u32, u32)> {
        if !self.campaign || !self.declared_ally(ui, ti) || !self.declared_ally(ti, ui) {
            return None;
        }
        self.controlling_house(ui).zip(self.controlling_house(ti))
    }

    pub(super) fn service_vehicle(
        &self,
        ui: usize,
        ti: usize,
        agreement: Option<(u32, u32)>,
    ) -> bool {
        self.compatible_hull(ui, ti)
            && match agreement {
                Some((driver, depot)) => {
                    self.controlling_house(ui) == Some(driver)
                        && self.controlling_house(ti) == Some(depot)
                }
                None => self.depot_accepts_owner(ti, ui),
            }
    }

    pub(super) fn approach_refused_depot(&self, ui: usize, ti: usize) -> bool {
        self.compatible_hull(ui, ti)
            && self.armed(ui)
            && self.facility_structure_ok(ti, BuildingUse::Service)
            && !self.depot_accepts_owner(ti, ui)
    }

    pub(in crate::battle) fn service_pad(&self, ti: usize) -> (i32, i32) {
        let base = self.units[ti];
        let (w, h) = self.footprint(base.id).map_or((1, 1), |f| (f.w, f.h));
        let offset = self.abilities.rows[ti].dock.offset;
        let dx = offset.map_or(0, |p| i32::from(p.x));
        let dy = offset.map_or(0, |p| i32::from(p.y));
        (
            base.x + (w * 128 + dx).div_euclid(256),
            base.y + (h * 128 + dy).div_euclid(256),
        )
    }

    /// A one-way invitation stops an unarmed driver at the closest edge
    /// under the classic rules. The stricter armed-vehicle rules let the
    /// unarmed driver reach the driveway itself.
    pub(super) fn unarmed_service_approach(&mut self, ui: usize, ti: usize) -> Option<(i32, i32)> {
        if self.entries.owner_only_depots {
            self.service_goal(ui, ti)
        } else {
            self.capture_approach_cell(ui, ti)
        }
    }

    pub(super) fn service_goal(&self, ui: usize, ti: usize) -> Option<(i32, i32)> {
        let (x, y) = self.service_pad(ti);
        let cell = self.cell_index(x, y)?;
        if !self.terrain_passable(x, y, self.agents[ui].mobility) {
            return None;
        }
        if self.cell_on_shelter(ti, x, y) && !self.vehicle_lane(ti, cell, self.units[ui].id) {
            return None;
        }
        Some((x, y))
    }

    pub(super) fn dispatch_service(&mut self, ui: usize, ti: usize, index: usize) {
        let base = self.units[ti];
        let waiting = self.entries.pending[..index]
            .iter()
            .any(|p| p.kind == BuildingUse::Service && p.building == base.id);
        let (x, y) = self.service_pad(ti);
        let at_pad = (self.units[ui].x, self.units[ui].y) == (x, y);
        if at_pad || (waiting && self.adjacent_to_capture_target(ui, ti)) {
            self.agents[ui].order = Order::Idle;
            return;
        }
        let goal = if waiting {
            self.ensure_occupancy();
            // A busy depot redirects the move around the requested dock.
            // Simultaneous requests see the same candidates. The ordinary
            // drive resolves their contention on arrival.
            self.nearby_ground_at(ui, Some((x, y)), self.tick, |gx, gy| {
                (!self.cell_on_shelter(ti, gx, gy)).then_some(false)
            })
        } else {
            Some((x, y))
        };
        if let Some((x, y)) = goal {
            self.agents[ui].order = Order::Move { x, y };
        }
    }

    /// Ground and air contacts buy the same full step, even when the
    /// remaining damage is smaller than that step.
    pub(in crate::battle) fn pay_for_service(
        &mut self,
        ui: usize,
        ti: usize,
        debit: &mut DebitRepair<'_>,
    ) -> Option<i32> {
        let dock = self.abilities.rows[ti].dock;
        let heal = i32::from(dock.step.max(1));
        let purchase = self.abilities.rows[ui].veteran.cost;
        let share = purchase / (self.unit_max_hp(ui) / heal).max(1) as u32;
        let cost = (u64::from(share) * u64::from(dock.percent_1000) / 1000).max(1) as u32;
        let side = self.units[ui].side;
        let paid = if self.campaign {
            match self.controlling_house(ui) {
                Some(slot) if Some(slot) != self.viewer_house(SIDE_PLAYER) => {
                    debit(RepairAccount::CampaignHouse(slot), cost)
                }
                None if side != SIDE_PLAYER => false,
                _ => self.spend_repair(SIDE_PLAYER, cost),
            }
        } else if side == SIDE_PLAYER || self.remote_human(side) {
            self.spend_repair(side, cost)
        } else {
            debit(RepairAccount::ComputerSeat(side), cost)
        };
        paid.then_some(heal)
    }

    fn push_service_cue(&mut self, pad: Unit, finished: bool) {
        self.facility_cues.push(FacilityCue::Serviced {
            tick: self.tick,
            building: pad.id,
            side: pad.side,
            x: pad.x,
            y: pad.y,
            finished,
        });
    }

    pub(in crate::battle) fn service_perimeter(
        &self,
        unit: u32,
        pad: Unit,
    ) -> impl Iterator<Item = (i32, i32)> + '_ {
        let (w, h) = self.footprint(pad.id).map_or((1, 1), |f| (f.w, f.h));
        exit_ring(w, h)
            .map(move |(dx, dy)| (pad.x + dx, pad.y + dy))
            .filter(move |&(x, y)| self.cell_playable(x, y) && self.passable_for(x, y, unit))
    }

    pub(in crate::battle) fn service_exit(&self, unit: u32, pad: Unit) -> Option<(i32, i32)> {
        self.service_perimeter(unit, pad).next()
    }

    /// The depot queues the exit on its last paid visit. A sealed perimeter
    /// keeps the berth occupied without restarting the arm or the billing clock.
    fn finish_service(&mut self, ti: usize, index: usize) {
        self.ensure_occupancy();
        let pad = self.units[ti];
        let unit = self.entries.pending[index].unit;
        let exit = self.service_exit(unit, pad);
        self.entries.pending[index].next_service = Some(Visit::Depart(exit));
        self.entries.service_departures += 1;
        let dock = &mut self.abilities.rows[ti].dock;
        if matches!(dock.arm, Some((true, _))) {
            dock.arm = Some((false, self.tick));
        }
    }

    /// Activate a queued departure before the vehicle's next movement visit.
    /// The drive owns the pivot, retained travel credit and cell reservations.
    pub(in crate::battle) fn release_serviced_vehicles(&mut self) {
        let mut i = 0;
        while self.entries.service_departures != 0 && i < self.entries.pending.len() {
            let pending = self.entries.pending[i];
            if let Some(Visit::Depart(exit)) = pending.next_service
                && let Some(ui) = self.index_of(pending.unit)
                && let Some(ti) = self.index_of(pending.building)
                && self.valid_entry_contact(pending, ui, ti)
                && !self.missed_contact_visit(pending.unit)
                && let Some((x, y)) = exit
                    .filter(|&(x, y)| self.passable_for(x, y, pending.unit))
                    .or_else(|| self.service_exit(pending.unit, self.units[ti]))
            {
                self.release_entry(i);
                self.agents[ui].order = Order::Move { x, y };
                self.abilities.pulses.push(AbilityPulse::RepairFinished {
                    unit: pending.unit,
                    pad: pending.building,
                });
                // A waiting client takes over the existing repair mission.
                // Its next visit runs independently of the incoming drive.
                if let Some(next) = self.entries.pending[i..]
                    .iter_mut()
                    .find(|p| p.kind == BuildingUse::Service && p.building == pending.building)
                {
                    let due = self
                        .tick
                        .saturating_add(self.abilities.rows[ti].dock.first_visit);
                    next.next_service = Some(Visit::Handoff {
                        previous: pending.unit,
                        due,
                    });
                }
            } else {
                i += 1;
            }
        }
    }

    /// When two clients meet head-on at the entrance, the one already in
    /// contact yields to the outgoing drive. Keep its reservation at the
    /// nearest free edge, clear of both cells of the outbound bend.
    fn yield_service_lane(&self, ui: usize, ti: usize, previous: u32) -> Option<(i32, i32)> {
        let other = self.index_of(previous)?;
        let Order::Move { x, y } = self.agents[other].order else {
            return None;
        };
        let leaving = self.units[other];
        let unit = self.units[ui];
        let pad = self.units[ti];
        let (gx, gy) = self.service_pad(ti);
        let ahead = (
            unit.x + (gx - unit.x).signum(),
            unit.y + (gy - unit.y).signum(),
        );
        if ahead != (leaving.x, leaving.y)
            || ahead == (gx, gy)
            || !self.adjacent_to_capture_target(ui, ti)
            || self.agents[ui].move_cooldown != 0
            || self.agents[ui].order != (Order::Move { x: gx, y: gy })
        {
            return None;
        }
        self.service_perimeter(unit.id, pad)
            .filter(|&cell| cell != (x, y) && cell != (unit.x, unit.y))
            .min_by_key(|&(a, b)| (a - unit.x).pow(2) + (b - unit.y).pow(2))
    }

    pub(super) fn tick_service(
        &mut self,
        ui: usize,
        ti: usize,
        index: usize,
        debit: &mut DebitRepair<'_>,
    ) {
        let visit = self.entries.pending[index].next_service;
        let (site, due) = match visit {
            Some(Visit::Depart(_)) => return,
            Some(Visit::RepairAt { site, due }) => (site, due),
            Some(Visit::Handoff { previous, due }) => {
                if let Some(site @ (x, y)) = self.yield_service_lane(ui, ti, previous) {
                    self.agents[ui].order = Order::Move { x, y };
                    self.entries.pending[index].next_service = Some(Visit::RepairAt { site, due });
                    return;
                }
                (self.service_pad(ti), due)
            }
            None => (self.service_pad(ti), 0),
        };
        let unit = self.units[ui];
        let pad = self.units[ti];
        if visit.is_none()
            && let Order::Move { x, y } = self.agents[ui].order
            && (x, y) != site
            && self.drive_can_settle(ui, x, y)
            && let Some(c) = self.cell_index(x, y)
            && let Some(mark) = self.layer_mark(c, self.agents[ui].mobility).checked_sub(1)
            && self.units.get(mark as usize).is_some_and(|u| u.id != unit.id)
            && self.agents[mark as usize].order == Order::Idle
            // Only close the queue along an open entrance. Behind an
            // impassable row, leave the approach around the corner clear.
            && self.cell_on_shelter(ti, x + (site.0 - x).signum(), y + (site.1 - y).signum())
            && let Some(front) = self.cell_index(x + (site.0 - x).signum(), y + (site.1 - y).signum())
            && self.vehicle_lane(ti, front, unit.id)
        {
            // The requested waiting square was taken during the approach.
            // Stay outside the workshop when closing up behind that client.
            let other = self.service_perimeter(unit.id, pad).min_by_key(|&(a, b)| {
                (
                    x.abs_diff(a) + y.abs_diff(b),
                    unit.x.abs_diff(a) + unit.y.abs_diff(b),
                )
            });
            if let Some((x, y)) = other {
                self.agents[ui].order = if (x, y) == (unit.x, unit.y) {
                    Order::Idle
                } else {
                    Order::Move { x, y }
                };
            }
        }
        if (unit.x, unit.y) != site {
            if self.agents[ui].order == Order::Idle && self.agents[ui].move_cooldown == 0 {
                // If a drive settled short of its yield point, the next
                // approach targets the normal pad again. Keep the visit due.
                if matches!(visit, Some(Visit::RepairAt { .. })) {
                    self.entries.pending[index].next_service = Some(Visit::RepairAt {
                        site: self.service_pad(ti),
                        due,
                    });
                }
                self.dispatch_service(ui, ti, index);
            }
            return;
        }
        if self.agents[ui].move_cooldown != 0 || self.tick < due {
            return;
        }
        let max = self.unit_max_hp(ui);
        if unit.hp >= max {
            self.finish_service(ti, index);
            return;
        }
        let active = matches!(self.abilities.rows[ti].dock.arm, Some((true, _)));
        // A one-way invitation gets a vehicle onto the pad. The vehicle
        // must also accept the facility before starting a paid repair.
        let (paid, due) = if self.campaign
            && self.entries.pending[index].service_houses.is_none()
            && !self.declared_ally(ui, ti)
        {
            let retry = self.abilities.rows[ti].dock.first_visit.max(1);
            (false, self.tick.saturating_add(retry))
        } else {
            self.service_step(ui, ti, active, debit)
        };
        if paid != active {
            self.abilities.rows[ti].dock.arm = Some((paid, self.tick));
        }
        if self.units[ui].hp >= max {
            self.finish_service(ti, index);
        } else {
            self.entries.pending[index].next_service = Some(Visit::RepairAt { site, due });
        }
    }

    /// One visit to a damaged client. The contact owns the animation and
    /// departure, while billing, announcements and the repair clock are shared.
    pub(in crate::battle) fn service_step(
        &mut self,
        ui: usize,
        ti: usize,
        active: bool,
        debit: &mut DebitRepair<'_>,
    ) -> (bool, u32) {
        let dock = self.abilities.rows[ti].dock;
        let Some(heal) = self.pay_for_service(ui, ti, debit) else {
            return (false, self.tick.saturating_add(dock.first_visit.max(1)));
        };
        let mut interval = u32::from(dock.period) + 1;
        if !active {
            // The first step starts the independent repair mission. Its
            // progress counter only begins on the next mission visit.
            interval = interval.saturating_add(dock.first_visit.saturating_sub(1));
            self.push_service_cue(self.units[ti], false);
        }
        self.heal_hitpoints(self.units[ui].id, heal);
        if self.units[ui].hp >= self.unit_max_hp(ui) {
            self.push_service_cue(self.units[ti], true);
        }
        (true, self.tick.saturating_add(interval))
    }
}

#[cfg(test)]
mod tests;
