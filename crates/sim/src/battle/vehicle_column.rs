//! Moving traffic and temporary shared entry for ground vehicles.
//! A path may point through moving traffic. A stride may never overlap it.
use super::{Battle, KIND_TANK, Order, maneuvers::Maneuver};

#[derive(Debug, Clone, Copy)]
pub(super) enum Probe {
    Entry(usize),
    Firing(usize),
    Move(usize),
    Passing,
    Clearance(usize),
    Overtake { ui: usize, oi: usize, span: i32 },
}

#[derive(Debug, Clone, Copy)]
struct Blocked {
    destination: (i32, i32),
    retry: u32,
    detour: u32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct EntryDrive {
    cell: usize,
    leader: u32,
    wave: u32,
    waiting: Option<Blocked>,
}

impl EntryDrive {
    pub(super) fn mix(&self, mix: &mut impl FnMut(u32)) {
        mix(self.cell as u32);
        mix(self.leader);
        if self.wave != self.leader {
            mix(self.wave);
        }
        mix(u32::from(self.waiting.is_some()));
        if let Some(blocked) = self.waiting {
            mix(blocked.destination.0 as u32);
            mix(blocked.destination.1 as u32);
            mix(blocked.retry);
            mix(blocked.detour);
        }
    }
}

impl Battle {
    /// Both intervals are expressed in simulation steps.
    pub fn set_path_delays(&mut self, retry: u32, detour: u32) {
        self.path_delay = retry;
        self.blockage_path_delay = detour;
    }

    pub(super) fn record_column_pair(&mut self, cell: usize, leader: u32, member: u32, wave: u32) {
        let entry = EntryDrive {
            cell,
            leader,
            wave: leader,
            waiting: None,
        };
        self.column_drives.entry(leader).or_insert(entry);
        self.column_drives
            .insert(member, EntryDrive { wave, ..entry });
    }

    pub(super) fn column_wave(&self, mark: u32) -> u32 {
        let id = self.units[(mark - 1) as usize].id;
        self.column_drives.get(&id).map_or(id, |entry| entry.wave)
    }

    pub(super) fn same_column(&self, cell: usize, prior: usize, member: usize) -> bool {
        let Some(first) = self.column_drives.get(&self.units[prior].id) else {
            return false;
        };
        first.cell == cell
            && self
                .column_drives
                .get(&self.units[member].id)
                .is_some_and(|entry| entry.cell == cell && entry.leader == first.leader)
    }

    pub(super) fn reset_column_wait(&mut self, id: u32) {
        if let Some(entry) = self.column_drives.get_mut(&id) {
            entry.waiting = None;
        }
    }

    pub(super) fn column_waiting(&mut self, id: u32, destination: (i32, i32)) -> bool {
        let Some(entry) = self.column_drives.get_mut(&id) else {
            return false;
        };
        if let Some(blocked) = entry.waiting {
            if blocked.destination == destination {
                return self.tick < blocked.retry;
            }
            entry.waiting = None;
        }
        false
    }

    pub(super) fn column_may_follow(&self, id: u32) -> bool {
        self.column_drives.get(&id).is_some_and(|entry| {
            entry
                .waiting
                .is_none_or(|blocked| self.tick < blocked.detour)
        })
    }

    pub(super) fn column_traffic(&self, ui: usize, oi: usize) -> bool {
        if ui == oi
            || oi >= self.units.len()
            || self.units[oi].kind != KIND_TANK
            || self.units[oi].hp <= 0
            || !self.same_owner(ui, oi)
        {
            return false;
        }
        let peer = &self.agents[oi];
        peer.move_cooldown > 0
            || peer.ground_handoff
            || peer.motion.pace > 0
            || matches!(peer.order, Order::Move { .. })
    }

