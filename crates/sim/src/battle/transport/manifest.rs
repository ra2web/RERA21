//! A preloaded team places only its carriers on the map. Its passengers
//! own IDs, orders and ability state, but no cells or birth events.
use super::{
    Admission, Battle, CargoEntry, KIND_BASE, KIND_TANK, MOBILITY_FLY, SIDE_ALLY, SIDE_ENEMY,
    SIDE_PLAYER, Unit,
};
use crate::battle::{MOBILITY_AMPHIBIOUS, idle_agent, rings::Rings};
use alloc::vec::Vec;

impl Battle {
    /// Spawn an already validated flight manifest in task-force order.
    /// Flying entries are transports. The last one carries the ground chain.
    /// The callback binds the indexed member's profiles and ownership only.
    /// Admission failure leaves all IDs, rows and report draws untouched.
    pub fn reinforce_loaded_flight(
        &mut self,
        members: &[(Unit, u8)],
        bind: impl FnMut(&mut Self, usize),
    ) -> bool {
        self.reinforce_loaded_team(members, None, bind)
    }

    /// Place an already validated team with all passengers aboard. The
    /// surface carrier index is absent for a flight. Only hosts reserve cells.
    pub fn reinforce_loaded_team(
        &mut self,
        members: &[(Unit, u8)],
        surface: Option<usize>,
        mut bind: impl FnMut(&mut Self, usize),
    ) -> bool {
        let Some((first, _)) = members.first() else {
            return false;
        };
        if !self.campaign
            || self.winner.is_some()
            || !matches!(first.side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY)
            || surface.is_some_and(|i| members.get(i).is_none_or(|(u, _)| u.kind != KIND_TANK))
            || first.id == 0
            || !self.can_append_unit_id(first.id)
            || members.windows(2).any(|w| w[0].0.id >= w[1].0.id)
            || members.iter().any(|(u, mode)| {
                u.side != first.side
                    || u.hp <= 0
                    || u.kind == KIND_BASE
                    || *mode > MOBILITY_AMPHIBIOUS
                    || (*mode == MOBILITY_FLY && (surface.is_some() || u.kind != KIND_TANK))
                    || matches!(u.x, i32::MIN | i32::MAX)
                    || matches!(u.y, i32::MIN | i32::MAX)
            })
        {
            return false;
        }
        // Aircraft reserve only their air layer and test for landing on bind.
        // Ground and naval transports use their own movement layer directly.
        let is_host = |i, mode| surface == Some(i) || mode == MOBILITY_FLY;
        self.ensure_occupancy();
        let mut craft = Vec::<(usize, Unit, u16)>::new();
        for (i, &(mut unit, mode)) in members.iter().enumerate().rev() {
            if !is_host(i, mode) {
                continue;
            }
            let cell = Rings::new(unit.x, unit.y, self.width, self.height).find(|&(x, y)| {
                self.spawn_cell_open_ready(x, y, mode)
                    && !craft
                        .iter()
                        .any(|(_, other, _)| (other.x, other.y) == (x, y))
            });
            let Some((x, y)) = cell else {
                return false;
            };
            (unit.x, unit.y) = (x, y);
            craft.push((i, unit, 0));
        }
        if craft.is_empty() || craft.len() == members.len() {
            return false;
        }
        let host = craft[0].1;
        let host_mode = members[craft[0].0].1;
        let mut pending = Vec::with_capacity(members.len() - craft.len());
        let mut hosts = craft.iter_mut().rev();
        for (i, &(unit, mode)) in members.iter().enumerate() {
            let report = self.allocate_unit_report();
            if is_host(i, mode) {
                let vehicle = hosts.next().expect("reserved transport");
                debug_assert_eq!(vehicle.0, i);
                vehicle.2 = report;
                continue;
            }
            // Supply a dense binding row without register_arrival: no
            // activation, occupancy stamp, infantry subcell or map scan.
            let slot = self.units.len();
            let mut agent = idle_agent();
            agent.mobility = mode;
            agent.report_variant = report;
            self.units.push(unit);
            self.agents.push(agent);
            self.on_unit_row_insert(slot);
            let assembled = self.assemble_spawned(unit.id, unit.side, unit.kind);
            debug_assert!(assembled);
            bind(self, i);
            let unit = self.units.pop().expect("passenger row");
            debug_assert_eq!(unit.id, members[i].0.id);
            let mut agent = self.agents.pop().expect("passenger agent");
            let ability = self.abilities.take_row(slot);
            agent.scan.ordered();
            agent.scan.visit = self.tick;
            self.note_spawned_id(unit.id);
            pending.push(CargoEntry {
                carrier_id: host.id,
                admission: Admission::Preloaded,
                size: agent.lift[2],
                unit,
                agent,
                ability,
                port: [0; 3],
                last_x: host.x,
                last_y: host.y,
                last_mobility: host_mode,
                shelter_size: None,
            });
        }
        // Publish the prepared holds after placement. A passenger can have
        // a greater ID than its carrier and is no longer a future spawn.
        for (i, unit, report) in craft.into_iter().rev() {
            assert!(
                self.place_arrival(unit, members[i].1, Some(report), None),
                "reserved transport slot"
            );
            bind(self, i);
        }
        self.transport.cargo.extend(pending);
        self.refresh_gunner(host.id);
        true
    }
}
