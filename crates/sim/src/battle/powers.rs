//! Superweapon settlement kernel: cell damage, crush/destroy, permanent capture,
//! exact-cell relocate, and ground occupancy queries.
//!
//! Registration (integrator): add `mod powers;` under `battle.rs`.
//!
//! Iron Curtain / Force Shield arm [`Battle::status_set_invulnerable`] so ordinary
//! `detonate_flight` and [`Battle::power_damage`] both skip shielded units.
//! Chrono warp-out should also arm that clock for the hold duration.

use alloc::vec::Vec;

use super::{
    Battle, CampaignEvent, KIND_BASE, KIND_INFANTRY, MOBILITY_FLY, MOBILITY_LAND, Order, SIDE_ALLY,
    SIDE_ENEMY, SIDE_PLAYER,
};

enum DirectHit {
    Power {
        firer_id: u32,
        firer_side: u8,
        ignore_defenses: bool,
    },
    Overload,
}

impl Battle {
    pub fn support_location(&self, ui: usize) -> Option<(i32, i32)> {
        let u = self.units.get(ui)?;
        if u.hp <= 0 || u.in_parasite_limbo() || self.air_target(ui) {
            return None;
        }
        let cell = if u.kind == super::KIND_BASE
            && let Some(rect) = self.footprint(u.id)
        {
            (u.x + rect.w / 2, u.y + rect.h / 2)
        } else {
            (u.x, u.y)
        };
        Some(cell)
    }

    pub fn support_ground_distance_sq(&self, a: (i32, i32), b: (i32, i32)) -> i64 {
        let level = |(x, y)| {
            self.cell_index(x, y)
                .and_then(|cell| self.ground_levels.get(cell))
                .copied()
                .unwrap_or_default()
        };
        let dx = i64::from(a.0 - b.0) * 256;
        let dy = i64::from(a.1 - b.1) * 256;
        let dz = i64::from(level(a).abs_diff(level(b))) * i64::from(super::LEVEL_HEIGHT);
        dx * dx + dy * dy + dz * dz
    }

    pub fn support_quarry(&self, side: u8, origin: (i32, i32)) -> Option<(i32, i32)> {
        let id = self.nearest_hostile_living(side, origin.0, origin.1, None)?;
        let u = &self.units[self.index_of(id)?];
        Some((u.x, u.y))
    }

    pub(super) fn can_mutate_infantry(&self, ui: usize) -> bool {
        let u = self.units[ui];
        if self.abilities.rows.get(ui).is_some_and(|row| row.not_human)
            || self.agents[ui].mobility == MOBILITY_FLY
        {
            return false;
        }
        let Some(cell) = self.cell_index(u.x, u.y) else {
            return false;
        };
        if !self.unit_on_bridge(u.id) && !self.terrain_passable_at(cell, MOBILITY_LAND) {
            return false;
        }
        let building = |mark: u32| {
            mark != 0
                && self
                    .units
                    .get((mark - 1) as usize)
                    .is_some_and(|occupant| occupant.kind == KIND_BASE && occupant.hp > 0)
        };
        !building(self.layer_mark(cell, MOBILITY_LAND))
            && !self
                .occ_covered
                .get(&cell)
                .is_some_and(|&mark| building(mark))
    }

    /// The non-explosive converter walks the deck (or the ground when
    /// there is no deck). Snapshot its infantry slots before lethal hits.
    pub fn mutate_infantry_cell(&mut self, side: u8, x: i32, y: i32, death: u8) {
        let Some(cell) = self.cell_index(x, y) else {
            return;
        };
        self.ensure_occupancy();
        let mut ids = core::mem::take(&mut self.field.cell_scratch);
        if self.high_deck_at(cell) {
            ids.clear();
            if let Some(deck) = self.deck_traffic.get(&cell) {
                ids.extend(deck.slots.slots().iter().copied().filter(|&id| id != 0));
                ids.sort_unstable();
            }
        } else {
            self.collect_ground_at_cell(x, y, &mut ids);
        }
        for &id in &ids {
            let Some(i) = self.index_of(id) else { continue };
            let u = self.units[i];
            if u.hp > 0
                && u.kind == KIND_INFANTRY
                && u.x == x
                && u.y == y
                && self.power_damage(id, self.unit_max_hp(i), 0, side, true) > 0
                && self.units[i].hp <= 0
            {
                self.combat_fell_by(i, death, side);
            }
        }
        self.field.cell_scratch = ids;
    }

