//! Object clicks choose one pointer but are interpreted by each selected member.
use super::{Battle, KIND_BASE, Order, SIDE_NEUTRAL};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberAction {
    Occupy,
    Capture,
    Infiltrate,
    Repair,
    Demolish,
    Plant,
    Disarm,
    Fire,
    /// Weapon attack with a demolition pointer, distinct from entering a building.
    Sabotage,
    /// Weapon attack with the airstrike pointer, independent of the warhead effect.
    Airstrike,
    Approach,
    NoEnter,
    NoFire,
    /// A passenger or driver enters independently of the other members.
    EnterFacility,
}

impl Battle {
    fn pointer_actor(&self, ui: usize) -> bool {
        self.player_controls_at(ui) && !self.units[ui].in_parasite_limbo()
    }

    /// Higher priority wins. Within a class use the nearest center in world
    /// space, retaining selection order on equal quantized distances.
    pub(super) fn pointer_member(&self, ids: &[u32], target: u32) -> Option<u32> {
        let ti = self.index_of(target)?;
        if !self.units[ti].has_combat_position() {
            return None;
        }
        self.pointer_member_at(ids, self.object_center_256(ti))
    }

    /// The cursor uses one representative even when the order has several recipients.
    pub fn cell_pointer_member(&self, ids: &[u32], x: i32, y: i32) -> Option<u32> {
        if !self.in_bounds(x, y) {
            return None;
        }
        if let [id] = ids {
            return self.pointer_actor(self.index_of(*id)?).then_some(*id);
        }
        self.pointer_member_at(ids, [x * 256, y * 256, 0])
    }

    fn pointer_member_at(&self, ids: &[u32], point: [i32; 3]) -> Option<u32> {
        ids.iter()
            .copied()
            .filter_map(|id| {
                let ui = self.index_of(id)?;
                let unit = self.units[ui];
                if !self.pointer_actor(ui) {
                    return None;
                }
                let spec = self.agents[ui].spec.as_ref();
                let priority = if self.is_berserk(id) {
                    0
                } else if self.is_warped(id) || !self.weapon_powered(ui) {
                    1
                } else if !spec.is_some_and(|s| s.targets != 0 || s.secondary.is_some()) {
                    2
                } else if unit.kind == KIND_BASE {
                    3
                } else if spec.is_some_and(|s| {
                    s.secondary.as_ref().map_or(s.damage > 0, |second| {
                        (i64::from(s.damage) + i64::from(second.damage)) / 2 > 0
                    })
                }) {
                    5
                } else {
                    4
                };
                let origin = self.object_center_256(ui);
                let square = (0..3)
                    .map(|axis| u64::from(origin[axis].abs_diff(point[axis])).pow(2))
                    .sum::<u64>();
                Some((id, priority, super::range_square(square).isqrt()))
            })
            .min_by_key(|&(_, priority, distance)| (core::cmp::Reverse(priority), distance))
            .map(|(id, _, _)| id)
    }

    /// Whether the unit carries any weapon, usable against the target or not.
    pub(super) fn armed(&self, ui: usize) -> bool {
        self.agents[ui].special.engineer
            || self.agents[ui]
                .spec
                .as_ref()
                .is_none_or(|s| s.targets != 0 || s.secondary.is_some())
    }

    pub(super) fn directed_fire(&self, ui: usize, ti: usize) -> bool {
        let home = self.agents[ui].sortie_home;
        if home != 0 {
            // A sortie borrows the current designation, never a durable
            // permission to attack the victim's whole side.
            return !self.agents[ui].retaliate
                && matches!(self.agents[ui].order, Order::Attack { target } if target == self.units[ti].id)
                && self.index_of(home).is_some_and(|hi| {
                    self.units[ui].side == self.units[hi].side && self.wing_designation(hi, ti)
                });
        }
        self.charging_contact(ui, ti)
            || self.forced_designation(ui, ti)
            || self.answers_fire(ui, ti)
            || self.objective_designation(ui, ti)
    }

    /// Return fire names one attacker. It never extends to its neighbors.
    pub(super) fn answers_fire(&self, ui: usize, ti: usize) -> bool {
        self.agents[ui].explicit_fire == Some(super::ExplicitFire::Answer)
            && (self.units[ti].side == SIDE_NEUTRAL || self.hostile_contact(ui, ti))
            && self.units[ti].hp > 0
            && matches!(self.agents[ui].order, Order::Attack { target } | Order::Guard { target }
                if target == self.units[ti].id)
    }