    pub(super) fn drive_probe(&self, ui: usize) -> Option<Probe> {
        if !self.is_ground_drive(ui) {
            return None;
        }
        let a = &self.agents[ui];
        if self.column_may_follow(self.units[ui].id) {
            Some(Probe::Entry(ui))
        } else if a.firing_goal.is_some() {
            Some(Probe::Firing(ui))
        } else if a.maneuver == Maneuver::None
            && self.may_wait_for_leader(ui)
            && self.directed_move(ui)
            && !self.column_drives.contains_key(&self.units[ui].id)
        {
            Some(self.passing_probe(ui).unwrap_or(Probe::Move(ui)))
        } else {
            None
        }
    }

    pub(super) fn probing_pass(&self) -> bool {
        matches!(
            self.column_probe,
            Some(Probe::Passing | Probe::Overtake { .. })
        )
    }

    pub(super) fn probing_overtake(&self) -> bool {
        matches!(self.column_probe, Some(Probe::Overtake { .. }))
    }

    /// Start a pass on a blocked handoff after the hull is facing the step.
    /// A peer just starting a stride still belongs to the departure queue.
    fn passing_probe(&self, ui: usize) -> Option<Probe> {
        let a = &self.agents[ui];
        let u = self.units[ui];
        let handoff = if self.is_ship_drive(ui) {
            a.motion.sail.at_handoff()
        } else {
            a.motion.track.handoff_tick == self.tick
        };
        if self.tick == 0 || !handoff || self.unit_on_bridge(u.id) {
            return None;
        }
        let Order::Move { x, y } = a.order else {
            return None;
        };
        let dx = (x - u.x).signum();
        let dy = (y - u.y).signum();
        if self.loco_facing_blocks(ui, dx, dy) {
            return None;
        }
        let cell = self.cell_index(u.x + dx, u.y + dy)?;
        let oi = self.occ[cell].checked_sub(1)? as usize;
        if !self.move_traffic(ui, oi) {
            return None;
        }
        let other = self.units[oi];
        let peer = &self.agents[oi];
        let m = &peer.motion;
        let pending = u16::from(oi > ui && !peer.ground_handoff);
        let elapsed = m
            .stride
            .saturating_sub(peer.move_cooldown)
            .saturating_sub(pending);
        // A throttle-driven stride has no fixed clock. Like the release
        // check below, wait until the hull has paid its first sample.
        let caught = if self.is_ship_drive(oi) {
            m.sail.underway() && !m.sail.at_origin()
        } else {
            m.track_clock
                && (peer.move_cooldown != 0 || (pending != 0 && m.track.handoff_tick == self.tick))
                && !m.track.at_origin(elapsed)
        };
        let ordinary = caught.then_some(Probe::Passing);
        if !caught && (peer.move_cooldown != 0 || peer.way.traffic_until.is_none()) {
            return None;
        }
        // A pass needs a lateral exit without reversing. In a one-cell
        // corridor the projected lane penalty would otherwise favor driving
        // back to its entrance. Keep following until a legal exit opens.
        let here = self.cell_index(u.x, u.y)?;
        let driver = self.ground_mover_at(u.id, a.mobility, Some(ui));
        if !super::ground_path::NEIGH8.iter().any(|&(ox, oy)| {
            (ox, oy) != (dx, dy)
                && ox * dx + oy * dy >= 0
                && self.cell_index(u.x + ox, u.y + oy).is_some_and(|to| {
                    self.ground_edge_arrive(here, to, false, &driver) == Some(false)
                })
        }) {
            return None;
        }
        let Order::Move { x: tx, y: ty } = peer.order else {
            return ordinary;
        };
        // A vehicle leaving the selected step at an angle isn't a lead
        // vehicle on our lane. Keep the route and wait for it to clear.
        if (dx, dy) != ((tx - other.x).signum(), (ty - other.y).signum())
            && self.traffic_step_to(u.id, cell)
        {
            return None;
        }
        if self.unit_on_bridge(other.id)
            || a.spec.map_or(0, |s| s.speed) <= peer.spec.map_or(0, |s| s.speed)
            || self.has_traffic_route(other.id)
            || self.has_passing_detour(other.id)
            || m.track.bending()
            || (other.x - i32::from(m.from_x), other.y - i32::from(m.from_y)) != (dx, dy)
        {
            return ordinary;
        }
        // Only extend a verified straight stride. An existing turn or detour
        // invalidates that projection. Stop at the first untraversable edge.
        let span = (tx - other.x).abs().max((ty - other.y).abs());
        if span < 2 || (other.x + dx * span, other.y + dy * span) != (tx, ty) {
            return ordinary;
        }
        let mover = self.ground_mover_at(other.id, peer.mobility, Some(oi));
        let mut from = cell;
        let mut steps = 0;
        const PATH_PREFIX: i32 = 24;
        for n in 1..=span.min(PATH_PREFIX) {
            let Some(to) = self.cell_index(other.x + n * dx, other.y + n * dy) else {
                break;
            };
            if self.high_deck_at(to)
                || (self.ground_edge_arrive(from, to, false, &mover) != Some(false)
                    && !self.occ[to]
                        .checked_sub(1)
                        .is_some_and(|mark| self.column_traffic(oi, mark as usize)))
            {
                break;
            }
            from = to;
            steps = n;
        }
        if steps >= 2 {
            Some(Probe::Overtake {
                ui,
                oi,
                span: steps,
            })
        } else {
            ordinary
        }
    }