    /// Map bounds probe for support / superweapon targeting.
    pub fn power_in_bounds(&self, x: i32, y: i32) -> bool {
        self.in_bounds(x, y)
    }

    /// Living ground-layer occupant id at `(x, y)`, else air if ground empty.
    pub fn power_occupant(&self, x: i32, y: i32) -> Option<u32> {
        let ci = self.cell_index(x, y)?;
        let ground = self.layer_mark(ci, MOBILITY_LAND);
        if ground != 0 {
            let ui = ground.saturating_sub(1) as usize;
            if ui < self.units.len() && self.units[ui].hp > 0 {
                return Some(self.units[ui].id);
            }
        }
        let air = self.layer_mark(ci, MOBILITY_FLY);
        if air != 0 {
            let ui = air.saturating_sub(1) as usize;
            if ui < self.units.len() && self.units[ui].hp > 0 {
                return Some(self.units[ui].id);
            }
        }
        None
    }

    /// Append living unit ids whose origin cell is `(x, y)` (stable id order).
    /// Buildings occupying the cell via footprint also qualify when the origin matches
    /// or the footprint covers the cell.
    pub fn power_units_at(&self, x: i32, y: i32, out: &mut Vec<u32>) {
        out.clear();
        if !self.in_bounds(x, y) {
            return;
        }
        for u in &self.units {
            if u.hp <= 0 {
                continue;
            }
            if u.x == x && u.y == y {
                out.push(u.id);
                continue;
            }
            if u.kind != KIND_BASE {
                continue;
            }
            if let Some((w, h)) = self.structure_size(u.id)
                && x >= u.x
                && y >= u.y
                && x < u.x.saturating_add(w)
                && y < u.y.saturating_add(h)
            {
                out.push(u.id);
            }
        }
        out.sort_unstable();
        out.dedup();
    }

    /// Infantry and explicitly organic vehicles are killed by the curtain.
    pub fn power_organic(&self, id: u32) -> bool {
        match self.index_of(id) {
            Some(i) if self.units[i].hp > 0 => {
                self.units[i].kind == KIND_INFANTRY || self.agents[i].naval.organic
            }
            _ => false,
        }
    }

    /// Whether the living unit is currently mind-controlled.
    pub fn power_controlled(&self, id: u32) -> bool {
        self.is_controlled(id)
    }

    /// Apply positive HP damage to living `id`. Returns applied amount.
    /// `ignore_defenses` deals raw damage even to an immune type.
    /// `firer_id == 0` is source-free (seat from `firer_side` only — often 0);
    /// a living player-0 unit uses `firer_id != 0` with `firer_side == 0`.
    /// Iron Curtain / Force Shield / chrono warp (`status_invulnerable`) block all hits.
    /// Settles wound + reveal + campaign health once per real HP drop.
    pub fn power_damage(
        &mut self,
        id: u32,
        amount: i32,
        firer_id: u32,
        firer_side: u8,
        ignore_defenses: bool,
    ) -> i32 {
        if self.winner.is_some() || amount <= 0 {
            return 0;
        }
        let Some(ui) = self.index_of(id) else {
            return 0;
        };
        self.receive_direct_damage(
            ui,
            amount,
            DirectHit::Power {
                firer_id,
                firer_side,
                ignore_defenses,
            },
        )
    }

    /// The capture manager acts before projectile settlement, with no shooter.
    pub(super) fn overload_damage(&mut self, ui: usize, raw: i32) {
        let scaled = self.warhead_scale_damage(ui, raw);
        let amount = self.veteran_armor_at(ui).absorb(scaled);
        self.receive_direct_damage(ui, amount, DirectHit::Overload);
    }

