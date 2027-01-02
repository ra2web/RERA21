//! Flight control state in aircraft id order. Current position alone cannot
//! distinguish a committed attack from a recall or a delayed approach.
use super::{Aircraft, AirliftStage, Battle, DeckPhase, Flight, Heading, Leg, PadService};
use crate::battle::SyncStamp;

fn phase(leg: Leg) -> (u32, u32) {
    match leg {
        Leg::Parked => (0, 0),
        Leg::Outbound => (1, 0),
        Leg::Approach { remaining } => (2, remaining),
        Leg::MissedApproach => (3, 0),
        Leg::Reposition { remaining } => (4, remaining),
        Leg::Release => (5, 0),
        Leg::BreakAway { remaining } => (6, remaining.into()),
        Leg::Egress { remaining } => (7, remaining),
        Leg::Returning => (8, 0),
        Leg::Landing { center_at } => (9, center_at),
        Leg::Airlift(stage) => match stage {
            AirliftStage::Inbound => (10, 0),
            AirliftStage::Releasing => (11, 0),
            AirliftStage::Handoff => (12, 0),
            AirliftStage::Departing => (13, 0),
            AirliftStage::FlyBy => (14, 0),
        },
        Leg::Deck(phase) => match phase {
            DeckPhase::Forming => (15, 0),
            DeckPhase::Assembling => (16, 0),
            DeckPhase::Designate => (17, 0),
            DeckPhase::Approach(left) => (18, left),
            DeckPhase::Retry(left) => (19, left),
            DeckPhase::Check => (20, 0),
            DeckPhase::Release => (21, 0),
            DeckPhase::Pass => (22, 0),
            DeckPhase::Clear(left) => (23, left),
            DeckPhase::Egress(at) => (24, at),
            DeckPhase::Returning => (25, 0),
            DeckPhase::Docked => (26, 0),
            DeckPhase::Rejoin => (27, 0),
            DeckPhase::Depart => (28, 0),
            DeckPhase::Settling => (29, 0),
        },
        Leg::Holding => (30, 0),
        Leg::Settling => (31, 0),
    }
}

fn heading(stamp: &mut SyncStamp, mut course: Heading) {
    stamp.word(course.target().into());
    stamp.word(course.raw().into());
    course.advance();
    stamp.word(course.raw().into());
}

impl Flight {
    fn stamp(&self, stamp: &mut SyncStamp) {
        let (leg, timer) = phase(self.leg);
        stamp.word(leg);
        stamp.word(timer);
        stamp.word(u32::from(self.strike));
        stamp.word(self.enter_check);
        stamp.word(self.target);
        stamp.word(self.aim.into());
        stamp.word(self.height);
        stamp.word(self.lift.into());
        stamp.word(self.ammo.into());
        match self.service {
            PadService::Idle => stamp.optional(None),
            PadService::Reload(ticks) => stamp.optional(Some(ticks)),
            PadService::Repair { due, active } => {
                stamp.word(2);
                stamp.word(due);
                stamp.word(active.into());
            }
            PadService::WaitForExit => stamp.word(3),
            PadService::AirfieldRepair(due) => {
                stamp.word(4);
                stamp.word(due);
            }
        }
        heading(stamp, self.course);
        heading(stamp, self.mount);
        stamp.word(u32::from(self.deck_pose.is_some()));
        if let Some((course, mount)) = self.deck_pose {
            heading(stamp, course);
            heading(stamp, mount);
        }
        stamp.wide(self.thrust.raw());
        stamp.word(self.previous_yaw.into());
        stamp.word(self.launch_attitude.course.into());
        stamp.word(self.launch_attitude.pitch as u32);
        stamp.word(self.launch_attitude.roll as u32);
        for v in self.previous_position {
            stamp.word(v as u32);
        }
        for (x, y) in [self.offset, self.delta] {
            stamp.point((x.into(), y.into()));
        }
        stamp.word(self.approach.is_some().into());
        if let Some(p) = self.approach {
            stamp.point(p);
        }
        stamp.word(self.waypoint.is_some().into());
        if let Some(cell) = self.waypoint {
            stamp.point(cell);
        }
        // Flights without a fixed target keep their existing digest.
        if let Some(cell) = self.cell {
            stamp.word(2);
            stamp.point(cell);
        }
        stamp.word(self.home.is_some().into());
        if let Some(berth) = self.home {
            stamp.word(berth.pad);
            stamp.word(berth.slot.into());
            stamp.point((berth.x, berth.y));
            stamp.word(berth.z);
        }
    }
}

