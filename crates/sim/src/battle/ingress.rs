//! Infantry approach missions run on a deadline independent of stride length.
//! Their first visit precedes the first spot reservation. The landing itself
//! is settled by boarding, engineers or garrison on the ordinary movement tick.

use super::Battle;

impl Battle {
    pub fn set_ingress_ticks(&mut self, capture: u32, enter: u32) {
        self.capture_ticks = capture;
        self.enter_ticks = enter;
    }

    pub(super) fn begin_ingress(&mut self, ui: usize) {
        self.agents[ui].ingress_visit = if self.is_walking_infantry(ui) {
            self.tick.saturating_add(1)
        } else {
            0
        };
    }

    /// Invalid reservations are released by the normal settlement pass.
    /// Skip movement as well as the timer draw on the rejection tick.
    pub(super) fn visit_ingress(&mut self, ui: usize) -> bool {
        let agent = &self.agents[ui];
        if self.tick < agent.ingress_visit {
            return true;
        }
        let (valid, period) = if let Some(target) = agent.engineer_target {
            (self.engineer_visit_valid(ui, target), self.capture_ticks)
        } else if let Some(target) = agent.garrison_target {
            (
                self.pending_shelter(ui, target).is_some(),
                self.capture_ticks,
            )
        } else if let Some(target) = agent.facility_ingress {
            (
                self.reserved_ingress(ui, target).is_some(),
                self.enter_ticks,
            )
        } else if let Some(valid) = self.pending_board_visit(ui) {
            (valid, self.enter_ticks)
        } else {
            // A scripted replacement may clear the old approach directly.
            self.agents[ui].ingress_visit = 0;
            return true;
        };
        if !valid {
            return false;
        }
        let interval = self.next_mission_interval(period);
        self.agents[ui].ingress_visit = self.tick.saturating_add(interval);
        true
    }
}

#[cfg(test)]
mod tests;