    fn receive_direct_damage(&mut self, ui: usize, amount: i32, hit: DirectHit) -> i32 {
        let (firer_id, firer_side, ignore_defenses) = match hit {
            DirectHit::Power {
                firer_id,
                firer_side,
                ignore_defenses,
            } => (firer_id, firer_side, ignore_defenses),
            DirectHit::Overload => (0, 0, false),
        };
        let id = self.units[ui].id;
        if amount <= 0
            || self.units[ui].hp <= 0
            || self.status_invulnerable(id)
            || (!ignore_defenses && self.damage_immune(ui))
        {
            return 0;
        }
        let before = self.units[ui].hp;
        let after = before.saturating_sub(amount).max(0);
        let dealt = before.saturating_sub(after);
        if dealt == 0 {
            return 0;
        }
        self.parasite_host_damage(id, firer_id, amount);
        self.units[ui].hp = after;
        // Sourced wound once per real HP drop.
        // firer_id 0 = source-free (seat from caller, often 0); living player-0 keeps id≠0.
        let seat = if firer_id == 0 {
            firer_side
        } else if self
            .index_of(firer_id)
            .is_some_and(|i| self.units[i].hp > 0)
        {
            self.wound_firer_side(firer_id)
        } else {
            // Dead / missing firer: keep caller snapshot seat (DoT / SW attribution).
            firer_side
        };
        self.push_combat_wound(id, firer_id, seat, dealt);
        // Immediate cloak / disguise reveal (SW may fire outside projectile drain).
        self.abilities_on_wound(ui, dealt);
        match hit {
            DirectHit::Power { .. } => self.observe_hit(ui, before, after, firer_id),
            DirectHit::Overload => {
                self.push_campaign_health_change_pre_clear(id, ui, before, after, true);
            }
        }
        if before > 0 && after <= 0 {
            // Living→dead once; missing firer keeps attacker id 0 (source-free).
            self.record_combat_loss(id, firer_id, (firer_id != 0).then_some(seat));
            let _ = self.abilities_note_kill(firer_id, id, false);
        }
        dealt
    }

    /// Arm iron-curtain / force-shield invulnerability until absolute tick `until`
    /// (exclusive). Ordinary projectiles and [`Self::power_damage`] both respect it.
    pub fn power_arm_invulnerable(&mut self, id: u32, until: u32) -> bool {
        self.status_set_invulnerable(id, until)
    }

    /// Clear invulnerability for `id` (chrono settle / shield expiry hand-off).
    pub fn power_clear_invulnerable(&mut self, id: u32) -> bool {
        if self.index_of(id).is_none() {
            return false;
        }
        // Expire immediately by setting until = current tick.
        self.status_set_invulnerable(id, self.tick)
    }

    /// Apply positive damage to the living unit covering `(x, y)` (ground then air).
    pub fn power_damage_cell(
        &mut self,
        x: i32,
        y: i32,
        amount: i32,
        firer_id: u32,
        firer_side: u8,
        ignore_defenses: bool,
    ) -> i32 {
        let Some(id) = self.power_occupant(x, y) else {
            return 0;
        };
        self.power_damage(id, amount, firer_id, firer_side, ignore_defenses)
    }

