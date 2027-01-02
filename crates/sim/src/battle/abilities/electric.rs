//! Infantry can use an electric secondary to supply a nearby building.
//! Keep active contacts in stable receiver / donor order, off the unit rows.
use super::super::chebyshev;
use super::{AbilityPulse, Battle, KIND_BASE, KIND_INFANTRY, Order};

impl Battle {
    pub(in crate::battle) fn can_supply_charge(&self, source: usize, target: usize) -> bool {
        self.abilities.rows[source].electric_charger
            && self.abilities.rows[target].overpower.enabled
            && self.units[target].kind == KIND_BASE
            && self.units[target].hp > 0
            && self.declared_ally(source, target)
            && !self.building_up(target)
            && self.agents[source]
                .spec
                .as_ref()
                .is_some_and(|s| s.secondary.is_some())
    }

    /// Idle sentries inspect the eight touching cells clockwise from north.
    /// Auto-acquisition is restricted to the same house. A directed shot
    /// may supply an ally without making it a general combat target.
    pub(in crate::battle) fn adjacent_receiver(&self, i: usize) -> Option<u32> {
        let unit = self.units[i];
        if !self.abilities.rows[i].electric_charger
            || unit.kind != KIND_INFANTRY
            || self.agents[i].order != Order::Idle
            || self.agents[i].move_cooldown != 0
            || self.is_berserk(unit.id)
        {
            return None;
        }
        (0..8).find_map(|direction| {
            let (dx, dy) = super::super::infantry_scatter::scatter_delta(0, direction);
            let cell = self.cell_index(unit.x + dx, unit.y + dy)?;
            let ti = self.occ[cell].checked_sub(1)? as usize;
            let target = self.units.get(ti)?;
            (self.same_owner(i, ti)
                && self.can_supply_charge(i, ti)
                && self.can_engage_target(i, ti)
                && self.in_attack_range(i, ti, chebyshev(unit.x, unit.y, target.x, target.y)))
            .then_some(target.id)
        })
    }

    pub(in crate::battle) fn charging_contact(&self, i: usize, ti: usize) -> bool {
        self.abilities.rows[i].electric_charger
            && self.can_supply_charge(i, ti)
            && match self.agents[i].order {
                Order::Guard { target } => target == self.units[ti].id && self.same_owner(i, ti),
                Order::Attack { target } => target == self.units[ti].id,
                _ => false,
            }
    }

    /// Only automatic charging yields to a threat. Keep the chosen receiver
    /// across visits, including when another building becomes available.
    pub(in crate::battle) fn visit_electric_guard(&mut self, i: usize) -> bool {
        if !self.abilities.rows[i].electric_charger {
            return false;
        }
        let receiver = match self.agents[i].order {
            Order::Idle => self.adjacent_receiver(i),
            Order::Guard { target }
                if self
                    .index_of(target)
                    .is_some_and(|ti| self.charging_contact(i, ti)) =>
            {
                Some(target)
            }
            _ => None,
        };
        let Some(target) = receiver else {
            return false;
        };
        // The charging mission checks weapon reach independently of the
        // passive search timer. Keep tracking an acquired enemy if it moves.
        if let Some(enemy) = self.nearest_hostile_in_weapon_range(i) {
            self.begin_counterattack(i, enemy);
        } else if self.agents[i].order == Order::Idle {
            self.agents[i].order = Order::Guard { target };
            self.watch_new_contact(i, target);
        }
        true
    }

    /// A repeated bolt from the same source sustains one contact.
    pub fn overpower_charge(&mut self, building: u32, charger: u32) -> bool {
        let (Some(bi), Some(ci)) = (self.index_of(building), self.index_of(charger)) else {
            return false;
        };
        if !self.can_supply_charge(ci, bi) || self.units[ci].hp <= 0 {
            return false;
        }
        let links = &mut self.abilities.electric_links;
        let Err(at) = links.binary_search(&(building, charger)) else {
            return false;
        };
        links.insert(at, (building, charger));
        let count = self.abilities.rows[bi].overpower.charger_count();
        self.set_charge_count(bi, count.saturating_add(1));
        true
    }

    fn set_charge_count(&mut self, bi: usize, count: u32) {
        let full = self.grid_supplied(bi);
        let state = &mut self.abilities.rows[bi].overpower;
        let before = state.is_overpowered();
        state.powered_full = full;
        state.charger_len = count;
        let active = state.is_overpowered();
        if active != before {
            self.abilities.pulses.push(AbilityPulse::OverpowerChanged {
                id: self.units[bi].id,
                active,
            });
        }
    }

    pub(in crate::battle) fn stamp_electric_links(&self, stamp: &mut crate::battle::SyncStamp) {
        if self.abilities.electric_links.is_empty() {
            return;
        }
        stamp.word(self.abilities.electric_links.len() as u32);
        let mut last = None;
        for &(receiver, source) in &self.abilities.electric_links {
            stamp.word(receiver);
            stamp.word(source);
            if last != Some(receiver) {
                last = Some(receiver);
                if let Some(i) = self.index_of(receiver) {
                    let power = self.abilities.rows[i].overpower;
                    stamp.word(power.charger_count());
                    stamp.word(u32::from(power.powered_full));
                }
            }
        }
    }

    pub(super) fn tick_overpower(&mut self) {
        let mut read = 0;
        let mut kept = 0;
        while read < self.abilities.electric_links.len() {
            let id = self.abilities.electric_links[read].0;
            let receiver = self.index_of(id);
            let start = kept;
            while let Some(&(building, charger)) = self.abilities.electric_links.get(read) {
                if building != id {
                    break;
                }
                read += 1;
                if let Some(bi) = receiver
                    && let Some(ci) = self.index_of(charger)
                    && self.units[ci].hp > 0
                    && self.charging_contact(ci, bi)
                    && self.can_engage_target(ci, bi)
                    && self.in_attack_range(
                        ci,
                        bi,
                        chebyshev(
                            self.units[ci].x,
                            self.units[ci].y,
                            self.units[bi].x,
                            self.units[bi].y,
                        ),
                    )
                {
                    self.abilities.electric_links[kept] = (id, charger);
                    kept += 1;
                }
            }
            if let Some(bi) = receiver {
                self.set_charge_count(bi, (kept - start) as u32);
            }
        }
        self.abilities.electric_links.truncate(kept);
    }
}
