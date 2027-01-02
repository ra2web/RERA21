//! Attack-move, hold-ground guard, player scatter, and campaign script scatter.
//! Parent `Battle` owns `Agent::maneuver`, tick wiring, and clear sites.

use alloc::vec::Vec;

use super::jumpjet::FlightContact;
use super::{Battle, KIND_BASE, MOBILITY_FLY, Order, SIDE_PLAYER, chebyshev, turret};

/// The navigation order is independent of the active mission. A command
/// interrupt drops both the navigation and its pending transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum C4Leg {
    /// Still sabotaging, with guard queued. The destination is now a cell.
    Sabotage,
    /// A directed scatter away from an already armed building.
    Resume,
    /// Ordinary scatter movement. Its arrival must not plant again.
    Move,
}

/// Keep the intended victim separate from a temporary obstacle. A forced
/// designation belongs to that victim and must not transfer to the obstacle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BreachResume {
    Move {
        advance: bool,
    },
    Attack {
        objective: u32,
        designation: super::ExplicitFire,
    },
    Ground {
        x: i32,
        y: i32,
        scenery: bool,
    },
}

/// Persistent route / stance layered on top of [`Order`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Maneuver {
    None,
    /// Ordinary walking Move keeps navigation through the final stride.
    WalkMove,
    /// Navigation normally resumes at the end of this stride. An aggressive
    /// patrol can keep answering a live threat within weapon range.
    WaypointReply {
        x: i32,
        y: i32,
        engage: bool,
    },
    /// Attack-move destination (formation cell). Resume after temporary Guard.
    Advance {
        x: i32,
        y: i32,
    },
    /// Manual hold-ground: keep auto-acquiring in-range enemies without chase.
    Hold,
    /// Temporary repositioning under Guard. No player line or change of mission.
    GuardMove,
    /// Destroying a structure blocking a move or an approach to firing range.
    Breach {
        target: u32,
        x: i32,
        y: i32,
        resume: BreachResume,
    },
    /// Contact weapon walking to a building. A fresh attack may fire from
    /// rest without first receiving a destination.
    ChargeApproach {
        target: u32,
    },
    /// Stay on the chosen firing ring while the current attack is held.
    ChargeStation {
        target: u32,
        cell: (i32, i32),
    },
    /// Charge armed, awaiting the next sabotage mission visit.
    C4Planted,
    /// A temporary scatter move. A suspended mission can resume after landing.
    C4Retreat {
        target: u32,
        origin: (i32, i32),
        leg: C4Leg,
    },
}

impl Battle {
    /// The planner and order dispatcher use the same eligibility check. In
    /// particular, a unit waiting to resume an advance can briefly be Idle.
    #[must_use]
    pub fn can_ai_attack_move(&self, side: u8, id: u32) -> bool {
        self.idle_assault_member(side, id)
            .is_some_and(|i| !self.agents[i].no_passive)
    }

    fn idle_assault_member(&self, side: u8, id: u32) -> Option<usize> {
        if self.campaign || self.winner.is_some() || side == SIDE_PLAYER || !self.is_combatant(side)
        {
            return None;
        }
        let i = self.index_of(id)?;
        let u = self.units[i];
        let agent = &self.agents[i];
        (u.side == side
            && u.hp > 0
            && u.kind != KIND_BASE
            && !agent.worker
            && !agent.sleeping
            && !agent.hunting
            && agent.garrison_target.is_none()
            && agent.engineer_target.is_none()
            && ((agent.order == Order::Idle && agent.maneuver == Maneuver::None)
                || self.walking_to_post(i))
            && !self.in_factory_exit(i)
            && self.unit_mobile(i)
            && self.has_weapon(i)
            && (!self.control_primary(agent) || self.control_can_auto_acquire(i))
            && (!self.is_deployed(id) || self.can_pack_for_mission(i)))
        .then_some(i)
    }

    /// An area guard on its way to its post follows no order of its own.
    pub(super) fn walking_to_post(&self, i: usize) -> bool {
        let agent = &self.agents[i];
        matches!(agent.order, Order::Move { .. })
            && agent.maneuver == Maneuver::GuardMove
            && self.is_area_watch(i)
    }

    /// A recruited weapon without passive acquisition needs a specific order.
    /// The team can name a base objective, but only pursue local mobile contacts.
    pub fn direct_assault_member(
        &mut self,
        side: u8,
        id: u32,
        sight: u16,
        targets: impl Iterator<Item = u32>,
    ) -> bool {
        let Some(i) = self.idle_assault_member(side, id) else {
            return false;
        };
        if !self.agents[i].no_passive || !self.ai_team_active(side) {
            return false;
        }
        let source = self.units[i];
        let sight = i32::from(self.effective_sight_cells(id, sight));
        for target in targets {
            let Some(t) = self.index_of(target) else {
                continue;
            };
            let u = self.units[t];
            if (u.kind != KIND_BASE && chebyshev(source.x, source.y, u.x, u.y) > sight)
                || !self.acquisition_candidate(i, t)
                || !self.worth_firing_at(i, t)
                || !self.auto_target_visible(i, t)
            {
                continue;
            }
            if self.ai_team_attack(side, &[id], target) != 0 {
                return true;
            }
        }
        false
    }