    /// Force-kill a living unit (organic under Iron Curtain, chrono crush, etc.).
    /// `firer_id == 0` records source-free Destroyed in campaign (seat 0).
    /// Non-zero firer keeps its living seat (player-0 stays `firer_id != 0`).
    pub fn power_destroy(&mut self, id: u32, firer_id: u32) -> bool {
        if self.winner.is_some() {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 {
            return false;
        }
        let before = self.units[ui].hp;
        self.units[ui].hp = 0;
        let seat = self.wound_firer_side(firer_id);
        self.push_combat_wound(id, firer_id, seat, before);
        self.abilities_on_damage_id(id);
        self.observe_hit(ui, before, 0, firer_id);
        self.combat_fell(ui, 1);
        self.record_combat_loss(id, firer_id, (firer_id != 0).then_some(seat));
        let _ = self.abilities_note_kill(firer_id, id, false);
        true
    }

    /// Permanent house transfer (Psychic Dominator). Clears temporary MC links first.
    /// Rejects neutral / invalid sides. Returns whether the living unit flipped or
    /// was already on `side`.
    pub fn power_capture(&mut self, id: u32, side: u8) -> bool {
        let owner_valid = if self.skirmish_configured() {
            self.is_combatant(side)
        } else {
            matches!(side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY)
        };
        if self.winner.is_some() || !owner_valid {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 || self.units[ui].kind == KIND_BASE {
            return false;
        }
        if self.agents[ui].motion.air_height > 0
            || self.unit_on_bridge(id)
            || self.status_invulnerable(id)
            || self.agents[ui].special.immune
            || self.status_immune_psionics(id)
            || self.is_carried(id)
            || self.units[ui].in_parasite_limbo()
            || self.is_warped(id)
        {
            return false;
        }
        self.release_controlled_target(id);
        let changed = self.units[ui].side != side;
        self.switch_control(ui, side, self.agents[ui].house);
        self.control.permanent.insert(id, self.tick);
        if changed {
            self.record_campaign_event(CampaignEvent::OwnerChanged { id });
        }
        true
    }

    /// Draw one variant in scenario order, including single-entry lists.
    pub fn power_variant(&mut self, count: usize) -> usize {
        debug_assert!(count > 0);
        self.scenario_rng.next_u32() as usize % count
    }

    pub fn power_scatter(&mut self, spread: u32) -> i32 {
        self.scenario_rng.range(0..=spread * 2) as i32 - spread as i32
    }

    pub fn flash_age(&self) -> Option<u32> {
        self.tick
            .checked_sub(self.flash_start?)
            .filter(|age| *age < 45)
    }

    pub fn set_ion_ticks(&mut self, ticks: u32) {
        self.abilities.mutation.ion_ticks = ticks;
    }

    /// The simulation and the renderer read the same object visit count.
    pub fn admit_power_animation(&mut self, duration: u32) -> u64 {
        self.admit_animation(duration)
    }

    pub fn power_visual(&mut self, side: u8, x: i32, y: i32, phase: super::PowerPhase) {
        if phase == super::PowerPhase::WarheadIntro {
            self.flash_start = Some(self.tick);
        }
        if !self.in_bounds(x, y) {
            return;
        }
        let deck = self
            .terrain_grid()
            .and_then(|g| g.get(x, y))
            .is_some_and(|c| c.has_bridge());
        let event = super::CombatVisual {
            tick: self.tick,
            target: 0,
            x,
            y,
            side,
            deck: u8::from(deck) * 4,
            footprint: (1, 1),
            kind: super::CombatVisualKind::Power(phase),
        };
        self.combat_visuals.push(event);
        if matches!(
            phase,
            super::PowerPhase::Mutate | super::PowerPhase::DominatorStrike
        ) {
            let id = self.admit_animation(self.abilities.mutation.ion_ticks.saturating_sub(1));
            if id != 0 {
                self.combat_visuals.push(super::CombatVisual {
                    kind: super::CombatVisualKind::Power(super::PowerPhase::IonBlast(id)),
                    ..event
                });
            }
        }
    }

    /// All positions use cell centres as their zero offset. A shield targets
    /// the upper surface, even when no object stands at the aim point.
    pub fn force_shield(&mut self, side: u8, x: i32, y: i32, radius: i32, duration: u32) {
        if !self.in_bounds(x, y) || radius <= 0 {
            return;
        }
        let z = self
            .terrain_grid()
            .and_then(|g| g.get(x, y))
            .map_or(0, |cell| cell.surface_z(cell.has_bridge(), 0, 0));
        let limit = (i64::from(radius) * 256).saturating_pow(2);
        for i in (0..self.units.len()).rev() {
            let u = self.units[i];
            if u.kind != KIND_BASE || u.hp <= 0 || !(u.side == side || self.allied(u.side, side)) {
                continue;
            }
            let [cx, cy, cz] = self.object_center_256(i);
            let distance = i64::from(cx - x * 256).pow(2)
                + i64::from(cy - y * 256).pow(2)
                + i64::from(cz - z).pow(2);
            if distance < limit {
                self.apply_curtain(u.id, duration, true);
            }
        }
    }

    /// Visit each live foundation once even when several cells touch the square.
    pub fn curtain_targets(&self, x: i32, y: i32, ids: &mut Vec<u32>) {
        ids.clear();
        for (i, u) in self.units.iter().enumerate() {
            if u.hp <= 0 || u.x > x + 1 || u.y > y + 1 || self.is_warped(u.id) {
                continue;
            }
            if u.kind == KIND_BASE {
                let (w, h) = self.structure_size(u.id).unwrap_or((1, 1));
                if u.x + w < x || u.y + h < y {
                    continue;
                }
            } else if u.x < x - 1
                || u.y < y - 1
                || self.agents[i].motion.air_height > 0
                || self.is_carried(u.id)
                || u.in_parasite_limbo()
            {
                continue;
            }
            ids.push(u.id);
        }
        ids.sort_unstable();
    }

    pub fn chrono_blast(&mut self, side: u8, x: i32, y: i32, destination: bool) {
        if self.in_bounds(x, y) {
            self.combat_visuals.push(super::CombatVisual {
                tick: self.tick,
                target: 0,
                x,
                y,
                deck: 0,
                side,
                footprint: (1, 1),
                kind: super::CombatVisualKind::ChronoBlast { destination },
            });
        }
    }

    pub fn chrono_eligible(&self, id: u32) -> bool {
        self.index_of(id).is_some_and(|i| {
            self.units[i].hp > 0
                && self.units[i].kind != KIND_BASE
                && self.agents[i].mobility != MOBILITY_FLY
                && !self.is_carried(id)
                && self.agents[i].motion.bridge_fall == 0
                && !self.factory_delivering(i)
                && !self.chrono_frozen(i)
                && !self.status_invulnerable(id)
        })
    }

    /// A war factory ramp is traversable, but it is still part of the
    /// foundation. Landing is a placement, not a step along that ramp.
    pub(super) fn warp_site(&self, ui: usize, x: i32, y: i32) -> Option<(usize, bool)> {
        let id = self.units[ui].id;
        let (ci, deck) = self.move_surface(x, y, self.agents[ui].mobility, Some(id))?;
        let upper = deck && self.high_deck_at(ci);
        let mark = self.deck_mark(ci, upper);
        if mark != 0 && mark != ui as u32 + 1 || !upper && self.apron_east_held(x, y, None) {
            return None;
        }
        Some((ci, deck))
    }

    /// Exact-cell relocation, including sub-cell and bridge occupancy.
    pub fn power_relocate(&mut self, id: u32, x: i32, y: i32) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if !self.can_relocate(ui) {
            return false;
        }
        self.ensure_occupancy();
        let Some((ci, deck)) = self.warp_site(ui, x, y) else {
            return false;
        };
        self.commit_warp(ui, (x, y), ci, deck, false, None);
        true
    }

    fn can_relocate(&self, ui: usize) -> bool {
        let u = self.units[ui];
        self.winner.is_none()
            && u.hp > 0
            && u.kind != KIND_BASE
            && self.unit_mobile(ui)
            && !self.is_carried(u.id)
            && self.agents[ui].mobility != MOBILITY_FLY
    }

    /// Return a new destination for the next visit only when placement
    /// failed. Choose it during this visit, before the frame advances.
    pub fn settle_chrono(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        retry_delay: Option<u32>,
    ) -> Option<(i32, i32)> {
        let ui = self.index_of(id)?;
        if !self.can_relocate(ui) {
            return None;
        }
        self.ensure_occupancy();
        if retry_delay.is_none() {
            self.begin_warp(ui);
        }
        // A redirect only suppresses the departure effect. A vehicle could
        // enter the new cell before this visit, including a protected one.
        let mode = self.agents[ui].mobility;
        let on_bridge = self
            .terrain_grid()
            .and_then(|g| g.get(x, y))
            .is_some_and(|c| c.has_bridge());
        let incompatible = !on_bridge
            && (self.cell_is_water(x, y) && mode == MOBILITY_LAND
                || !self.cell_is_water(x, y) && mode == super::MOBILITY_WATER && self.surfaces);
        if !self.in_bounds(x, y) || incompatible {
            self.power_destroy(id, 0);
            return None;
        }
        self.power_crush_at(x, y, id, 0);
        if self.units[ui].hp <= 0 {
            return None;
        }
        let Some((ci, deck)) = self.warp_site(ui, x, y) else {
            let next = self.redirected_landing(ui, (x, y));
            if next.is_none() {
                self.power_destroy(id, 0);
            }
            return next;
        };
        if let Some(delay) = retry_delay {
            self.agents[ui].sphere_recovery = delay;
        }
        let position = self.finish_warp(ui, (x, y), ci, deck, false);
        // Both paths release the ring one tick after departure. A blocked
        // placement already used that tick to retry, so it plays immediately.
        self.emit_visual(
            ui,
            super::CombatVisualKind::WarpArrival {
                position,
                defer_ring: retry_delay.is_none(),
            },
        );
        self.agents[ui].warp_until = self
            .tick
            .saturating_add(self.agents[ui].sphere_recovery.max(1));
        None
    }

    /// Resolve the destination layer only. Its solid mark, a covered
    /// occupant and the five infantry slots can refer to the same unit.
    pub fn power_crush_at(&mut self, x: i32, y: i32, except: u32, firer_id: u32) {
        if self.winner.is_some() {
            return;
        }
        let Some(cell) = self.cell_index(x, y) else {
            return;
        };
        self.ensure_occupancy();
        let upper = self.high_deck_at(cell)
            && self
                .move_surface(x, y, self.mobility_of(except), Some(except))
                .is_some_and(|(_, deck)| deck);
        let mark = self
            .deck_mark(cell, upper)
            .checked_sub(1)
            .map(|i| i as usize);
        let covered = self.covered_crush_target(cell, upper);
        let slots = if upper {
            self.deck_traffic.get(&cell).map(|d| &d.slots)
        } else {
            self.occ_subs.sub_slots(x, y)
        };
        let infantry = (0..5).map(|slot| slots?.get(slot).and_then(|id| self.index_of(id)));
        let mut targets = [0; 7];
        let mut count = 0;
        for index in [mark, covered].into_iter().chain(infantry).flatten() {
            let Some(u) = self.units.get(index) else {
                continue;
            };
            if u.hp <= 0
                || u.id == except
                || self.agents[index].mobility == MOBILITY_FLY
                || (u.kind != KIND_BASE && (u.x, u.y) != (x, y))
                || targets[..count].contains(&index)
            {
                continue;
            }
            targets[count] = index;
            count += 1;
        }
        // Death effects can change occupancy. Resolve a stable roster order.
        targets[..count].sort_unstable();
        for &index in &targets[..count] {
            let u = self.units[index];
            if self.status_invulnerable(u.id) {
                self.power_destroy(except, firer_id);
                break;
            }
            if u.kind != KIND_BASE && self.power_destroy(u.id, firer_id) {
                self.occ_clear_unit_cells(index);
            }
        }
    }

    /// Clear orders on a living unit (chrono warp-out hold).
    pub fn power_clear_orders(&mut self, id: u32) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 {
            return false;
        }
        self.clear_scenario_orders(ui);
        self.agents[ui].order = Order::Idle;
        true
    }

