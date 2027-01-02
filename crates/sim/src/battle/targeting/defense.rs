//! Observe idle guards on an immutable roster. Timers, pending targets,
//! threat scoring, predicted damage and orders all stay on the caller.
use super::super::{Battle, Order};
use super::{Contact, ContactSource, Scan};
use alloc::vec::Vec;
use core::ops::Range;

/// A few recent bucket indices with a verified single owner. A collision
/// only evicts a hint, never substitutes one bucket for another.
pub(super) type FriendlyBuckets = [Option<(usize, u8)>; 16];

#[derive(Default)]
pub(in crate::battle) struct DefenseBlock {
    start: usize,
    scans: Vec<(usize, Option<Scan>)>,
    contacts: Vec<Contact>,
}

impl DefenseBlock {
    pub(in crate::battle) fn rows(&self) -> Range<usize> {
        self.start..self.start + self.scans.len()
    }

    pub(in crate::battle) fn observe(&mut self, battle: &Battle, rows: Range<usize>) {
        self.start = rows.start;
        self.scans.clear();
        self.contacts.clear();
        // The roster and index are immutable only for this observation.
        let mut friendly = FriendlyBuckets::default();
        // Bound scratch space in unusually dense clusters. Once full,
        // remaining observers use the normal live scan with no target cap.
        let budget = rows.len().saturating_mul(8);
        for ui in rows {
            let start = self.contacts.len();
            let agent = &battle.agents[ui];
            let unit = &battle.units[ui];
            // This only decides which observations to cache. The live visit
            // still checks every mission and weapon gate before using a row.
            let scan = if start < budget
                && unit.hp > 0
                && battle.is_combatant(unit.side)
                && agent.order == Order::Idle
                && !agent.worker
                && !agent.hunting
                && !agent.sleeping
                && (battle.targeting_delay == 0 || battle.tick >= agent.scan.next)
                && battle.has_weapon(ui)
            {
                battle.collect_guard_contacts(
                    ui,
                    battle.hostile_side_hint(ui),
                    &mut self.contacts,
                    ContactSource::Defense(&mut friendly),
                    None,
                )
            } else {
                None
            };
            if scan.is_none() {
                self.contacts.truncate(start);
            }
            self.scans.push((start, scan));
        }
    }

    pub(super) fn choose(&self, battle: &mut Battle, ui: usize) -> Option<Option<u32>> {
        let i = ui - self.start;
        let (start, scan) = self.scans[i];
        let end = self
            .scans
            .get(i + 1)
            .map_or(self.contacts.len(), |next| next.0);
        Some(battle.resolve_guard_scan(ui, &self.contacts[start..end], scan?, None))
    }
}