    /// Commit idle combatants to an assault. The return value counts distinct
    /// units given a new formation destination, not units already at their slot.
    /// Ordinary AI travel, including harvesting, remains a separate command.
    pub fn ai_attack_move_for(&mut self, side: u8, ids: &[u32], x: i32, y: i32) -> usize {
        if !self.in_bounds(x, y) || !self.player_dest_playable(x, y) {
            return 0;
        }
        self.order_ids.clear();
        for &id in ids {
            if self.can_ai_attack_move(side, id) {
                self.order_ids.push(id);
            }
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        if self.order_ids.is_empty() {
            return 0;
        }
        self.with_path_playable_gate(true, |b| b.assign_move_destinations(x, y));
        // Compact the two scratch lists together before cancelling pending
        // reservations. No-op destinations must not take ownership of a unit.
        let mut count = 0;
        for n in 0..self.order_ids.len() {
            let id = self.order_ids[n];
            let Some(i) = self.index_of(id) else { continue };
            let dest = self.dests[n];
            if dest == (self.units[i].x, self.units[i].y) {
                continue;
            }
            self.order_ids[count] = id;
            self.dests[count] = dest;
            count += 1;
        }
        self.order_ids.truncate(count);
        self.dests.truncate(count);
        self.cancel_boarding_for_orders();
        for n in 0..count {
            let Some(i) = self.index_of(self.order_ids[n]) else {
                continue;
            };
            let (x, y) = self.dests[n];
            if self.is_braced(i) {
                self.leave_stance(i);
            }
            self.clear_maneuver(i);
            self.interrupt_watch(i);
            let agent = &mut self.agents[i];
            agent.order = Order::Move { x, y };
            agent.maneuver = Maneuver::Advance { x, y };
            agent.retaliate = false;
            agent.path_outside = false;
        }
        count
    }

    /// Attack-move living player units toward `(x, y)`. Rejects non-player / missing /
    /// dead ids and out-of-bounds, unplayable, or extreme coordinates without changing orders.
    pub fn attack_move(&mut self, ids: &[u32], x: i32, y: i32) {
        if self.winner.is_some() {
            return;
        }
        if x == i32::MIN || y == i32::MIN || x == i32::MAX || y == i32::MAX {
            return;
        }
        if !self.in_bounds(x, y) {
            return;
        }
        // Playable-mask destinations: reject before canceling prior orders.
        if !self.player_dest_playable(x, y) {
            return;
        }
        if !self.player_command_ids_ok(ids) {
            return;
        }
        // Let the common movement admission pass cancel work and assign slots.
        // Only admitted walkers and drivers switch to the advance mission.
        if !self.move_mobile_group(ids, x, y, None) {
            return;
        }
        for &id in &self.order_ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let agent = &mut self.agents[i];
            agent.motion.end_run();
            turret::cancel_body_turning(&mut agent.body);
            if let Order::Move { x, y } = agent.order {
                agent.maneuver = Maneuver::Advance { x, y };
            }
        }
    }

    /// Manual hold-ground for living player units. Rejects foreign / missing / dead ids
    /// without changing any orders. Does not undeploy braced infantry (hold in place).
    pub fn guard(&mut self, ids: &[u32]) {
        self.set_guard(ids, false);
    }