    /// A moving obstruction costs four free edges. The leader's route
    /// and traffic within two cells each toggle the same extra penalty,
    /// so an overlap cancels that surcharge. The leader itself pays once.
    #[inline]
    pub(super) fn traffic_cost(&self, cell: usize, at: (i32, i32), upper: bool, base: u32) -> u32 {
        // A stationary friendly vehicle is more expensive to displace
        // than one already driving away. Only charge the occupied layer.
        if let Some(Probe::Clearance(ui)) = self.column_probe {
            return if !upper
                && self.occ[cell]
                    .checked_sub(1)
                    .is_some_and(|mark| self.friendly_roadblock(ui, mark as usize))
            {
                base * 8
            } else {
                base
            };
        }
        let Some(Probe::Overtake { ui, oi, span }) = self.column_probe else {
            return base;
        };
        // The projected lane and bend exits belong to the ground layer.
        if upper {
            return base;
        }
        let peer = self.units[oi];
        let me = self.units[ui];
        let (dx, dy) = (at.0 - peer.x, at.1 - peer.y);
        let r = dx.abs().max(dy.abs());
        let on_path = r > 0 && r <= span && (dx, dy) == ((peer.x - me.x) * r, (peer.y - me.y) * r);
        let marked = self.occ[cell]
            .checked_sub(1)
            .is_some_and(|index| self.column_traffic(ui, index as usize))
            || self.claimed_bend_exit(ui, at);
        let near = marked && r <= 2;
        let cost = if marked { base * 4 } else { base };
        if (on_path ^ near) && r != 0 {
            cost * 4
        } else {
            cost
        }
    }

    /// A vehicle can already have a destination before its first turn or
    /// stride. Follow only forward traffic headed the same way. The strict
    /// forward test keeps two vehicles from waiting on each other.
    pub(super) fn move_traffic(&self, ui: usize, oi: usize) -> bool {
        if !self.column_traffic(ui, oi) || !self.is_ground_drive(oi) || !self.unit_mobile(oi) {
            return false;
        }
        let Order::Move { x, y } = self.agents[ui].order else {
            return false;
        };
        let u = self.units[ui];
        let other = self.units[oi];
        let dx = (x - u.x).signum();
        let dy = (y - u.y).signum();
        let peer = &self.agents[oi];
        // A terminal reservation becomes idle before its last track
        // sample. Keep yielding while the peer is still driving away.
        let Order::Move { x: tx, y: ty } = peer.order else {
            return matches!(peer.order, Order::Idle)
                && self.fixed_ground_drive(oi)
                && peer.motion.track_clock
                && peer.move_cooldown != 0
                && (other.x, other.y) == (u.x + dx, u.y + dy)
                && dx * (other.x - i32::from(peer.motion.from_x))
                    + dy * (other.y - i32::from(peer.motion.from_y))
                    > 0;
        };
        // A peer on the goal or the next planned step may leave at an angle.
        // Align while waiting, and still check the live mark before entry.
        let way = ((tx - other.x).signum(), (ty - other.y).signum());
        ((dx, dy) == way
            || (dx * way.0 + dy * way.1 > 0
                && ((other.x, other.y) == (x, y)
                    || self
                        .cell_index(other.x, other.y)
                        .is_some_and(|cell| self.traffic_step_to(u.id, cell)))))
            && dx * (other.x - u.x) + dy * (other.y - u.y) > 0
    }

