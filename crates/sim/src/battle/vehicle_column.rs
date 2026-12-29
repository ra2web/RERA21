//! Temporary shared entry for wheeled and tracked ground teams.
//! A path may point through moving traffic. A stride may never overlap it.
use super::{Battle, KIND_TANK, Order};

#[derive(Debug, Clone, Copy)]
pub(super) enum Probe {
    Entry(usize),
    Firing(usize),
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
    waiting: Option<Blocked>,
}

impl EntryDrive {
    pub(super) fn mix(&self, mix: &mut impl FnMut(u32)) {
        mix(self.cell as u32);
        mix(self.leader);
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

    pub(super) fn record_column_pair(&mut self, cell: usize, leader: u32, member: u32) {
        let entry = EntryDrive {
            cell,
            leader,
            waiting: None,
        };
        self.column_drives.entry(leader).or_insert(entry);
        self.column_drives.insert(member, entry);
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
