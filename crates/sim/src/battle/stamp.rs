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
        self.stamp_electric_links(&mut state);
        self.stamp_control(&mut state);
        self.stamp_rubble(&mut state);
        self.stamp_mission_visits(&mut state);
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
        self.stamp_sinking(&mut state);
        self.stamp_infantry_ends(&mut state);
        self.stamp_deck_flights(&mut state);
        self.stamp_attitudes(&mut state);
        self.stamp_gates(&mut state);
        state.finish()
    }
}
