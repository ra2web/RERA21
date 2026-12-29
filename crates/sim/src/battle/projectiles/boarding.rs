//! A launched passenger has one live roster entry and no ground occupancy.
//! The projectile owns its motion. The next object update resolves contact.

use super::{Battle, Flight};
use crate::battle::KIND_INFANTRY;

#[derive(Clone, Copy)]
pub(super) struct Landing {
    from: u32,
    host: u32,
    launched: u32,
    origin: (i32, i32),
    damage: i32,
    slot: u8,
    connected: bool,
}

impl Battle {
    /// Called both for weapon selection and again when committing queued fire.
    pub(in crate::battle) fn can_launch_parasite(&self, ai: usize, ti: usize, slot: u8) -> bool {
        if !self.agents[ai].ballistics[usize::from(slot)].limbo_launch {
            return true;
        }
        let source = self.stance_weapon_source(ai, slot);
        !self.warhead_effects(self.units[ai].id, source).parasite
            || (ai != ti && !self.units[ai].in_parasite_limbo() && self.parasite_target_ok(ti))
    }

    pub(super) fn boarding_contact(&mut self, flight: Flight, hit: bool) {
        // A proximity fuse can trigger over the launch-time aim point.
        // Boarding follows the original live host, never a cell occupant.
        let connected = hit
            && self.index_of(flight.to_id).is_some_and(|i| {
                let target = self.units[i];
                target.hp > 0 && !target.in_parasite_limbo()
            });
        let landing = Landing {
            from: flight.from_id,
            host: flight.to_id,
            launched: flight.missile.map_or_else(
                || flight.due_tick.saturating_sub(u32::from(flight.flight)),
                |m| m.launched,
            ),
            origin: (flight.from_x, flight.from_y),
            damage: flight.damage,
            slot: flight.slot,
            connected,
        };
        if connected {
            self.projectiles.landings.push(landing);
        } else {
            self.land_boarder(landing);
        }
    }

    pub(in crate::battle) fn resolve_landings(&mut self) {
        if self.projectiles.landings.is_empty() {
            return;
        }
        self.ensure_occupancy();
        for i in 0..self.projectiles.landings.len() {
            self.land_boarder(self.projectiles.landings[i]);
        }
        self.projectiles.landings.clear();
    }

    /// Resolve host attachment or infantry replacement before death effects.
    fn land_boarder(&mut self, landing: Landing) {
        self.defer_death_chain(|b| b.place_boarder(landing));
    }

    fn place_boarder(&mut self, landing: Landing) {
        self.set_boarding_infantry(landing.from, false);
        let Some(ai) = self.index_of(landing.from) else {
            return;
        };
        let source = self.units[ai];
        if source.hp <= 0 || !source.in_parasite_limbo() {
            return;
        }
        let mut destination = landing.origin;
        let mut spot = self.unit_sub_cell(source.id);
        let mut deck = self.unit_on_bridge(source.id);
        let mut facing = None;
        let mut replaced = false;
        if landing.connected
            && let Some(ti) = self.index_of(landing.host)
            && self.valid_parasite_host(ti)
        {
            // Failed contact does not cancel the host's approach timer.
            // A delayed flight must never overwrite a newer reservation.
            self.finish_boarding(landing.host, landing.launched);
            if self.units[ti].kind != KIND_INFANTRY {
                if self.land_parasite(ai, ti, landing.damage, landing.slot) {
                    return;
                }
            } else {
                let victim = self.units[ti];
                let target_deck = self.unit_on_bridge(victim.id);
                let target_spot = self.unit_sub_cell(victim.id);
                let target_facing = self.body_yaw32(victim.id);
                self.warhead_hit(ai, ti, landing.damage, landing.slot, None);
                if self.units[ti].hp <= 0 {
                    self.occ_clear_unit_cells(ti);
                    destination = (victim.x, victim.y);
                    deck = target_deck;
                    spot = target_spot;
                    facing = target_facing;
                    replaced = true;
                }
            }
        }
        // A lost lock returns to the release site. Never displace another
        // occupant or search for an unrelated host at the impact coordinate.
        let (x, y) = destination;
        let Some(cell) = self.cell_index(x, y) else {
            self.units[ai].hp = 0;
            return;
        };
        if !replaced && !self.passable_for(x, y, source.id) {
            self.units[ai].hp = 0;
            return;
        }
        self.write_bridge_flag(ai, deck);
        if source.kind == KIND_INFANTRY && self.infantry_claim_at(source.id, x, y, spot).is_none() {
            self.units[ai].hp = 0;
            return;
        }
        (self.units[ai].x, self.units[ai].y) = destination;
        let mode = self.unit_occ_mode(ai);
        if deck && self.high_deck_at(cell) {
            let lane = self.deck_traffic.entry(cell).or_default();
            if lane.id == 0 {
                lane.id = source.id;
            }
        } else if self.layer_mark(cell, mode) == 0 {
            self.set_layer_mark(cell, mode, ai as u32 + 1);
        }
        if let Some(yaw) = facing {
            self.set_landed_heading(ai, yaw);
        }
        self.agents[ai].reentered = core::num::NonZeroU32::new(self.tick);
        self.invalidate_targeting_index();
        self.resume_after_boarding(ai);
        if replaced {
            self.on_cell_entered(ai, landing.origin, destination);
            self.pickup_on_landing(ai);
        }
    }
}

#[cfg(test)]
mod tests;