    pub(super) fn may_wait_for_leader(&self, ui: usize) -> bool {
        self.agents[ui]
            .way
            .traffic_until
            .is_none_or(|end| self.tick < end.get())
    }

    pub(super) fn wait_for_leader(&mut self, ui: usize) {
        let a = &mut self.agents[ui];
        if a.way.traffic_until.is_none() {
            a.way.traffic_until = core::num::NonZeroU32::new(
                self.tick.saturating_add(self.blockage_path_delay.max(1)),
            );
        }
        // A stopped hull cannot bank credit for a later stride.
        a.motion.carry = 0;
        a.motion.pace = 0;
    }

    /// Reservations advance one cell ahead of the hull. Until a leader
    /// has paid for its first track sample, it still obstructs its origin.
    pub(super) fn following_blocked(&self, ui: usize, cell: usize, (dx, dy): (i32, i32)) -> bool {
        if self.last_path_on_bridge() && self.high_deck_at(cell) {
            return false;
        }
        if let Some(mark) = self.occ[cell].checked_sub(1) {
            return self.move_traffic(ui, mark as usize);
        }
        let u = self.units[ui];
        let (x, y) = (u.x + dx, u.y + dy);
        if self.claimed_bend_exit(ui, (x, y)) {
            return true;
        }
        let Some(mark) = self
            .cell_index(x + dx, y + dy)
            .and_then(|ahead| self.occ[ahead].checked_sub(1))
        else {
            return false;
        };
        let oi = mark as usize;
        let a = &self.agents[oi];
        let m = &a.motion;
        if (i32::from(m.from_x), i32::from(m.from_y)) != (x, y)
            || m.from_bridge
            || !self.is_ground_drive(oi)
            || !self.column_traffic(ui, oi)
        {
            return false;
        }
        if self.is_ship_drive(oi) {
            return m.sail.at_origin();
        }
        // Fixed track clocks are decremented together. A vehicle still
        // awaiting its visit has only paid up through the previous tick.
        let pending = u16::from(oi > ui && !a.ground_handoff);
        let elapsed = m
            .stride
            .saturating_sub(a.move_cooldown)
            .saturating_sub(pending);
        a.move_cooldown != 0 && m.track_clock && m.track.at_origin(elapsed)
    }

    /// A vehicle already driving to the same firing position will clear its
    /// reservation. It is traversable for route planning only, never for entry.
    pub(super) fn firing_traffic(&self, ui: usize, oi: usize) -> bool {
        self.agents[ui].firing_goal.is_some()
            && self.agents.get(oi).is_some_and(|peer| {
                peer.move_cooldown != 0 && peer.firing_goal == self.agents[ui].firing_goal
            })
            && self.column_traffic(ui, oi)
    }

    pub(super) fn wait_for_column_traffic(
        &mut self,
        ui: usize,
        cell: usize,
        destination: (i32, i32),
    ) -> bool {
        let Some(mark) = self.occ[cell].checked_sub(1) else {
            return false;
        };
        if !self.column_traffic(ui, mark as usize) {
            return false;
        }
        let Some(entry) = self.column_drives.get_mut(&self.units[ui].id) else {
            return false;
        };
        let blocked = entry.waiting.get_or_insert(Blocked {
            destination,
            retry: self.tick,
            detour: self.tick.saturating_add(self.blockage_path_delay),
        });
        blocked.retry = self.tick.saturating_add(self.path_delay);
        true
    }
}

#[cfg(test)]
mod tests;
