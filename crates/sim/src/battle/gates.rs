//! A gate keeps its foundation even when a unit crosses it. A route may
//! anticipate an opening, but only the actual next stride can request one.

use super::{Battle, KIND_BASE, MOBILITY_FLY, SyncStamp};

#[derive(Clone, Copy)]
pub(super) struct Gate {
    travel: u32,
    delay: u32,
    position: u32,
    opening: bool,
    hold: u32,
}

impl Battle {
    /// Register the gate on the reserved foundation. Rebinding building
    /// access after a transfer must not interrupt motion or eject traffic.
    pub fn set_gate(&mut self, id: u32, travel: u32, delay: u32) {
        if self.footprint(id).is_some()
            && let alloc::collections::btree_map::Entry::Vacant(slot) = self.gates.entry(id)
        {
            slot.insert(Gate {
                travel: travel.max(1),
                delay,
                position: 0,
                opening: false,
                hold: 0,
            });
            self.invalidate_structure_paths();
        }
    }

    /// Distance from closed and total travel, both in simulation ticks.
    pub fn gate_position(&self, id: u32) -> Option<(u32, u32)> {
        self.gates.get(&id).map(|g| (g.position, g.travel))
    }

    /// The gate owner grants passage. An enemy cannot request an opening
    /// but can follow traffic through a gate that is already fully open.
    pub(super) fn gate_route(&self, ti: usize, mover: u32) -> bool {
        let target = self.units[ti];
        target.kind == KIND_BASE
            && self.gates.get(&target.id).is_some_and(|g| {
                target.hp > 0
                    && !self.building_up(ti)
                    && self
                        .index_of(mover)
                        .is_some_and(|ui| g.position == g.travel || self.declared_ally(ti, ui))
            })
    }

    /// None for ordinary cells. A closed gate keeps the mover in its
    /// current cell with its route and order intact while the arm lifts.
    pub(super) fn request_gate(&mut self, ui: usize, cell: usize) -> Option<bool> {
        if self.gates.is_empty() || self.agents[ui].mobility == MOBILITY_FLY {
            return None;
        }
        let ti = self.occ[cell].checked_sub(1)? as usize;
        let gate = self.units[ti].id;
        let state = self.gates.get(&gate)?;
        if state.position == state.travel {
            return Some(true);
        }
        if self.gate_route(ti, self.units[ui].id) {
            // A fresh request during closing reverses the current stroke.
            self.gates.get_mut(&gate)?.opening = true;
        }
        Some(false)
    }

    pub(super) fn visit_gate(&mut self, ti: usize) {
        let unit = self.units[ti];
        let Some(mut g) = self.gates.get(&unit.id).copied() else {
            return;
        };
        // A failed search during construction may have sealed this corridor.
        if self.structure_completed_at(unit.id) == Some(self.tick) {
            self.invalidate_structure_paths();
        }
        if g.opening {
            g.position += 1;
            if g.position == g.travel {
                g.opening = false;
                g.hold = g.delay;
                self.invalidate_structure_paths();
            }
        } else if g.position == g.travel {
            let Some(fp) = self.footprint(unit.id) else {
                return;
            };
            let occupied = (unit.y..unit.y + fp.h).any(|y| {
                (unit.x..unit.x + fp.w).any(|x| {
                    self.cell_index(x, y).is_some_and(|cell| {
                        let mark = self.occ[cell];
                        mark != 0 && mark != ti as u32 + 1
                    })
                })
            });
            if occupied {
                g.hold = g.delay;
            } else if g.hold > 0 {
                g.hold -= 1;
            } else {
                g.position -= 1;
                self.invalidate_structure_paths();
            }
        } else if g.position > 0 {
            g.position -= 1;
        } else {
            return;
        }
        self.gates.insert(unit.id, g);
    }

    pub(super) fn stamp_gates(&self, state: &mut SyncStamp) {
        for (&id, gate) in &self.gates {
            if gate.position != 0 || gate.opening {
                state.word(id);
                state.word(gate.position);
                state.word(u32::from(gate.opening));
                state.word(gate.hold);
            }
        }
    }
}