    /// Holds for the ordered building alone, and only while the team's house
    /// has not declared its owner an ally.
    fn objective_designation(&self, ui: usize, ti: usize) -> bool {
        self.agents[ui].explicit_fire == Some(super::ExplicitFire::Objective)
            && !self.agents[ui].retaliate
            && matches!(self.agents[ui].order, Order::Attack { target } if target == self.units[ti].id)
            && self.units[ti].hp > 0
            && !self.declared_ally(ui, ti)
    }

    pub(super) fn forced_designation(&self, ui: usize, ti: usize) -> bool {
        self.player_controls_at(ui)
            && self.agents[ui].explicit_fire
                == Some(super::ExplicitFire::Forced(self.units[ti].side))
            && !self.agents[ui].retaliate
            && matches!(self.agents[ui].order, Order::Attack { target } if target == self.units[ti].id)
            && self.units[ti].hp > 0
    }

    fn member_action(&self, id: u32, ti: usize, open: bool) -> Option<MemberAction> {
        use MemberAction::*;
        let ui = self.index_of(id)?;
        let tgt = self.units[ti];
        if ui == ti
            || !self.pointer_actor(ui)
            || self.is_berserk(id)
            || self.agents[ui].motion.bridge_fall != 0
        {
            return None;
        }
        let target = tgt.id;
        if self.can_disarm_charge(id, target) {
            return Some(Disarm);
        }
        if self.can_plant_charge(id, target) {
            return Some(Plant);
        }
        if tgt.kind == KIND_BASE {
            if let Some(capture) = self.engineer_target(id, target)
                && self.ivan_ticks_for(target, self.units[ui].side).is_none()
            {
                return Some(if capture { Capture } else { Repair });
            }
            if self.can_infiltrate(id, target) {
                return Some(Infiltrate);
            }
            if self.can_demolish(id, target) {
                return Some(Demolish);
            }
            if self.group_facility_entry(ui, ti) {
                return Some(EnterFacility);
            }
            if open && self.garrison_occupant_ok(ui, ti) {
                return Some(Occupy);
            }
            if self.is_player_engineer(id) {
                // A civilian object without any service is refused like a
                // vehicle, not like a closed door.
                return if tgt.side == SIDE_NEUTRAL && !self.engineer_service_site_at(ui, ti) {
                    self.unit_mobile(ui).then_some(Approach)
                } else {
                    Some(NoEnter)
                };
            }
        }
        let neutral = tgt.side == SIDE_NEUTRAL;
        if neutral && !self.armed(ui) {
            // Without a weapon there is no attack to refuse. The click
            // inspects the object.
            return None;
        }
        // A deployed vehicle may move on a separate command, but a
        // refused shot must not implicitly pack it and issue that move.
        let can_approach = || !self.is_braced(ui) && self.unit_mobile(ui);
        if tgt.kind == KIND_BASE && self.approach_refused_facility(ui, ti) {
            return can_approach().then_some(Approach);
        }
        if neutral && self.declared_ally(ui, ti) {
            return can_approach().then_some(Approach);
        }
        if self.hostile_contact(ui, ti) || neutral {
            if self.damage_immune(ti) && !self.c4_pair(ui, ti) {
                return (self.armed(ui) && can_approach()).then_some(Approach);
            }
            if self.accepts_player_attack(ui, ti) {
                return Some(self.attack_action(ui, ti, false));
            }
            if self.bunker_stops_planter(ui, ti) {
                return None;
            }
            let mobile = can_approach();
            // An armed unit that cannot fire on the structure still gets a
            // move order, including when its warhead cannot affect this armor.
            if mobile
                && tgt.kind == KIND_BASE
                && self.armed(ui)
                && (!neutral || self.control_primary(&self.agents[ui]))
                && !self.infantry_holds_ground_at(ui)
            {
                return Some(Approach);
            }
            if mobile || self.infantry_holds_ground_at(ui) {
                return Some(NoFire);
            }
        }
        None
    }

