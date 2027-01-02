//! Additional synchronized state for diagnostics. Keep the save journal's
//! existing checks intact so an older replay can still validate its stamps.
use super::Battle;

/// Accumulates logical fields in visit order. Keep native struct layout,
/// collection capacity and presentation queues out of the comparison.
pub struct SyncStamp(u64);

impl SyncStamp {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn word(&mut self, value: u32) {
        self.0 = (self.0 ^ u64::from(value)).wrapping_mul(1_099_511_628_211);
    }

    pub fn wide(&mut self, value: u64) {
        self.word(value as u32);
        self.word((value >> 32) as u32);
    }

    pub fn optional(&mut self, value: Option<u32>) {
        self.word(u32::from(value.is_some()));
        if let Some(v) = value {
            self.word(v);
        }
    }

    pub fn point(&mut self, (x, y): (i32, i32)) {
        self.word(x as u32);
        self.word(y as u32);
    }

    pub fn finish(self) -> u64 {
        self.0
    }
}

impl Battle {
    /// Extends the roster, terrain and scenario stream with in-progress
    /// combat and orders. This check is independent of render or input sampling.
    pub fn sync_stamp(&self) -> u64 {
        let mut state = SyncStamp::new(self.save_stamp());
        state.word(self.charges.len() as u32);
        for &id in &self.charges {
            state.word(id);
            let armed = self.index_of(id).map(|i| &self.agents[i]);
            state.optional(armed.and_then(|a| a.charge_until));
            state.optional(armed.and_then(|a| a.charge_attacker));
            state.optional(armed.and_then(|a| a.charge_owner).map(u32::from));
        }
        // Cloning sites are visited in registration order, not sorted by ID.
        state.word(self.entries.cloning_sites.len() as u32);
        for &site in &self.entries.cloning_sites {
            state.word(site);
        }
        self.stamp_electric_links(&mut state);
        self.stamp_control(&mut state);
        self.stamp_rubble(&mut state);
        self.stamp_bridges(&mut state);
        // Two soldiers can occupy the same map cell with different movement origins.
        let spots = self.assigned_sub_cells();
        state.word(spots.len() as u32);
        for (id, spot) in spots {
            state.word(id);
            state.word(u32::from(spot));
        }
        self.stamp_mission_visits(&mut state);
        for i in 0..self.units.len() {
            self.stamp_relief(i, &mut state);
            // Peers can agree on a target and still be braking for different
            // hover stations. Include the reservation before they diverge.
            let agent = &self.agents[i];
            if agent.motion.jet != 0 && self.units[i].kind == super::KIND_INFANTRY {
                agent
                    .motion
                    .jet_leg
                    .stamp_steering(self.units[i].id, &mut state);
            }
            if agent.motion.jet != 0
                && let Some((x, y)) = agent.firing_goal
            {
                state.word(self.units[i].id);
                state.point((x.into(), y.into()));
            }
        }
        for transfer in &self.scripted_warps {
            transfer.stamp(&mut state);
        }
        for (&cell, waiting) in &self.door_crowds {
            state.word(cell as u32);
            state.word(waiting.len() as u32);
            for &id in waiting {
                state.word(id);
            }
        }
        self.stamp_arrival_contacts(&mut state);
        self.stamp_service_visits(&mut state);
        self.stamp_factory_exits(&mut state);
        self.stamp_recruits(&mut state);
        self.stamp_projectile_payloads(&mut state);
        self.stamp_sonic(&mut state);
        self.stamp_wing_missions(&mut state);
        self.stamp_delay_kills(&mut state);
        self.stamp_temporal(&mut state);
        self.stamp_sinking(&mut state);
        self.stamp_infantry_ends(&mut state);
        self.stamp_deck_flights(&mut state);
        self.stamp_attitudes(&mut state);
        self.stamp_gates(&mut state);
        state.finish()
    }
}

#[cfg(test)]
mod tests {
    use crate::battle::{Battle, KIND_INFANTRY, SIDE_PLAYER, Unit};
    use alloc::vec;

    #[test]
    fn starting_rank_affects_only_the_diagnostic_stamp() {
        let mut battle = Battle::new(
            3,
            3,
            vec![Unit {
                id: 1,
                side: SIDE_PLAYER,
                kind: KIND_INFANTRY,
                x: 1,
                y: 1,
                hp: 100,
            }],
            vec![false; 9],
        );
        let saved = battle.save_stamp();
        let unplaced = battle.sync_stamp();
        battle.place_veterancy(1, 0);
        let rookie = battle.sync_stamp();
        assert_ne!(rookie, unplaced);
        battle.place_veterancy(1, -25);
        let recruit = battle.sync_stamp();
        assert_ne!(recruit, rookie);
        battle.place_veterancy(1, 25);
        assert_ne!(recruit, battle.sync_stamp());
        assert_ne!(rookie, battle.sync_stamp());
        assert!(battle.seed_veterancy(1, 100));
        let veteran = battle.sync_stamp();
        assert_ne!(rookie, veteran);
        assert_eq!(saved, battle.save_stamp());
        assert!(battle.seed_veterancy(1, 100));
        assert_eq!(veteran, battle.sync_stamp());
        assert!(battle.seed_veterancy(1, 200));
        assert_ne!(veteran, battle.sync_stamp());
        assert_eq!(saved, battle.save_stamp());
    }

    #[test]
    fn sub_cell_assignments_affect_only_the_diagnostic_stamp() {
        let soldier = |id| Unit {
            id,
            side: SIDE_PLAYER,
            kind: KIND_INFANTRY,
            x: 1,
            y: 1,
            hp: 100,
        };
        let stamps = |plan: &[(u32, u8)]| {
            let battle = Battle::new_with_infantry_plan(
                3,
                3,
                vec![soldier(1), soldier(2)],
                vec![false; 9],
                Some(17),
                plan,
            );
            (battle.save_stamp(), battle.sync_stamp())
        };
        let opening = stamps(&[(1, 2), (2, 4)]);
        assert_eq!(opening, stamps(&[(2, 4), (1, 2)]));
        let swapped = stamps(&[(1, 4), (2, 2)]);
        assert_eq!(opening.0, swapped.0);
        assert_ne!(opening.1, swapped.1);
    }
}
