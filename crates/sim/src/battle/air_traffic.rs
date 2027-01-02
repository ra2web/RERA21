//! Destinations and landing sites are exclusive. Aircraft passing through a
//! column retain separate positions and remain visible to area queries.
use super::Battle;
use alloc::collections::btree_map::Entry;

const SECTORS: i32 = 20;

/// A flight keeps its place in a sector until it crosses its boundary.
/// Occupancy rebuilds and intermediate cell changes preserve the entry tick.
#[derive(Default, Clone, Copy, Debug)]
pub(super) struct Membership {
    sector: u16,
    pub(super) entered: u32,
}

impl Membership {
    pub(super) fn stamp(self) -> Option<(u32, u32)> {
        (self.sector != 0).then_some((u32::from(self.sector), self.entered))
    }
}

impl Battle {
    /// In transit, aircraft share the map column but retain independent
    /// positions and altitude. Exclusive berths are reserved separately.
    pub(super) fn move_airframe_column(&mut self, i: usize, x: i32, y: i32) -> bool {
        let unit = self.units[i];
        if (unit.x, unit.y) == (x, y) {
            return true;
        }
        let Some(new) = self.cell_index(x, y) else {
            return false;
        };
        let Some(old) = self.cell_index(unit.x, unit.y) else {
            return false;
        };
        let mark = i as u32 + 1;
        self.release_air_mark(old, mark);
        self.claim_air_mark(new, mark);
        self.units[i].x = x;
        self.units[i].y = y;
        true
    }

    pub(super) fn air_sector(&self, cell: (i32, i32)) -> (i32, i32) {
        // The grid includes the unused zero coordinate.
        let axis = |pos: i32, size: i32| {
            let span = size.saturating_sub(1) / SECTORS;
            // A dimension smaller than the sector count has one list.
            pos.checked_div(span).unwrap_or(0).clamp(0, SECTORS - 1)
        };
        (axis(cell.0, self.width), axis(cell.1, self.height))
    }

    pub(super) fn claim_air_mark(&mut self, cell: usize, mut mark: u32) {
        let (x, y) = self.air_sector(self.cell_xy(cell));
        let sector = (1 + x + y * SECTORS) as u16;
        let membership = &mut self.agents[mark as usize - 1].air_membership;
        if membership.sector != sector {
            *membership = Membership {
                sector,
                entered: self.tick,
            };
        }
        let mut head = match self.air_occ.entry(cell) {
            Entry::Vacant(slot) => {
                slot.insert(mark);
                return;
            }
            Entry::Occupied(slot) => slot,
        };
        let primary = head.get_mut();
        if *primary == mark {
            return;
        }
        // Keep a parked aircraft accessible to its airfield. Within the
        // flight layer the highest roster mark represents the column, even
        // after a full occupancy rebuild in stable id order.
        let key = |m: u32| {
            let a = &self.agents[m as usize - 1];
            (
                a.motion.air_height == 0
                    && a.motion.jet == 0
                    && a.naval.rocket_key == 0
                    && !self
                        .control
                        .in_magnetic_transit(self.units[m as usize - 1].id),
                m,
            )
        };
        if key(mark) > key(*primary) {
            core::mem::swap(primary, &mut mark);
        }
        let stack = self.air_transit.entry(cell).or_default();
        if let Err(pos) = stack.binary_search(&mark) {
            stack.insert(pos, mark);
        }
    }

    pub(super) fn release_air_mark(&mut self, cell: usize, leaving: u32) {
        let Entry::Occupied(mut head) = self.air_occ.entry(cell) else {
            return;
        };
        if let Entry::Occupied(mut slot) = self.air_transit.entry(cell) {
            let stack = slot.get_mut();
            if *head.get() == leaving {
                *head.get_mut() = stack.pop().expect("nonempty transit column");
            } else if let Ok(pos) = stack.binary_search(&leaving) {
                stack.remove(pos);
            }
            if stack.is_empty() {
                slot.remove();
            }
        } else if *head.get() == leaving {
            head.remove();
        }
    }
}

/// Resolve equal airborne scores using the scan's sector order. The center
/// comes first, the four axes are read from outside in, and each quadrant
/// starts with its diagonal. Reach and eligibility are checked independently.
pub(super) fn sector_order(origin: (i32, i32), point: (i32, i32)) -> i32 {
    let (dx, dy) = (point.0 - origin.0, point.1 - origin.1);
    let (x, y) = (dx.abs(), dy.abs());
    match (dx, dy) {
        (0, 0) => 0,
        (1.., 0) => SECTORS - x,
        (0, ..0) => 2 * SECTORS - y,
        (0, 1..) => 3 * SECTORS - y,
        (..0, 0) => 4 * SECTORS - x,
        _ => {
            let quadrant = 2 * i32::from(dx > 0) + i32::from(dy > 0);
            let span = SECTORS + 2;
            let base = 4 * SECTORS + quadrant * span;
            match (x, y) {
                _ if x == y => base + x,
                (2, 1) => base + SECTORS,
                (1, 2) => base + SECTORS + 1,
                // Longer weapon ranges can reach sectors outside the diagonal
                // and its two adjacent probes. Keep their scores eligible but
                // never compare entry times from unrelated sector lists.
                _ => 4 * SECTORS + 4 * span + (quadrant * SECTORS + x) * SECTORS + y,
            }
        }
    }
}