    fn attack_action(&self, ui: usize, ti: usize, forced: bool) -> MemberAction {
        if self.c4_target(ui, ti, forced) {
            return MemberAction::Sabotage;
        }
        if self.is_bridge_hut(ti) && self.can_plant_charge(self.units[ui].id, self.units[ti].id) {
            return MemberAction::Plant;
        }
        if self.units[ui].kind == super::KIND_INFANTRY
            && self.agents[ui]
                .ballistics
                .iter()
                .any(|gun| gun.sabotage_cursor || gun.mig_attack_cursor)
            && let Some(gun) = self.selected_ballistics(ui, ti)
        {
            if gun.sabotage_cursor {
                return MemberAction::Sabotage;
            }
            if gun.mig_attack_cursor && self.units[ti].kind == KIND_BASE && self.agents[ti].can_c4 {
                return MemberAction::Airstrike;
            }
        }
        MemberAction::Fire
    }

    /// Resolve the artwork for an admitted attack, including forced fire.
    /// The chosen member only supplies a pointer. Orders still use each member's weapon.
    pub fn attack_pointer(&self, ids: &[u32], target: u32) -> Option<MemberAction> {
        let ti = self.index_of(target)?;
        if !self.units[ti].has_combat_position() {
            return None;
        }
        let ui = match ids {
            [id] => self.index_of(*id)?,
            _ => self.index_of(self.pointer_member_at(ids, self.object_center_256(ti))?)?,
        };
        if !self.pointer_actor(ui) {
            return None;
        }
        Some(self.attack_action(ui, ti, true))
    }

    pub fn attack_slot(&self, id: u32, target: u32) -> Option<u8> {
        self.select_engage_weapon(self.index_of(id)?, self.index_of(target)?)
            .map(|(slot, _)| slot)
    }

    pub fn ground_attack_slot(&self, id: u32, x: i32, y: i32) -> Option<u8> {
        let ui = self.index_of(id)?;
        if !self.pointer_actor(ui) {
            return None;
        }
        self.ground_weapon(ui, x, y).map(|(slot, _)| slot)
    }

    /// An attack reticle only promises immediate reach for a single attacker.
    /// Group commands can involve different weapons and movement orders.
    pub fn attack_in_reach(&self, ids: &[u32], target: u32) -> bool {
        let [id] = ids else { return false };
        let (Some(ai), Some(ti)) = (self.index_of(*id), self.index_of(target)) else {
            return false;
        };
        let (a, t) = (&self.units[ai], &self.units[ti]);
        ai != ti
            && self.pointer_actor(ai)
            && t.has_combat_position()
            && self.designated_weapon_reaches(ai, ti, super::chebyshev(a.x, a.y, t.x, t.y))
    }

    /// A refused shot still brings the unit to a mobile target or to any
    /// object of a map owner.
    fn approaches_refused(&self, ti: usize) -> bool {
        self.units[ti].kind != KIND_BASE || self.units[ti].side == SIDE_NEUTRAL
    }

    /// A building click names its center cell. Choose a nearby reachable
    /// destination before distributing the formation around that point.
    fn approach_destination(&mut self, id: u32, ti: usize) -> Option<(i32, i32)> {
        let target = self.units[ti];
        if target.kind != KIND_BASE {
            return Some((target.x, target.y));
        }
        let ui = self.index_of(id)?;
        let mode = self.agents[ui].mobility;
        let (w, h) = self.structure_size(target.id).unwrap_or((1, 1));
        let center = (target.x + w / 2, target.y + h / 2);
        if mode == super::MOBILITY_FLY || self.agents[ui].motion.jet != 0 {
            return Some(center);
        }
        self.ensure_occupancy();
        let u = self.units[ui];
        let zone = self.island_id(u.x, u.y, self.unit_on_bridge(id), id);
        let mover = self.ground_mover_at(id, mode, Some(ui));
        let perimeter = self.approach_refused_facility(ui, ti);
        self.nearby_ground_for(center, &mover, None, 1, self.tick, |_, x, y| {
            if perimeter && self.cell_on_shelter(ti, x, y) {
                return None;
            }
            let (_, deck) = self.move_surface_at(x, y, mode, Some((ui, mover)))?;
            zone.is_none_or(|z| self.slot_in_zone((x, y), deck, z))
                .then_some(deck)
        })
    }

