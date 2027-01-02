//! Campaign script load / unload over team member ids.
//! Full prefers air carriers, then naval carriers for naval teams. It embarks
//! instantly, opcode 14 approaches via [`Battle::scenario_board_one`].
//!
//! Script boarding may use flying carriers; the player [`Battle::board`] API
//! rejects Air-zone hosts (c3459be EnterTransport contract). Script unload
//! force-clears holds ([`Battle::scenario_unload_one`]); player DeploySelected
//! soft-unload (Gunner keeps last rider) lives on transport / match deploy.
//! Dying-carrier escape / air liquidation is handled in [`super::transport`]
//! before cull.

use alloc::vec::Vec;

use super::{Battle, KIND_BASE, KIND_TANK, MOBILITY_FLY, SIDE_ALLY, SIDE_ENEMY, SIDE_PLAYER};

/// Carrier priority, from lowest to highest.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CarrierClass {
    Ground,
    Naval,
    Air,
}

impl Battle {
    /// Whether `id` is a living on-map kind-1 unit with lift capacity.
    pub fn script_carrier(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.units[i].hp > 0 && self.has_transport_hold(i))
    }

    fn has_transport_hold(&self, i: usize) -> bool {
        self.units[i].kind == KIND_TANK && self.agents[i].lift[0] > 0
    }

    /// Load team members onto preferred carriers among `ids`.
    ///
    /// Returns `true` when nothing remains to board and no passenger in `ids`
    /// is still pending approach. `instant` embarks with [`Battle::embark_at`]
    /// (Full preload, no campaign Enter); otherwise one eligible passenger
    /// approaches per call (real board may raise Enter on arrival).
    /// Rejects non-campaign, ended battles, and sides outside 0/1/2 (no mutation).
    pub fn script_load(&mut self, side: u8, ids: &[u32], instant: bool) -> bool {
        if !self.lift_script_ok(side) {
            return true;
        }
        if ids.is_empty() {
            return true;
        }
        if instant {
            self.script_load_instant(side, ids);
            return !ids.iter().any(|&id| self.scenario_pending(id));
        }
        self.script_load_approach(side, ids)
    }

    /// Unload carriers listed in `ids`. Returns `true` when every listed
    /// carrier hold is empty; blocked exits leave cargo for the next tick.
    /// Rejects non-campaign, ended battles, and sides outside 0/1/2 (no mutation).
    pub fn script_unload(&mut self, side: u8, ids: &[u32]) -> bool {
        if !self.lift_script_ok(side) {
            return true;
        }
        for &id in ids {
            let _ = self.scenario_unload_one(side, id);
        }
        !ids.iter().any(|&id| self.lift_carrier_has_cargo(id))
    }

    /// Team boarding always approaches in play. Instant preload belongs to
    /// reinforcements and is not available through the house command path.
    pub fn ai_team_cargo(&mut self, side: u8, ids: &[u32], unload: bool) -> bool {
        if !self.ai_team_active(side) {
            return false;
        }
        if !unload {
            return self.script_load_approach(side, ids);
        }
        for &id in ids {
            let _ = self.scenario_unload_one(side, id);
        }
        !ids.iter().any(|&id| self.lift_carrier_has_cargo(id))
    }

    /// For a ferry service, vehicles equipped with empty passenger seats
    /// are still riders. Only the designated vessel may take reservations.
    pub fn ai_team_embark(&mut self, side: u8, riders: &[u32], ferry: u32) -> bool {
        self.ai_team_active(side) && self.approach_carriers(side, riders, &[ferry])
    }

    /// Campaign script gate: active campaign, no winner, side in {0,1,2}.
    fn lift_script_ok(&self, side: u8) -> bool {
        self.campaign
            && self.winner.is_none()
            && matches!(side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY)
    }

    fn script_load_instant(&mut self, side: u8, ids: &[u32]) {
        let mut carriers = Vec::new();
        self.lift_carriers(side, ids, true, &mut carriers);
        if carriers.is_empty() {
            return;
        }

        let mut used: Vec<(u32, u32)> = Vec::new();
        for &carrier in &carriers {
            let seed = self.lift_cargo_slots(carrier);
            if seed > 0 {
                used.push((carrier, seed));
            }
        }

        let mut passengers = Vec::new();
        for &id in ids {
            if carriers.contains(&id) {
                continue;
            }
            if self.lift_passenger_ok(side, id) {
                passengers.push(id);
            }
        }

        for pid in passengers {
            let Some(ui) = self.index_of(pid) else {
                continue;
            };
            let size = self.agents[ui].lift[2];
            if size == 0 {
                continue;
            }
            let mut chosen = None;
            for &carrier in carriers.iter().rev() {
                let Some(ci) = self.index_of(carrier) else {
                    continue;
                };
                if self.units[ci].side != side || self.units[ci].hp <= 0 {
                    continue;
                }
                let capacity = self.agents[ci].lift[0];
                let limit = self.agents[ci].lift[1];
                if size > limit {
                    continue;
                }
                let occupied = lift_used_get(&used, carrier);
                if occupied.saturating_add(u32::from(size)) > u32::from(capacity) {
                    continue;
                }
                chosen = Some(carrier);
                break;
            }
            let Some(carrier) = chosen else {
                continue;
            };
            self.cancel_capture(&[pid]);
            self.cancel_garrison(&[pid]);
            let Some(ui) = self.index_of(pid) else {
                continue;
            };
            // Full / instant preload: same cargo path, never campaign Enter.
            self.embark_at(ui, size, carrier, false);
            lift_used_add(&mut used, carrier, size);
        }
    }

    fn script_load_approach(&mut self, side: u8, ids: &[u32]) -> bool {
        // A long walk can span many team visits. Reuse the order scratch
        // while the independent passenger reservations are in flight.
        let mut carriers = core::mem::take(&mut self.order_ids);
        self.lift_carriers(side, ids, false, &mut carriers);
        let done = self.approach_carriers(side, ids, &carriers);
        self.order_ids = carriers;
        done
    }

    fn approach_carriers(&mut self, side: u8, ids: &[u32], carriers: &[u32]) -> bool {
        let pending = ids.iter().any(|&id| self.scenario_pending(id));
        if carriers.is_empty() {
            return !pending;
        }

        let mut waiting_for_approach = pending;
        for &pid in ids {
            if carriers.contains(&pid) || !self.lift_passenger_ok(side, pid) {
                continue;
            }
            let Some(ui) = self.index_of(pid) else {
                continue;
            };
            let size = self.agents[ui].lift[2];
            if size == 0 {
                continue;
            }
            let mut boarded = false;
            for &carrier in carriers.iter().rev() {
                let Some(ci) = self.index_of(carrier) else {
                    continue;
                };
                if self.units[ci].side != side || self.units[ci].hp <= 0 {
                    continue;
                }
                let capacity = self.agents[ci].lift[0];
                let limit = self.agents[ci].lift[1];
                // Sharing a ground entrance is not a completed approach.
                // Keep looking for another carrier until the pair separates.
                if self.units[ui].kind == super::KIND_INFANTRY
                    && self.agents[ci].mobility != MOBILITY_FLY
                    && self.units[ci].x == self.units[ui].x
                    && self.units[ci].y == self.units[ui].y
                {
                    waiting_for_approach |= size <= limit
                        && self
                            .lift_cargo_slots(carrier)
                            .saturating_add(u32::from(size))
                            <= u32::from(capacity);
                    continue;
                }
                if self.scenario_board_one(side, pid, size, carrier, capacity, limit) {
                    boarded = true;
                    break;
                }
            }
            if !boarded {
                // No seat for this passenger — try the next; excess is skipped.
                continue;
            }
            // Issue one new Enter per visit. Approaches can overlap, but
            // even an immediate transfer must wait for earlier riders.
            return !pending
                && !self.scenario_pending(pid)
                && !self.lift_has_boardable(side, ids, carriers);
        }
        !waiting_for_approach
    }

    // Full checks the team's Naval flag independently of movement zones.
    // A swimmer can use ground transports. In-play boarding only distinguishes
    // aircraft from surface vehicles. Preserve team order within each class.
    fn lift_carriers(&self, side: u8, ids: &[u32], preload: bool, carriers: &mut Vec<u32>) {
        let mut preferred = CarrierClass::Ground;
        carriers.clear();
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            if self.units[i].side != side || !self.units[i].has_combat_position() {
                continue;
            }
            let host = self.has_transport_hold(i);
            let class = if host && self.agents[i].mobility == MOBILITY_FLY {
                CarrierClass::Air
            } else if preload && self.agents[i].naval.naval {
                CarrierClass::Naval
            } else {
                CarrierClass::Ground
            };
            if class > preferred {
                preferred = class;
                carriers.clear();
            }
            if host && class == preferred {
                carriers.push(id);
            }
        }
    }

    fn lift_passenger_ok(&self, side: u8, id: u32) -> bool {
        if self.is_carried(id) || self.scenario_pending(id) {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let u = self.units[ui];
        if u.side != side || !u.has_combat_position() {
            return false;
        }
        if u.kind == KIND_BASE || self.agents[ui].mobility == MOBILITY_FLY {
            return false;
        }
        if self.is_controlled(id) {
            return false;
        }
        if self.control_links().any(|(controller, _)| controller == id) {
            return false;
        }
        // Already hauling cargo — no nested boarding.
        if self.lift_carrier_has_cargo(id) {
            return false;
        }
        true
    }

    fn lift_has_boardable(&self, side: u8, ids: &[u32], carriers: &[u32]) -> bool {
        for &pid in ids {
            if carriers.contains(&pid) || !self.lift_passenger_ok(side, pid) {
                continue;
            }
            let Some(ui) = self.index_of(pid) else {
                continue;
            };
            let size = self.agents[ui].lift[2];
            if size == 0 {
                continue;
            }
            for &carrier in carriers {
                let Some(ci) = self.index_of(carrier) else {
                    continue;
                };
                if self.units[ci].side != side || self.units[ci].hp <= 0 {
                    continue;
                }
                let capacity = self.agents[ci].lift[0];
                let limit = self.agents[ci].lift[1];
                if size > limit {
                    continue;
                }
                let occupied = self.lift_cargo_slots(carrier);
                if occupied.saturating_add(u32::from(size)) <= u32::from(capacity) {
                    return true;
                }
            }
        }
        false
    }

    fn lift_carrier_has_cargo(&self, id: u32) -> bool {
        // Encapsulated count — no private cargo walk / passengers() scan.
        self.cargo_count(id) > 0
    }

    /// Occupied lift size for `carrier` (cargo + pending reservations).
    fn lift_cargo_slots(&self, carrier: u32) -> u32 {
        self.transport_occupied_size(carrier)
    }
}

fn lift_used_get(used: &[(u32, u32)], carrier: u32) -> u32 {
    used.iter()
        .find(|(id, _)| *id == carrier)
        .map(|(_, n)| *n)
        .unwrap_or(0)
}

fn lift_used_add(used: &mut Vec<(u32, u32)>, carrier: u32, size: u8) {
    if let Some((_, n)) = used.iter_mut().find(|(id, _)| *id == carrier) {
        *n = n.saturating_add(u32::from(size));
    } else {
        used.push((carrier, u32::from(size)));
    }
}

#[cfg(test)]
mod tests;