impl Battle {
    pub(in crate::battle) fn stamp_deck_flights(&self, stamp: &mut SyncStamp) {
        for (&pad, airport) in &self.airfield.airports {
            for dock in &airport.slots {
                if let Some(id) = dock.contact {
                    stamp.word(pad);
                    stamp.word(dock.berth.slot.into());
                    stamp.word(id);
                }
            }
        }
        stamp.word(self.airfield.aircraft.len() as u32);
        for (&id, Aircraft { state, .. }) in &self.airfield.aircraft {
            stamp.word(id);
            state.stamp(stamp);
            if let Some(i) = self.index_of(id) {
                let a = &self.agents[i];
                stamp.word(a.sortie_home);
                stamp.word(a.naval.ammo.into());
                stamp.word(a.naval.crash_left.into());
                stamp.word(a.naval.missile_stage.into());
                stamp.word(a.naval.missile_left.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(f: &Flight) -> u64 {
        let mut stamp = SyncStamp::new(1);
        f.stamp(&mut stamp);
        stamp.finish()
    }

    #[test]
    fn contact_digest_distinguishes_billing_phase_and_deadline() {
        let services = [
            PadService::Idle,
            PadService::Reload(10),
            PadService::AirfieldRepair(10),
            PadService::AirfieldRepair(11),
            PadService::Repair {
                due: 10,
                active: false,
            },
            PadService::Repair {
                due: 10,
                active: true,
            },
            PadService::Repair {
                due: 11,
                active: true,
            },
            PadService::WaitForExit,
        ];
        let stamps = services.map(|service| {
            sample(&Flight {
                service,
                ..Default::default()
            })
        });
        for (i, stamp) in stamps.iter().enumerate() {
            assert!(!stamps[..i].contains(stamp));
        }
    }

    #[test]
    fn deck_digest_separates_missions_braking_and_subcell_aim() {
        let mut f = Flight {
            leg: Leg::Deck(DeckPhase::Clear(3)),
            ..Default::default()
        };
        let first = sample(&f);
        f.leg = Leg::Deck(DeckPhase::Egress(3));
        let changed = sample(&f);
        assert_ne!(first, changed);
        f.leg = Leg::Deck(DeckPhase::Egress(4));
        assert_ne!(changed, sample(&f));
        let time = sample(&f);
        f.approach = Some((0, 0));
        assert_ne!(time, sample(&f));
        let steady = sample(&f);
        f.thrust.advance(1, 1, 0);
        assert_ne!(steady, sample(&f));
        let steady = sample(&f);
        f.enter_check = 1;
        assert_ne!(steady, sample(&f));
        let steady = sample(&f);
        f.course.set(8192, 45);
        assert_ne!(steady, sample(&f));
    }

    #[test]
    fn digest_separates_fixed_cells_from_a_flight_without_a_target() {
        let sights = [None, Some((0, 0)), Some((0, 1)), Some((1, 0))];
        let stamps = sights.map(|cell| {
            sample(&Flight {
                leg: Leg::Outbound,
                cell,
                ..Default::default()
            })
        });
        for (i, stamp) in stamps.iter().enumerate() {
            assert!(!stamps[..i].contains(stamp));
        }
    }
}