    /// Hover is read-only and does not run path finding or materialize ids.
    pub fn group_pointer(&self, ids: &[u32], target: u32) -> Option<MemberAction> {
        let ti = self.index_of(target)?;
        if self.winner.is_some() || !self.units[ti].has_combat_position() {
            return None;
        }
        let open = self.shelter_open(ti);
        let owner = self.pointer_member(ids, target)?;
        let primary = self.member_action(owner, ti, open);
        // A gunner can only approach an immune hut. Show a repair order
        // when another selected member can actually restore the bridge.
        if primary == Some(MemberAction::Approach)
            && ids.len() > 1
            && self.is_bridge_hut(ti)
            && let Some(id) = ids.iter().copied().find(|&id| self.is_player_engineer(id))
            && let Some(action) = self.member_action(id, ti, open)
        {
            return Some(action);
        }
        // A mobile unit without a suitable weapon still approaches its
        // target. A denied cursor must not discard the current selection.
        if primary == Some(MemberAction::NoFire)
            && (self.approaches_refused(ti) || self.infantry_holds_ground(owner))
        {
            return primary;
        }
        if matches!(
            primary,
            Some(MemberAction::NoEnter | MemberAction::NoFire) | None
        ) {
            // A refusal is actionable only if another member can respond.
            let other = ids
                .iter()
                .copied()
                .filter(|id| *id != owner)
                .filter_map(|id| self.member_action(id, ti, open))
                .find(|a| !matches!(a, MemberAction::NoEnter | MemberAction::NoFire))?;
            return primary.or(Some(other));
        }
        primary
    }

    /// Revalidate on release. Invalid members never consume another member's
    /// seat, cancel its approach, or turn a neutral house into an enemy.
    pub fn order_group_target(&mut self, mut ids: Vec<u32>, target: u32) -> Vec<u32> {
        use MemberAction::*;
        if self.group_pointer(&ids, target).is_none() {
            ids.clear();
            return ids;
        }
        let ti = self.index_of(target).expect("validated target");
        let open = self.shelter_open(ti);
        let tgt = self.units[ti];
        ids.sort_unstable();
        ids.dedup();
        let mut attacks = Vec::new();
        let mut approaches = Vec::new();
        let mut entrants = Vec::new();
        ids.retain(|&id| match self.member_action(id, ti, open) {
            Some(Capture) => self.capture(id, target),
            Some(Infiltrate) => self.infiltrate(id, target),
            Some(Repair) => self.repair_building(id, target),
            Some(EnterFacility) => {
                entrants.push(id);
                false
            }
            Some(Occupy) => self.approach_shelter(id, target),
            Some(Demolish) => self.demolish(id, target),
            Some(Plant) => self.order_place_bomb(&[id], target, false) > 0,
            Some(Disarm) => !self.order_disarm_charge(&[id], target).is_empty(),
            Some(Fire | Sabotage | Airstrike) => {
                attacks.push(id);
                false
            }
            Some(Approach | NoFire) if self.infantry_holds_ground(id) => {
                self.index_of(id).is_some_and(|ui| self.pack_timed_area(ui))
            }
            Some(Approach) => {
                approaches.push(id);
                false
            }
            Some(NoFire) if self.approaches_refused(ti) => {
                approaches.push(id);
                false
            }
            _ => false,
        });
        if !attacks.is_empty() {
            if tgt.side == SIDE_NEUTRAL {
                let accepted = self.order_force_attack(&attacks, target, false);
                debug_assert_eq!(accepted as usize, attacks.len());
                ids.extend_from_slice(&attacks);
            } else {
                ids.extend_from_slice(self.order_attack_now(&attacks, target));
            }
        }
        if let Some(&id) = approaches.first()
            && let Some((x, y)) = self.approach_destination(id, ti)
            && self.order_move(&approaches, x, y, false) > 0
        {
            ids.extend_from_slice(&approaches);
        }
        // An immediate boarding can remove an actor and shift roster slots.
        // Finish all other actions that still use the target index first.
        if !entrants.is_empty()
            && let Some(kind) = self.facility_kind(target)
            && let Some(batch) = self.facility_entrants(&entrants, target)
            && self.enter(&batch, target, kind)
        {
            ids.extend_from_slice(&batch);
        }
        ids
    }
}

#[cfg(test)]
mod tests;
