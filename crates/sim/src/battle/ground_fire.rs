//! Explicit fire at a fixed cell. A cell is never converted to an object ID:
//! fog, a departing victim and a later arrival cannot grant a tracking lock.
use super::{
    Battle, KIND_BASE, MOBILITY_FLY, Order, TARGETS_ALL, TARGETS_GROUND, WeaponRef, kind_stats,
    naval, select_slot,
};

/// These attackers cannot approach a target as part of a fire order.
/// A weaponless structure can still inspect a hostile object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixedFire {
    Emplacement,
    UnarmedBuilding,
    Braced,
}

impl Battle {
    pub fn fixed_fire(&self, id: u32) -> Option<FixedFire> {
        self.fixed_fire_at(self.index_of(id)?)
    }

    /// A deployed flying gun cannot lift off from an ordinary ground click.
    pub fn grounded_emplacement(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|ui| self.agents[ui].motion.jet != 0 && self.is_braced(ui))
    }

    /// A saturated controller still displays its firing radius. A reticle
    /// never authorizes a new link or releases an existing one.
    pub fn full_control_reticle(&self, id: u32, target: u32) -> bool {
        let (Some(ui), Some(ti)) = (self.index_of(id), self.index_of(target)) else {
            return false;
        };
        self.units[ui].kind == KIND_BASE
            && self.control_primary(&self.agents[ui])
            && !self.control_can_auto_acquire(ui)
            && self.contact_layer_allowed(ui, ti)
            && self.attack_in_reach(&[id], target)
    }

    fn fixed_fire_at(&self, ui: usize) -> Option<FixedFire> {
        if self.units[ui].kind == KIND_BASE {
            Some(if self.has_weapon(ui) {
                FixedFire::Emplacement
            } else {
                FixedFire::UnarmedBuilding
            })
        } else if self.bunker_vehicle_link(ui).is_some() {
            Some(FixedFire::Emplacement)
        } else {
            self.is_braced(ui).then_some(FixedFire::Braced)
        }
    }

    // The charge operates a span through its hut. Only this interaction
    // bypasses the hut's immunity to weapon damage.
    fn bridge_charge_allowed(&self, ui: usize, ti: usize) -> bool {
        let target = self.units[ti];
        self.is_bridge_hut(ti)
            && !self.is_controlled(self.units[ui].id)
            && (self.c4_target(ui, ti, true)
                || (self.can_plant_charge(self.units[ui].id, target.id)
                    && self.can_sabotage_span(target.x, target.y)))
    }

    /// A deployed gun or parked vehicle cannot close the distance after
    /// the click. Test its live weapon without requiring reload or facing.
    pub(super) fn attack_order_allowed(&self, ui: usize, ti: usize) -> bool {
        // C4 at a bridge hut acts on the span, even when the hut is immune.
        if self.damage_immune(ti) && !self.c4_pair(ui, ti) {
            return false;
        }
        if self.fixed_fire_at(ui).is_none() {
            // Self-targeted deployments have no direct-fire slot.
            return !self.infantry_holds_ground_at(ui);
        }
        let (u, t) = (self.units[ui], self.units[ti]);
        self.designated_weapon_reaches(ui, ti, super::chebyshev(u.x, u.y, t.x, t.y))
    }

    /// A building whose first weapon cannot hit the ground picks its targets
    /// alone. It takes no attack order, not even for an aircraft in range.
    fn takes_attack_orders(&self, ui: usize) -> bool {
        if self.units[ui].kind != KIND_BASE {
            return true;
        }
        self.agents[ui].spec.as_ref().is_none_or(|spec| {
            // The crew of an occupied house can leave the first slot empty.
            let first = match &spec.secondary {
                Some(second) if spec.targets == 0 => second.targets,
                _ => spec.targets,
            };
            first & TARGETS_GROUND != 0
        })
    }

    pub(super) fn object_order_allowed(&self, ui: usize, ti: usize, force: bool) -> bool {
        self.takes_attack_orders(ui)
            && self.contact_layer_allowed(ui, ti)
            && self.can_aim_during_erasure(ui, ti)
            && (self.attack_order_allowed(ui, ti) || (force && self.bridge_charge_allowed(ui, ti)))
    }

    pub(super) fn accepts_player_attack(&self, ui: usize, ti: usize) -> bool {
        !self.parachuting_at(ui)
            && self.takes_attack_orders(ui)
            && (self.can_engage_target(ui, ti) || self.c4_pair(ui, ti))
            && self.attack_order_allowed(ui, ti)
    }

    pub fn can_force_attack(&self, ids: &[u32], target: u32) -> bool {
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        self.winner.is_none()
            && self.units[ti].hp > 0
            && ids.iter().any(|&id| {
                id != target
                    && self.index_of(id).is_some_and(|ui| {
                        self.player_controls_at(ui)
                            && !self.is_berserk(id)
                            && self.takes_attack_orders(ui)
                            && self.tracked_target_visible(ui, ti)
                            && (self.bridge_charge_allowed(ui, ti)
                                || (self.can_designate_target(ui, ti, true)
                                    && self.attack_order_allowed(ui, ti)
                                    && self.force_payload_allowed(ui, ti)
                                    && !self.charge_weapon_vs(ui, ti)))
                    })
            })
    }

    // Control and aircraft launches consume a valid shot before direct damage
    // is applied. A marker can have positive Verses yet round to zero HP.
    fn force_payload_allowed(&self, ui: usize, ti: usize) -> bool {
        let agent = &self.agents[ui];
        if self.control_primary(agent) {
            return true;
        }
        let (slot, damage) = self.slot_damage(ui, ti);
        damage > 0 || agent.wing_slots & (1 << slot) != 0
    }

    pub(super) fn ground_weapon(&self, ui: usize, x: i32, y: i32) -> Option<(u8, WeaponRef<'_>)> {
        let a = &self.agents[ui];
        let u = self.units[ui];
        if u.hp <= 0
            || a.motion.bridge_fall != 0
            || a.motion.descent.is_some()
            || a.special.engineer
            || (self.control_primary(a) && self.is_controlled(u.id))
            || (a.mobility == MOBILITY_FLY
                && a.motion.jet == 0
                && !self.fixed_wing_takes_cells(u.id))
            || self.is_berserk(u.id)
            || self.factory_delivering(ui)
            || self.building_up(ui)
            || !self.weapon_powered(ui)
        {
            return None;
        }
        let (slot, mut weapon) = if let Some(spec) = &a.spec {
            let pref = if self.overpowered_secondary(ui, spec) {
                naval::WeaponSlotPref::Secondary
            } else if self.cell_is_water(x, y) {
                naval::sea_slot(&a.naval, &naval::NavalProfile::default(), false)
            } else {
                naval::land_slot(a.naval.land)
            };
            select_slot(spec, pref, a.naval.promoted, |w| {
                w.damage > 0 && w.range_256 > 0 && w.targets & TARGETS_GROUND != 0
            })?
        } else {
            let stats = kind_stats(u.kind);
            if stats.damage <= 0 || stats.range <= 0 {
                return None;
            }
            (
                0,
                WeaponRef {
                    damage: stats.damage,
                    range_256: stats.range * 256,
                    rof: stats.cooldown,
                    verses: &[1000; 11],
                    targets: TARGETS_ALL,
                },
            )
        };
        if !self.supports_payload(a, slot, &a.ballistics[usize::from(slot)])
            || self.is_drain_weapon(u.id, slot)
            || self.warhead_effects(u.id, slot).ivan_bomb
        {
            return None;
        }
        self.bunker_weapon(ui, &mut weapon)
            .then_some((slot, weapon))
    }

    /// None means the command cannot be issued. Some(false) means move
    /// into range before firing, retaining the cursor's fixed destination.
    pub fn ground_attack_reach(&self, ids: &[u32], x: i32, y: i32) -> Option<bool> {
        self.ground_reach(ids, x, y, false)
    }

    /// Unforced attacks on otherwise untargetable scenery require the
    /// terrain flag on the weapon selected for this particular cell.
    pub fn terrain_fire_reach(&self, ids: &[u32], x: i32, y: i32) -> Option<bool> {
        self.ground_reach(ids, x, y, true)
    }

    fn ground_reach(&self, ids: &[u32], x: i32, y: i32, terrain_only: bool) -> Option<bool> {
        if self.winner.is_some() || !self.in_bounds(x, y) || !self.player_dest_playable(x, y) {
            return None;
        }
        ids.iter().find_map(|&id| {
            let ui = self.index_of(id)?;
            if !self.player_controls_at(ui) {
                return None;
            }
            let (slot, weapon) = self.ground_weapon(ui, x, y)?;
            if terrain_only && !self.agents[ui].ballistics[usize::from(slot)].terrain_fire {
                return None;
            }
            let fixed = self.fixed_fire_at(ui).is_some();
            if ids.len() > 1 && !fixed {
                return Some(false);
            }
            let near = self.ground_weapon_reaches(ui, x, y, slot, weapon.range_256);
            (!fixed || near).then_some(ids.len() == 1 && near)
        })
    }

    /// A normal click may target only hostile segments that the selected
    /// ground weapon can damage. Forced cell fire remains unrestricted.
    pub fn wall_attack_reach(&self, ids: &[u32], x: i32, y: i32) -> Option<bool> {
        let wall = self.field_wall(x, y)?;
        let (side, house) = self.wall_house(x, y)?;
        let material = self.wall_type(wall.overlay_id)?;
        let actor = self.cell_pointer_member(ids, x, y)?;
        let ui = self.index_of(actor)?;
        if self.considers_friendly(self.units[ui].side, self.controlling_house(ui), side, house) {
            return None;
        }
        let (slot, _) = self.ground_weapon(ui, x, y)?;
        let gun = &self.agents[ui].ballistics[usize::from(slot)];
        let (wall, wood) = gun.launcher_wall.unwrap_or((gun.wall, gun.wood));
        if !(wall || (material.wood && wood)) {
            return None;
        }
        self.ground_attack_reach(&[actor], x, y)
            .map(|near| near && ids.len() == 1)
    }

    pub(super) fn in_ground_range(&self, ui: usize, x: i32, y: i32) -> bool {
        let Some((slot, w)) = self.ground_weapon(ui, x, y) else {
            return false;
        };
        self.ground_weapon_reaches(ui, x, y, slot, w.range_256)
    }

    fn ground_weapon_reaches(&self, ui: usize, x: i32, y: i32, slot: u8, reach: i32) -> bool {
        let a = &self.agents[ui];
        let gun = a.ballistics[usize::from(slot)];
        let origin = self.weapon_origin(ui, gun.cell_rangefinding);
        let dest = self.cell_aim_point(x, y);
        let range = a.target_range(reach, false);
        if !self
            .ground_weapon_reach_from(origin, dest, self.air_target(ui))
            .allows_gun(range, &gun, &self.elevation)
        {
            return false;
        }
        if !gun.subject_to_cliffs && !gun.subject_to_walls {
            return true;
        }
        let m = &a.motion;
        let (from, deck) = if a.move_cooldown != 0 && self.is_ground_drive(ui) {
            let cell = [m.from_x, m.from_y].map(|n| i32::from(n) * 256);
            ([cell[0], cell[1], 0], m.from_bridge)
        } else {
            (origin, self.unit_on_bridge(self.units[ui].id))
        };
        self.clear_to_cell(from, deck, (x, y), gun)
    }

    pub(super) fn has_scenery(&self, x: i32, y: i32) -> bool {
        self.terrain_grid()
            .and_then(|g| g.get(x, y))
            .is_some_and(|c| c.terrain_object || (c.wall && c.wall_hp > 0))
    }

    pub(super) fn order_ground_one(&mut self, id: u32, x: i32, y: i32) -> bool {
        if self.ground_attack_reach(&[id], x, y).is_none() {
            return false;
        }
        let Some(ui) = self.commit_ground_order(id, x, y) else {
            return false;
        };
        self.agents[ui].explicit_fire = Some(super::ExplicitFire::Player);
        self.mark_way(ui, (x, y));
        true
    }

    /// A scripted bombardment has a house and a cell, but no player selection
    /// or object to track. Both command sources share firing and movement.
    pub fn script_attack_ground(&mut self, side: u8, ids: &[u32], x: i32, y: i32) -> bool {
        if !self.campaign || self.winner.is_some() || !self.in_bounds(x, y) {
            return false;
        }
        let mut assigned = false;
        for &id in ids {
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            let u = self.units[ui];
            if u.side != side
                || !u.has_combat_position()
                || self.is_carried(id)
                || self.entering_structure(ui)
                || self.ground_weapon(ui, x, y).is_none()
                || (self.bunker_vehicle_link(ui).is_some() && !self.in_ground_range(ui, x, y))
            {
                continue;
            }
            assigned |= self.commit_ground_order(id, x, y).is_some();
        }
        assigned
    }

    fn commit_ground_order(&mut self, id: u32, x: i32, y: i32) -> Option<usize> {
        self.cancel_boarding(&[id]);
        self.cancel_capture(&[id]);
        let ui = self.index_of(id)?;
        let scenery = self.has_scenery(x, y);
        self.assign_attack_order(ui, Order::AttackGround { x, y, scenery });
        let a = &mut self.agents[ui];
        a.garrison_target = None;
        a.sleeping = false;
        a.hunting = false;
        Some(ui)
    }

    fn cell_lacks_host(&self, ui: usize, slot: u8) -> bool {
        self.agents[ui].ballistics[usize::from(slot)].limbo_launch
            && self
                .warhead_effects(self.units[ui].id, self.stance_weapon_source(ui, slot))
                .parasite
    }

    /// The Attack mission checks its target again on its next visit.
    /// Losing a cell contact leaves a previously issued approach intact.
    pub(super) fn finish_boarding_cell_attack(&mut self, ui: usize, x: i32, y: i32) -> bool {
        if !self.agents[ui]
            .ballistics
            .iter()
            .any(|gun| gun.limbo_launch)
            || self
                .ground_weapon(ui, x, y)
                .is_none_or(|(slot, _)| !self.cell_lacks_host(ui, slot))
        {
            return false;
        }
        self.resume_firing_approach(ui);
        true
    }

    pub(super) fn resume_firing_approach(&mut self, ui: usize) {
        self.agents[ui].order = self.agents[ui]
            .firing_goal
            .take()
            .map_or(Order::Idle, |(x, y)| Order::Move {
                x: i32::from(x),
                y: i32::from(y),
            });
    }

    pub(super) fn ground_firing_destination(
        &mut self,
        ui: usize,
        x: i32,
        y: i32,
    ) -> Option<(i32, i32)> {
        let Some((slot, weapon)) = self.ground_weapon(ui, x, y) else {
            self.agents[ui].order = Order::Idle;
            return None;
        };
        let at_range = self.ground_weapon_reaches(ui, x, y, slot, weapon.range_256);
        let boarding = self.cell_lacks_host(ui, slot);
        // Losing a host does not redirect the approach to the clicked
        // cell. The drive keeps the firing position it already chose.
        let goal = if boarding && let Some((gx, gy)) = self.agents[ui].firing_goal {
            Some((i32::from(gx), i32::from(gy)))
        } else if at_range || self.is_braced(ui) || self.units[ui].kind == KIND_BASE {
            self.agents[ui].firing_goal = None;
            None
        } else {
            let range = self.agents[ui].target_range(weapon.range_256, false);
            let gun = self.agents[ui].ballistics[usize::from(slot)];
            self.seek_ground_firing_cell(ui, self.cell_aim_point(x, y), range, gun)
        };
        if boarding
            && !(self.is_ground_drive(ui)
                && self.ground_move_ticks.is_some()
                && self.infantry_attack_ticks.is_some()
                && self.agents[ui].ground_guard.is_some())
        {
            self.resume_firing_approach(ui);
        }
        goal
    }

    pub(super) fn collect_ground_shot(
        &mut self,
        ui: usize,
        x: i32,
        y: i32,
        previous_action: (u32, u32),
        previous_slot: Option<u8>,
    ) {
        if self.agents[ui].cooldown != 0
            || (self.agents[ui].mobility == MOBILITY_FLY && !self.fixed_wing_can_fire(ui))
        {
            return;
        }
        if let Some((slot, weapon)) = self.ground_weapon(ui, x, y)
            && !self.cell_lacks_host(ui, slot)
            && self.ground_weapon_reaches(ui, x, y, slot, weapon.range_256)
            && self.turret_slot_ready(ui, slot)
            && self.body_facing_cell(ui, slot, x, y)
        {
            let rof = weapon.rof;
            if self.stream_blocks_weapon(ui, slot) {
                return;
            }
            if self.agents[ui].wing_slots != 0 && self.dispatch_air_launch(ui, None, slot, rof) {
                return;
            }
            if self.agents[ui].naval.dive_enabled()
                && !self.agents[ui].ballistics[usize::from(slot)].silent_fire
                && self.prepare_dive_fire(self.units[ui].id)
            {
                return;
            }
            if self.units[ui].kind == KIND_BASE
                && !self.prepare_building_fire(ui, super::abilities::FireTarget::Ground(x, y), slot)
            {
                return;
            }
            // A fixed cell uses the same discharge stage as an object.
            if self.units[ui].kind == super::KIND_INFANTRY
                && self.agents[ui].mobility != MOBILITY_FLY
                && !self.ground_infantry_ready(ui, 0, slot, previous_action, previous_slot)
            {
                return;
            }
            self.collect_weapon_shot(ui, slot, 0, x, y);
        }
    }
}

#[cfg(test)]
mod tests;