    /// Campaign hunt flag for Psychic Dominator captures (`queueAiHunt` stand-in).
    pub fn power_set_hunt(&mut self, id: u32, hunt: bool) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 {
            return false;
        }
        self.agents[ui].hunting = hunt;
        if hunt {
            self.agents[ui].sleeping = false;
        }
        true
    }

    /// Damage with optional warhead verses (millipercent, armor index 0..=10).
    /// Empty `verses` → raw `amount`. Armor from bound [`UnitSpec`], else 0.
    pub fn power_damage_versed(
        &mut self,
        id: u32,
        amount: i32,
        firer_id: u32,
        firer_side: u8,
        verses: &[i32],
    ) -> i32 {
        if amount <= 0 {
            return 0;
        }
        let scaled = if verses.is_empty() {
            amount
        } else {
            let Some(ui) = self.index_of(id) else {
                return 0;
            };
            let armor = self.agents[ui]
                .spec
                .map(|s| usize::from(s.armor.min(10)))
                .unwrap_or(0);
            let verse = verses.get(armor).copied().unwrap_or(1000).max(0);
            // millipercent: 1000 = 100%.
            (i64::from(amount) * i64::from(verse) / 1000).min(i64::from(i32::MAX)) as i32
        };
        self.power_damage(id, scaled, firer_id, firer_side, true)
    }
}

#[cfg(test)]
mod tests;