    pub(super) fn set_guard(&mut self, ids: &[u32], area: bool) {
        if self.winner.is_some() {
            return;
        }
        if !self.player_command_ids_ok(ids) {
            return;
        }
        self.cancel_boarding(ids);
        self.cancel_capture(ids);
        self.cancel_unloading(ids);
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            self.agents[i].garrison_target = None;
            self.agents[i].order = Order::Idle;
            self.agents[i].retaliate = false;
            self.agents[i].path_outside = false;
            if self.is_walking_infantry(i) && !self.parachuting_at(i) {
                self.cancel_deploy_landing(i);
            }
            self.interrupt_watch(i);
            self.agents[i].scan.hover_move = false;
            // The player command posts a mobile sentry. Deployed weapons,
            // pad aircraft and workers keep the stationary watch.
            if area
                && self.can_watch_area(i)
                && !self.agents[i].worker
                && !self.is_braced(i)
                && !self.infantry_holds_ground_at(i)
                && self.unit_mobile(i)
                && (self.has_weapon(i) || self.mends(i))
            {
                self.clear_maneuver(i);
                self.agents[i].scan.ordered();
                self.agents[i].firing_goal = None;
                self.begin_area_watch(i, self.tick.saturating_add(1));
                if self.units[i].kind == super::KIND_TANK && self.hover_patrol(i) {
                    // Vehicles accept a navigation request at their own post.
                    // Infantry only take off for a different destination.
                    let unit = self.units[i];
                    self.agents[i].firing_goal = Some((unit.x as u16, unit.y as u16));
                }
            } else {
                self.agents[i].maneuver = Maneuver::Hold;
                self.agents[i].motion.end_run();
                turret::cancel_body_turning(&mut self.agents[i].body);
            }
            // Explicit player order wakes sleep / drops hunt.
            self.agents[i].sleeping = false;
            self.agents[i].hunting = false;
        }
    }

    /// Scatter living player ground mobiles outward from the group center.
    /// Ignores flyers and buildings. Rejects foreign / missing / dead ids atomically.
    pub fn scatter(&mut self, ids: &[u32]) {
        if self.winner.is_some() {
            return;
        }
        if !self.player_command_ids_ok(ids) {
            return;
        }
        let clear: Vec<u32> = ids
            .iter()
            .copied()
            .filter(|&id| !self.leaving_producer(id) && !self.unloading_on_ground(id))
            .collect();
        let ids = &clear[..];
        self.cancel_boarding(ids);
        self.cancel_capture(ids);
        for &id in ids {
            if let Some(i) = self.index_of(id) {
                self.agents[i].garrison_target = None;
                self.agents[i].motion.end_run();
                turret::cancel_body_turning(&mut self.agents[i].body);
            }
        }
        // Legal scatter undeploys braced infantry before dispersing.
        for &id in ids {
            if let Some(i) = self.index_of(id) {
                self.leave_stance(i);
            }
        }
        self.order_ids.clear();
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            if !self.unit_mobile(i) || self.units[i].kind == KIND_BASE {
                continue;
            }
            if self.agents[i].mobility == MOBILITY_FLY {
                continue;
            }
            self.order_ids.push(id);
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        if self.order_ids.is_empty() {
            return;
        }

        let mut sum_x: i64 = 0;
        let mut sum_y: i64 = 0;
        for &id in &self.order_ids {
            let i = self.index_of(id).unwrap();
            sum_x += i64::from(self.units[i].x);
            sum_y += i64::from(self.units[i].y);
        }
        let n = self.order_ids.len() as i64;
        let cx = (sum_x / n) as i32;
        let cy = (sum_y / n) as i32;

        self.ensure_occupancy();
        self.dests.clear();
        self.dests.reserve(self.order_ids.len());
        let mut claimed: Vec<usize> = Vec::new();
        self.with_path_playable_gate(true, |b| {
            for (slot, &id) in b.order_ids.iter().enumerate() {
                let i = b.index_of(id).unwrap();
                let ux = b.units[i].x;
                let uy = b.units[i].y;
                let mode = b.agents[i].mobility;
                let (sx, sy) = scatter_seed(ux, uy, cx, cy, slot);
                let cell = b
                    .first_free_spiral_for_claim(sx, sy, mode, &claimed)
                    .or_else(|| b.first_free_spiral_for_claim(ux, uy, mode, &claimed))
                    .unwrap_or((ux, uy));
                if let Some(ci) = b.cell_index(cell.0, cell.1) {
                    claimed.push(ci);
                }
                b.dests.push(cell);
            }
        });

        for n in 0..self.order_ids.len() {
            let Some(i) = self.index_of(self.order_ids[n]) else {
                continue;
            };
            self.interrupt_watch(i);
            let (dx, dy) = self.dests[n];
            self.agents[i].order = Order::Move { x: dx, y: dy };
            self.agents[i].retaliate = false;
            self.agents[i].path_outside = false;
            self.agents[i].maneuver = Maneuver::None;
            // Explicit player order wakes sleep / drops hunt.
            self.agents[i].sleeping = false;
            self.agents[i].hunting = false;
        }
    }

    /// Campaign script scatter for one same-side living ground mobile.
    ///
    /// Selects a cell from a fixed 3×3 stack pool (Chebyshev radius 1, center
    /// included then discarded when drawn) via `pick`, preferring an unblocked
    /// playable in-bounds candidate, then issues a single-unit Move without
    /// formation or `script_move` path-outside. Unplayable / off-map draws
    /// still consume a pick. `true` only when a Move order is issued.
    ///
    /// `pick(n)` must return `0..=n` inclusive (`n` = current pool length). The
    /// final pool entry is taken without calling `pick`; a draw of `n` is an
    /// empty draw and is retried with a hard cap against infinite loops.
    pub fn script_scatter_one(
        &mut self,
        side: u8,
        id: u32,
        pick: &mut impl FnMut(u32) -> u32,
    ) -> bool {
        if !self.campaign || self.winner.is_some() {
            return false;
        }
        self.scatter_team_member(side, id, &mut |_, count| pick(count))
    }

    /// Consume the simulation stream only for valid scattering members.
    pub fn ai_team_scatter(&mut self, side: u8, ids: &[u32]) {
        if !self.ai_team_active(side) {
            return;
        }
        for &id in ids {
            self.scatter_team_member(side, id, &mut |b, count| b.next_ai_choice(0..=count - 1));
        }
    }

    /// Send one unit off a foundation, whoever controls it.
    pub(super) fn clear_site_member(&mut self, side: u8, id: u32) {
        self.scatter_team_member(side, id, &mut |b, count| b.next_ai_choice(0..=count - 1));
    }

    fn scatter_team_member(
        &mut self,
        side: u8,
        id: u32,
        pick: &mut impl FnMut(&mut Battle, u32) -> u32,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let u = self.units[i];
        if u.side != side || u.hp <= 0 {
            return false;
        }
        if !self.unit_mobile(i) || u.kind == KIND_BASE {
            return false;
        }
        if self.agents[i].mobility == MOBILITY_FLY {
            return false;
        }

        let ux = u.x;
        let uy = u.y;
        let mode = self.agents[i].mobility;
        self.ensure_occupancy();
        let Some((dx, dy)) = self.script_scatter_pick_cell(ux, uy, mode, id, pick) else {
            return false;
        };

        // Direct single-unit Move: no formation assign, no path_outside.
        self.cancel_boarding(&[id]);
        self.interrupt_watch(i);
        self.leave_stance(i);
        turret::cancel_body_turning(&mut self.agents[i].body);
        self.agents[i].order = Order::Move { x: dx, y: dy };
        self.agents[i].retaliate = false;
        self.agents[i].path_outside = false;
        self.agents[i].maneuver = Maneuver::None;
        true
    }

    /// Whether a previously issued script scatter Move for `id` is still in flight.
    ///
    /// One `index_of`: missing / dead / boarded (limbo, not on the active roster)
    /// → `false` without scanning cargo. `true` while `Order::Move` remains, or
    /// while the last cell's effective scaled stride is still cooling. Auto
    /// Guard / Attack without that in-transit stride must not keep this pending.
    pub fn script_scatter_pending(&self, id: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        if matches!(self.agents[i].order, Order::Move { .. }) {
            return true;
        }
        let a = &self.agents[i];
        // Last-cell scaled stride still cooling (same gate as stride_ticks > 0).
        a.motion.scale != 0 && a.move_cooldown != 0 && a.motion.stride != 0
    }

    /// 3×3 without-replacement pool around `(ux, uy)`. Prefers passable,
    /// unoccupied cells; falls back to the last playable in-bounds non-center
    /// draw. Unplayable / off-map draws still consume a pick and never become
    /// destinations (path gate may be off for other script moves).
    fn script_scatter_pick_cell(
        &mut self,
        ux: i32,
        uy: i32,
        mode: u8,
        self_id: u32,
        pick: &mut impl FnMut(&mut Battle, u32) -> u32,
    ) -> Option<(i32, i32)> {
        // Fixed stack order: offset 0..8 row-major over [-1,+1]² (center = 4).
        let mut pool = [0u8, 1, 2, 3, 4, 5, 6, 7, 8];
        let mut len: u32 = 9;
        let mut selected: Option<(i32, i32)> = None;
        // Bound empty draws so a stuck pick cannot spin forever.
        let mut empty_budget: u32 = 64;

        while len > 0 {
            let index = if len == 1 {
                0
            } else {
                let mut index = pick(self, len);
                while index >= len {
                    if empty_budget == 0 {
                        // Exhausted safe retries: stop drawing; keep best so far.
                        return selected;
                    }
                    empty_budget -= 1;
                    index = pick(self, len);
                }
                index
            };

            let offset = pool[index as usize];
            // Preserve remaining order (splice semantics).
            let mut i = index as usize;
            while i + 1 < len as usize {
                pool[i] = pool[i + 1];
                i += 1;
            }
            len -= 1;

            let ox = i32::from(offset % 3);
            let oy = i32::from(offset / 3);
            let tx = ux - 1 + ox;
            let ty = uy - 1 + oy;

            // Center stays in the pool but is discarded when drawn.
            if tx == ux && ty == uy {
                continue;
            }
            // Storage rectangle plus playable mask. Invalid cells still burn
            // this draw and must not overwrite a prior blocked fallback.
            if !self.in_bounds(tx, ty) || !self.cell_playable(tx, ty) {
                continue;
            }
            // Ordinary ground height: same rule as ground_edge_ok / isEligibleTile
            // (abs delta must be < 2). Empty ground_levels keeps flat behaviour.
            // Filter before recording a blocked fallback candidate.
            if !self.script_scatter_ground_height_ok(ux, uy, tx, ty) {
                continue;
            }
            // TODO(compat): bridge upper/lower elevation eligibility needs
            // bridge/layer surfaces; without them only ordinary ground_levels
            // deltas are checked (no fabricated bridge paths).
            // TODO(compat): deploy-delay undeploy gating needs undeployDelay;
            // brace undeploy still uses leave_stance only after a destination
            // is chosen.
            selected = Some((tx, ty));

            if self.script_scatter_cell_clear(tx, ty, mode, self_id) {
                return Some((tx, ty));
            }
        }

        selected
    }

    /// Ordinary ground height gate for scatter candidates. Empty `ground_levels`
    /// → unrestricted (flat). Otherwise `|z(from) - z(to)| < 2`.
    fn script_scatter_ground_height_ok(&self, fx: i32, fy: i32, tx: i32, ty: i32) -> bool {
        if self.ground_levels.is_empty() {
            return true;
        }
        let Some(from) = self.cell_index(fx, fy) else {
            return false;
        };
        let Some(to) = self.cell_index(tx, ty) else {
            return false;
        };
        self.ground_levels[from].abs_diff(self.ground_levels[to]) < 2
    }

    /// Unblocked candidate: terrain-passable and free of other living occupants
    /// on this mobility layer (self mark ignored).
    fn script_scatter_cell_clear(&self, x: i32, y: i32, mode: u8, self_id: u32) -> bool {
        if !self.terrain_passable(x, y, mode) {
            return false;
        }
        let Some(cell) = self.cell_index(x, y) else {
            return false;
        };
        let mark = self.layer_mark(cell, mode);
        if mark == 0 {
            return true;
        }
        let oi = (mark as usize).saturating_sub(1);
        if oi >= self.units.len() || self.units[oi].hp <= 0 {
            return false;
        }
        self.units[oi].id == self_id
    }

    /// Clear maneuver state by agent index.
    /// Stop the current run without charging a second terminal sample.
    pub(super) fn clear_maneuver(&mut self, ui: usize) {
        if ui < self.agents.len() {
            self.ground_path.discard_route(self.units[ui].id);
            if self.agents[ui].maneuver == Maneuver::WalkMove
                && self.agents[ui].order == Order::Idle
            {
                self.agents[ui].scan.visit = self.tick.saturating_add(1);
            }
            self.agents[ui].maneuver = Maneuver::None;
            self.agents[ui].scan.flight = FlightContact::None;
            self.agents[ui].motion.end_run();
            self.agents[ui].motion.flags &= !super::motion::loco::FLAG_STEP_PENDING;
            turret::cancel_body_turning(&mut self.agents[ui].body);
        }
    }

    /// Dispatch the mission before the next object starts its turn. A walker
    /// can reserve a sub-cell during that visit, immediately after its timer.
    pub(super) fn visit_mobile_mission(
        &mut self,
        ui: usize,
        explored: &dyn Fn(u8, i32, i32) -> bool,
    ) {
        if self.units[ui].in_parasite_limbo() {
            return;
        }
        if self.agents[ui].order == Order::AreaUnload {
            self.visit_area_unload(ui);
            return;
        }
        if self.agents[ui].area_profile.is_some() && self.visit_timed_area(ui) {
            // Completing the self-cell mission consumes this visit. A due
            // sentry search resumes on the next mission dispatch.
            return;
        }
        if self.agents[ui].stance.is_some() && self.visit_foot_deployment(ui) {
            // Unfolding holds the mission deadline. A sentry can still refresh
            // a contact and release the active weapon while the strip runs.
            if self.is_braced(ui) {
                self.visit_mobile_search(ui);
                self.visit_infantry_discharge(ui);
            }
            return;
        }
        // Deployed sentries finish the mission and search visits before
        // a simultaneous shot starts its reload.
        let deployed_gun = self.is_braced(ui) && self.foot_deployment(ui).is_some();
        if !deployed_gun {
            self.visit_infantry_discharge(ui);
        }
        let a = &self.agents[ui];
        if a.ingress_visit != 0 || a.maneuver == Maneuver::WalkMove {
            self.ensure_occupancy();
            let before = self.units[ui];
            self.resolve_movers(ui..ui + 1, false);
            self.agents[ui].walk_visited = true;
            self.note_walker_reservation(ui, before);
            return;
        }
        if self.agents[ui].relief.is_active() && self.visit_relief(ui) {
            return;
        }
        // Idle mobiles may acquire a default watch, while only an active
        // navigation or attack order can establish a drive clock.
        if self.agents[ui].order == Order::Idle {
            if self.units[ui].kind != KIND_BASE {
                self.resume_default_watch(ui);
            }
        } else if self.agents[ui].ground_guard.is_none() {
            self.admit_drive_order(ui);
        }
        let a = &self.agents[ui];
        // Without a watch or a contact there is no ordinary search or
        // release. Engineers, ships and aircraft have independent visits.
        if a.ground_guard.is_none()
            && !matches!(a.order, Order::Guard { .. })
            && !a.hunting
            && !a.special.engineer
            && a.motion.jet == 0
            && !a.motion.parked_guard
            && a.naval.ship.is_none()
            && !deployed_gun
        {
            return;
        }
        let hunting = self.timed_ground_hunter(ui);
        if hunting || self.timed_jet_hunter(ui) {
            self.visit_hunt(ui);
        } else if a.motion.parked_guard {
            self.poll_jumpjet_guard(ui);
        } else if !self.centering_guard(ui) && self.scripted_hover_move(ui) {
            if self.tick >= a.scan.visit {
                let interval = if matches!(a.scan.flight, FlightContact::Reply(_)) {
                    self.infantry_attack_ticks
                } else {
                    self.ground_move_ticks
                };
                if let Some(period) = interval {
                    let delay = self.next_mission_interval(period);
                    self.agents[ui].scan.visit = self.tick.saturating_add(delay);
                }
            }
        } else if a.ground_guard.is_some() {
            if self.schedule_crew_guard(ui) {
                return;
            }
            self.visit_ground_guard_with_sight(ui, explored);
        }
        // A mission visit may have changed the watch or its deadline.
        // Ships can accept a pending contact before the next timed search.
        let a = &self.agents[ui];
        if a.special.engineer
            || a.motion.jet != 0
            || a.naval.ship.is_some()
            || (!a.scan.waiting_for_guard(self.tick, false)
                && (a.ground_guard.is_none() || self.is_local_watch(ui)))
        {
            self.visit_mobile_search(ui);
        }
        if deployed_gun {
            self.visit_infantry_discharge(ui);
        }
        // A mobile controller on Guard rearms at its own weapon visit,
        // before a later sentry schedules its next mission. The projectile
        // still resolves in the impact pass. Infantry use their fire-up visit.
        let agent = &self.agents[ui];
        let guard_release = matches!(agent.order, Order::Guard { .. })
            && self.units[ui].kind != KIND_BASE
            && self.units[ui].kind != super::KIND_INFANTRY
            && self.control_primary(agent);
        // A hunter still closing distance needs the post-movement pass.
        if agent.firing_goal.is_none()
            && (guard_release || (hunting && matches!(agent.order, Order::Attack { .. })))
        {
            self.visit_weapon_release(ui);
        }
    }

    /// Drive Advance / Hold against the current targeting index (read-only queries).
    /// Called after [`Battle::prepare_targeting_index`] and before [`Battle::base_defense`].
    /// Armed workers are owned by the shared harvest return / slave path — Hold/Advance
    /// must not cancel dock, chrono, gather, or slave-deposit moves between economy ticks.
    /// Harvest interrupt/resume lives in match `Harvest` (`Interrupted` → Idle after delay).
    /// Also ticks Jumpjet / Winged air↔ground and chrono warp
    /// before [`Battle::resolve_movement`].
    pub(super) fn update_maneuvers(&mut self, explored: &dyn Fn(u8, i32, i32) -> bool) {
        self.begin_march_batch();
        for ui in 0..self.units.len() {
            if self.units[ui].hp <= 0 {
                continue;
            }
            if self.units[ui].kind == super::KIND_INFANTRY {
                self.visit_infantry_posture(ui);
            }
            if self.agents[ui].opportunity_fire || self.agents[ui].scan.has_move_search() {
                self.visit_opportunity(ui);
            }
            let pending = !self.campaign
                || !self
                    .ground_hunt
                    .as_ref()
                    .is_some_and(|h| h.dispatched.get(ui) == Some(&true));
            if self.agents[ui].worker && !self.agents[ui].hunting {
                if pending {
                    self.visit_placed_miner_guard(ui);
                }
                continue;
            }
            if pending {
                self.visit_mobile_mission(ui, explored);
            }
            if self.agents[ui].motion.jet != 0 && self.visit_flight_contact(ui) {
                continue;
            }
            match self.agents[ui].maneuver {
                Maneuver::None => {}
                Maneuver::ChargeApproach { target } | Maneuver::ChargeStation { target, .. } => {
                    if self.agents[ui].order != (Order::Attack { target }) {
                        self.agents[ui].maneuver = Maneuver::None;
                    }
                }
                Maneuver::C4Planted => {
                    if !matches!(self.agents[ui].order, Order::Attack { .. }) {
                        self.clear_maneuver(ui);
                    }
                }
                Maneuver::C4Retreat {
                    target,
                    origin,
                    leg,
                } => {
                    self.finish_c4_retreat(ui, target, origin, leg);
                }
                Maneuver::GuardMove | Maneuver::WalkMove => {
                    if !matches!(self.agents[ui].order, Order::Move { .. }) {
                        self.agents[ui].maneuver = Maneuver::None;
                    }
                }
                Maneuver::WaypointReply { x, y, .. } => self.update_waypoint_reply(ui, x, y),
                Maneuver::Advance { x, y } => self.update_advance(ui, x, y),
                Maneuver::Breach {
                    target,
                    x,
                    y,
                    resume,
                } => self.update_breach(ui, target, (x, y), resume),
                Maneuver::Hold => self.update_hold(ui),
            }
        }
        self.end_march_batch();
        // Only aircraft need a transition check between sparkle updates.
        let sparkle = self.tick.is_multiple_of(24);
        for ui in 0..self.units.len() {
            let unit = &self.units[ui];
            if unit.hp <= 0 {
                continue;
            }
            let kind = self.agents[ui].motion.kind;
            let flight = kind == super::motion::loco::LocomotorKind::Jumpjet as u8
                || kind == super::motion::loco::LocomotorKind::Winged as u8;
            if !flight && !sparkle {
                continue;
            }
            if self.chrono_frozen(ui) {
                if sparkle && unit.kind != KIND_BASE {
                    // Ground sparkle origin is displaced equally along both
                    // map axes. Keep the real subcell and floor elevation.
                    let (mut origin, _) = self.surface_position_at(ui);
                    if self.agents[ui].mobility != super::MOBILITY_FLY {
                        const SPARKLE_OFFSET_LEPTONS: i32 = 120;
                        origin[0] += SPARKLE_OFFSET_LEPTONS;
                        origin[1] += SPARKLE_OFFSET_LEPTONS;
                    }
                    self.emit_visual(ui, super::CombatVisualKind::ChronoSparkle(origin));
                }
                continue;
            }
            if flight {
                let _ = self.update_air_ground(unit.id);
            }
        }
    }

    /// The active Move owns the entire physical leg. An attack request
    /// cannot replace it while the locomotor is still approaching its spot.
    fn visit_flight_contact(&mut self, ui: usize) -> bool {
        let a = &self.agents[ui];
        let advance = matches!(a.maneuver, Maneuver::Advance { .. });
        let previous = a.scan.flight;
        if let FlightContact::Reply(target) = previous
            && a.order == (Order::Attack { target })
            && self.hover_reply_valid(ui, target)
        {
            return false;
        }
        // The wound response owns the next mission visit. A passive
        // search may not discard it simply because the attacker is distant.
        if let FlightContact::Reply(target) = previous
            && matches!(a.order, Order::Move { .. })
            && self.hover_reply_valid(ui, target)
        {
            return true;
        }
        let moving = matches!(a.order, Order::Move { .. }) && self.infantry_flight_leg(ui);
        if !moving || (!advance && a.maneuver != Maneuver::None) {
            self.agents[ui].scan.flight = FlightContact::None;
            return false;
        }
        let unit = self.units[ui];
        let arriving = matches!(a.order, Order::Move { x, y } if (x, y) == (unit.x, unit.y));
        if !(advance || arriving)
            || a.sleeping
            || a.hunting
            || a.worker
            || self.guard_unavailable(ui)
            || (!advance && a.no_passive && !self.is_berserk(unit.id))
        {
            self.agents[ui].scan.flight = FlightContact::None;
            return true;
        }
        let target = previous
            .target()
            .filter(|&id| self.maneuver_target_valid(ui, id))
            .or_else(|| self.pick_maneuver_target(ui));
        self.agents[ui].scan.flight = match target {
            Some(id) if advance => FlightContact::Queued(id),
            Some(id) => FlightContact::Approach(id),
            None if advance => previous.lost(),
            None => FlightContact::None,
        };
        true
    }

    fn update_advance(&mut self, ui: usize, dest_x: i32, dest_y: i32) {
        let ux = self.units[ui].x;
        let uy = self.units[ui].y;
        if ux == dest_x && uy == dest_y {
            // Arrived: do not resume attack-move after this point; drop loco momentum.
            self.clear_maneuver(ui);
            return;
        }

        match self.agents[ui].order {
            Order::Guard { target } => {
                if !self.maneuver_target_valid(ui, target) {
                    self.agents[ui].order = Order::Move {
                        x: dest_x,
                        y: dest_y,
                    };
                    self.agents[ui].retaliate = false;
                    self.renew_way(ui);
                }
            }
            Order::Move { .. } | Order::Idle => {
                if let Some(target) = self.pick_maneuver_target(ui) {
                    self.agents[ui].order = Order::Guard { target };
                    self.agents[ui].retaliate = false;
                    return;
                }
                if matches!(self.agents[ui].order, Order::Idle) {
                    self.agents[ui].order = Order::Move {
                        x: dest_x,
                        y: dest_y,
                    };
                    self.agents[ui].retaliate = false;
                    self.renew_way(ui);
                }
            }
            Order::Attack { .. }
            | Order::AttackGround { .. }
            | Order::Repair { .. }
            | Order::AreaUnload
            | Order::Unfold { .. } => {
                // Explicit orders supersede advance. Their issuers clear the maneuver.
            }
        }
    }

    fn update_hold(&mut self, ui: usize) {
        match self.agents[ui].order {
            Order::Idle => {
                if let Some(target) = self.pick_maneuver_target(ui) {
                    self.agents[ui].order = Order::Guard { target };
                    self.agents[ui].retaliate = false;
                }
            }
            Order::Guard { target } => {
                if !self.maneuver_target_valid(ui, target) {
                    // Drop to Idle; resolve_movement also clears chase. Reacquire next tick.
                    self.agents[ui].order = Order::Idle;
                    self.agents[ui].retaliate = false;
                }
            }
            Order::Move { .. } => {
                // Hold is in-place; cancel leftover walk then reacquire.
                self.agents[ui].order = Order::Idle;
                self.agents[ui].retaliate = false;
                if let Some(target) = self.pick_maneuver_target(ui) {
                    self.agents[ui].order = Order::Guard { target };
                }
            }
            Order::Attack { .. }
            | Order::AttackGround { .. }
            | Order::Repair { .. }
            | Order::AreaUnload
            | Order::Unfold { .. } => {}
        }
    }

    fn pick_maneuver_target(&mut self, ui: usize) -> Option<u32> {
        let holding = self.agents[ui].maneuver == Maneuver::Hold;
        let mends = holding && self.mends(ui);
        if !self.has_weapon(ui) && !mends {
            return None;
        }
        let target = if holding {
            self.passive_target(ui)?
        } else {
            self.nearest_hostile_in_weapon_range(ui)?
        };
        let ti = self.index_of(target)?;
        if !mends && !self.can_engage_target(ui, ti) {
            return None;
        }
        Some(target)
    }

    /// A contact that a guard or an advance may keep without a chase: one that
    /// a search could pick, or the attacker that the unit is answering.
    pub(super) fn maneuver_target_valid(&self, ui: usize, target: u32) -> bool {
        self.index_of(target).is_some_and(|ti| {
            if self.mends(ui) {
                return self.mends_from_here(ui, ti);
            }
            (self.answers_fire(ui, ti)
                || (self.combat_may_target(ui, ti) && self.acquisition_candidate(ui, ti)))
                && self.fires_from_here(ui, ti)
        })
    }

    /// The target is alive, seen and within the reach of the weapon for it.
    pub(super) fn fires_from_here(&self, ui: usize, ti: usize) -> bool {
        if self.units[ti].hp <= 0
            || !self.tracked_target_visible(ui, ti)
            || !self.can_engage_target(ui, ti)
        {
            return false;
        }
        let dist = chebyshev(
            self.units[ui].x,
            self.units[ui].y,
            self.units[ti].x,
            self.units[ti].y,
        );
        self.in_attack_range(ui, ti, dist)
    }

    /// Every id must be a living player unit; otherwise the whole command is rejected.
    fn player_command_ids_ok(&self, ids: &[u32]) -> bool {
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                return false;
            };
            if !self.player_controls_at(i) {
                return false;
            }
        }
        true
    }
}

/// One step outward from the group center; stacked-on-center uses a stable cardinal.
fn scatter_seed(ux: i32, uy: i32, cx: i32, cy: i32, slot: usize) -> (i32, i32) {
    let dx = ux.saturating_sub(cx);
    let dy = uy.saturating_sub(cy);
    if dx == 0 && dy == 0 {
        return match slot % 4 {
            0 => (ux.saturating_add(1), uy),
            1 => (ux, uy.saturating_add(1)),
            2 => (ux.saturating_sub(1), uy),
            _ => (ux, uy.saturating_sub(1)),
        };
    }
    (
        ux.saturating_add(dx.signum()),
        uy.saturating_add(dy.signum()),
    )
}

#[cfg(test)]
mod tests;
