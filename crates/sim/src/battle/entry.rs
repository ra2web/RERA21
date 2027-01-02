//! Shared building enter / exit for players and campaign squads.
//! Covers tank bunker, grinder / recycle, bio reactor, hospital, armory, and battle-bunker
//! garrison hand-off. Progress, admission, ownership, and destruction clearing.
//!

mod absorber;
mod bunker;
pub use bunker::BerthPose;
mod service;

use alloc::vec::Vec;

use super::{
    Battle, KIND_BASE, KIND_INFANTRY, KIND_TANK, MOBILITY_FLY, MOBILITY_LAND, Order, SIDE_ALLY,
    SIDE_ENEMY, SIDE_NEUTRAL, SIDE_PLAYER, TICKS_PER_SECOND, maneuvers::Maneuver,
};

/// Building enter kind shared by player orders and script facility actions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum BuildingUse {
    /// Infantry garrison / occupy (neutral or own shelter).
    Garrison = 0,
    /// Own-side tank bunker (`Bunker=yes`).
    TankBunker = 1,
    /// Own-side grinder / recycler (`Grinding` / `Cloning`).
    Grinder = 2,
    /// Bio reactor / absorb building accepting allied passengers.
    BioReactor = 3,
    /// Own-side hospital enter / heal.
    Hospital = 4,
    /// Own-side faction battle bunker (not TechLevel=-1 map shelter).
    BattleBunker = 5,
    /// A vehicle remains a live battlefield unit while being serviced.
    Service = 6,
    /// Single-infantry training with a finite supply of courses.
    Armory = 7,
}

impl BuildingUse {
    fn queued_ingress(self) -> bool {
        matches!(self, Self::BioReactor | Self::Armory | Self::Hospital)
    }

    fn single_bed(self) -> bool {
        matches!(self, Self::Hospital | Self::Armory)
    }
}

/// Match-visible pulses from enter / repair / infiltrate / recycle completions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuildingPulse {
    Infiltrated {
        building: u32,
        actor: u32,
        side: u8,
        /// The spy is consumed before the economy settles this visit.
        house: Option<u32>,
    },
    Recycled {
        actor: u32,
        side: u8,
        refund: u32,
        grinding: bool,
    },
    Repaired {
        building: u32,
        actor: u32,
    },
    /// Hospital finished healing and evacuated `actor`.
    Healed {
        building: u32,
        actor: u32,
    },
}

#[derive(Clone, Copy)]
struct PendingEnter {
    unit: u32,
    building: u32,
    kind: BuildingUse,
    side: u8,
    /// Player reservations; script approaches keep path_outside.
    player: bool,
    /// A mutual repair agreement belongs to these houses until the order ends.
    service_houses: Option<(u32, u32)>,
    next_service: Option<service::Visit>,
    landed: Option<u32>,
}

#[derive(Clone, Copy)]
struct HospitalJob {
    building: u32,
    patient: u32,
    ready_at: u32,
    training: bool,
    /// HP already restored; exit may still be blocked (keep job, retry perimeter).
    healed: bool,
}

/// Contiguous enter / hospital / pulse buffers owned by [`Battle`].
#[derive(Default)]
pub(super) struct Entries {
    /// Bound in acquisition order. Ownership and liveness are checked on delivery.
    pub(super) cloning_sites: Vec<u32>,
    recycle_at_cloning_sites: bool,
    owner_only_depots: bool,
    pending: Vec<PendingEnter>,
    /// Number of queued depot exits in pending. Only these need a pre-drive visit.
    service_departures: usize,
    departures: Vec<bunker::Departure>,
    tracks: Vec<bunker::Track>,
    hospital: Vec<HospitalJob>,
    unloading: Vec<absorber::Unload>,
    /// Stable IDs displaced by a preceding arrival during this visit.
    displaced: Vec<u32>,
    pulses: Vec<BuildingPulse>,
    scratch: Vec<u32>,
}

impl Battle {
    /// Some rulesets also allow infantry to be returned at a cloning facility.
    pub fn set_clone_recycling(&mut self, enabled: bool) {
        self.entries.recycle_at_cloning_sites = enabled;
    }

    fn recycler(&self, q: &super::Quarters) -> bool {
        q.grinding || (self.entries.recycle_at_cloning_sites && q.cloning)
    }

    pub(super) fn has_berth_tracks(&self) -> bool {
        !self.entries.tracks.is_empty()
    }

    pub(super) fn facility_contact(&self, id: u32) -> bool {
        self.entries.pending.iter().any(|entry| entry.unit == id)
    }

    /// Read-only pulses since the last clear (infiltrate / recycle / repair / heal).
    pub fn building_pulses(&self) -> &[BuildingPulse] {
        self.entries.pulses.as_slice()
    }

    /// Clear the pulse buffer (caller observes then drains).
    pub fn clear_building_pulses(&mut self) {
        self.entries.pulses.clear();
    }

    pub(super) fn push_building_pulse(&mut self, pulse: BuildingPulse) {
        self.entries.pulses.push(pulse);
    }

    /// The building owns the action. A client may supply only actors and target.
    pub fn facility_kind(&self, target: u32) -> Option<BuildingUse> {
        let i = self.index_of(target)?;
        // A depot answers each vehicle's house, which can differ from the issuer.
        if self.facility_structure_ok(i, BuildingUse::Service) {
            return Some(BuildingUse::Service);
        }
        let q = self.agents[i].quarters.as_ref()?;
        let kind = if q.bunker {
            BuildingUse::TankBunker
        } else if q.infantry_absorb || q.unit_absorb {
            BuildingUse::BioReactor
        } else if self.recycler(q) {
            BuildingUse::Grinder
        } else if q.armory.is_some() {
            BuildingUse::Armory
        } else if q.hospital {
            BuildingUse::Hospital
        } else {
            return None;
        };
        (self.entry_host_authorized(i, kind, self.human_side, true)
            && self.facility_structure_ok(i, kind))
        .then_some(kind)
    }

    pub fn can_exit_facility(&self, target: u32) -> bool {
        self.player_controls(target)
            && self.facility_kind(target) == Some(BuildingUse::BioReactor)
            && self.cargo_count(target) != 0
    }

    /// Unlike a group attack, these interactions depend on each member's
    /// current house. Hover never reserves the last place.
    pub(super) fn group_facility_entry(&self, ui: usize, ti: usize) -> bool {
        let Some(kind @ (BuildingUse::Service | BuildingUse::TankBunker | BuildingUse::BioReactor)) =
            self.facility_kind(self.units[ti].id)
        else {
            return false;
        };
        self.entry_authorized(ui, kind, self.human_side, true)
            && self.can_request_entry(ui, ti, kind, true)
            && self
                .facility_room(ti, kind)
                .is_none_or(|slots| slots >= u32::from(self.entry_cost(ui, kind)))
    }

    pub(super) fn approach_refused_facility(&self, ui: usize, ti: usize) -> bool {
        let u = self.units[ui];
        let refused = self.approach_refused_depot(ui, ti)
            || (u.kind == KIND_TANK
                && self.armed(ui)
                && self.facility_structure_ok(ti, BuildingUse::TankBunker)
                && !self.same_owner(ui, ti))
            || (u.kind == KIND_INFANTRY
                && self.facility_structure_ok(ti, BuildingUse::BioReactor)
                && !self.declared_ally(ti, ui));
        refused && self.declared_ally(ui, ti) && !self.entry_pending_unit(u.id)
    }

    /// Pick the eligible members of a mixed selection without making reservations.
    /// Sorted unit ids resolve contention for a final slot deterministically.
    pub fn facility_entrants(&self, ids: &[u32], target: u32) -> Option<Vec<u32>> {
        if self.winner.is_some() || ids.is_empty() {
            return None;
        }
        let kind = self.facility_kind(target)?;
        let ti = self.index_of(target)?;
        let mut room = self.facility_room(ti, kind);
        let mut batch = ids.to_vec();
        batch.sort_unstable();
        batch.dedup();
        batch.retain(|&id| {
            let Some(ui) = self.index_of(id) else {
                return false;
            };
            if !self.entry_authorized(ui, kind, self.human_side, true)
                || !self.can_request_entry(ui, ti, kind, true)
            {
                return false;
            }
            let cost = u32::from(self.entry_cost(ui, kind));
            if let Some(slots) = &mut room {
                if *slots < cost {
                    return false;
                }
                *slots -= cost;
            }
            true
        });
        (!batch.is_empty()).then_some(batch)
    }

    /// Static admission for a whole batch (player) or one unit (script path via side).
    pub fn can_enter(&self, ids: &[u32], target: u32, kind: BuildingUse) -> bool {
        self.enter_admission(ids, target, kind, self.human_side, true)
            .is_some()
    }

    /// Player enter order. Whole-batch validation; no partial mutate on failure.
    pub fn enter(&mut self, ids: &[u32], target: u32, kind: BuildingUse) -> bool {
        let Some(batch) = self.enter_admission(ids, target, kind, self.human_side, true) else {
            return false;
        };
        self.commit_enter_batch(&batch, target, kind, self.human_side, true)
    }

    /// Campaign / squad enter for one living member of `side`.
    pub fn script_enter(&mut self, side: u8, id: u32, target: u32, kind: BuildingUse) -> bool {
        if !self.campaign || self.winner.is_some() {
            return false;
        }
        if !matches!(side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY) {
            return false;
        }
        let Some(batch) = self.enter_admission(&[id], target, kind, side, false) else {
            return false;
        };
        self.commit_enter_batch(&batch, target, kind, side, false)
    }

    /// Unload bunker / bio / hospital cargo onto the footprint perimeter.
    /// Player-owned buildings only for the player path; script uses [`Self::script_exit`].
    pub fn exit_building(&mut self, id: u32) -> bool {
        if self.winner.is_some() {
            return false;
        }
        let Some(ti) = self.index_of(id) else {
            return false;
        };
        if self.units[ti].hp <= 0
            || (self.units[ti].side != self.human_side
                && !(self.campaign
                    && self.player_controls_at(ti)
                    && matches!(
                        self.facility_kind(id),
                        Some(BuildingUse::TankBunker | BuildingUse::BioReactor)
                    )))
        {
            return false;
        }
        if self.units[ti].kind != KIND_BASE {
            return false;
        }
        self.exit_building_cargo(id)
    }

    /// Campaign unload of a living same-side facility carrier.
    pub fn script_exit(&mut self, side: u8, id: u32) -> bool {
        if !self.campaign || self.winner.is_some() {
            return false;
        }
        if !matches!(side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY) {
            return false;
        }
        let Some(ti) = self.index_of(id) else {
            return false;
        };
        if self.units[ti].side != side || self.units[ti].hp <= 0 || self.units[ti].kind != KIND_BASE
        {
            return false;
        }
        self.exit_building_cargo(id)
    }

    /// Drop pending facility approaches for the listed unit ids.
    pub(super) fn cancel_entry(&mut self, ids: &[u32]) {
        if ids.is_empty() || self.entries.pending.is_empty() {
            return;
        }
        self.entries.scratch.clear();
        for &id in ids {
            self.entries.scratch.push(id);
        }
        self.entries.scratch.sort_unstable();
        self.entries.scratch.dedup();
        let mut i = 0;
        while i < self.entries.pending.len() {
            let unit = self.entries.pending[i].unit;
            if self.entries.scratch.binary_search(&unit).is_ok() {
                let pending = self.release_entry(i);
                if let Some(ui) = self.index_of(pending.unit) {
                    if self.agents[ui].order != Order::Idle {
                        // Only clear approach moves; leave later player orders.
                        if matches!(self.agents[ui].order, Order::Move { .. }) {
                            self.agents[ui].order = Order::Idle;
                            self.agents[ui].retaliate = false;
                            self.clear_maneuver(ui);
                        }
                    }
                    self.agents[ui].path_outside = false;
                }
            } else {
                i = i.saturating_add(1);
            }
        }
    }

    /// Drop pending approaches and hospital jobs aimed at a destroyed / sold building.
    pub(super) fn clear_entries_for_building(&mut self, building: u32) {
        self.entries
            .unloading
            .retain(|job| job.building != building);
        let mut i = 0;
        while i < self.entries.pending.len() {
            if self.entries.pending[i].building == building {
                let unit = self.entries.pending[i].unit;
                self.release_entry(i);
                if let Some(ui) = self.index_of(unit) {
                    self.agents[ui].order = Order::Idle;
                    self.agents[ui].retaliate = false;
                    self.agents[ui].path_outside = false;
                    self.clear_maneuver(ui);
                }
            } else {
                i = i.saturating_add(1);
            }
        }
        self.entries.hospital.retain(|j| j.building != building);
    }

    /// Advance pending facility approaches and hospital heal timers.
    #[cfg(test)]
    pub(super) fn tick_entries(&mut self) {
        self.tick_entries_with_accounts(&mut |_, _| false);
    }

    pub(super) fn tick_entries_with_accounts(&mut self, debit: &mut super::DebitRepair<'_>) {
        self.prune_entry_state();
        self.tick_departures();
        self.tick_absorber_exits();
        self.tick_pending_enters(debit);
        self.tick_hospital_jobs();
    }

    /// Reserve an appropriate building for a single squad member. The roster
    /// supplies candidates, while ownership and free slots are checked live.
    pub fn ai_team_enter(
        &mut self,
        side: u8,
        id: u32,
        kind: BuildingUse,
        buildings: impl Iterator<Item = u32>,
    ) -> bool {
        if !self.ai_team_active(side)
            || !matches!(
                kind,
                BuildingUse::TankBunker
                    | BuildingUse::BioReactor
                    | BuildingUse::BattleBunker
                    | BuildingUse::Grinder
            )
        {
            return false;
        }
        self.seek_team_facility(side, id, kind, buildings)
    }

    pub fn seek_control_facility(&mut self, id: u32, kind: BuildingUse) -> bool {
        if !matches!(kind, BuildingUse::BioReactor | BuildingUse::Grinder) {
            return false;
        }
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if !self.computer_controlled(i) {
            return false;
        }
        let side = self.units[i].side;
        let house = self.controlling_house(i);
        let mut ids = core::mem::take(&mut self.order_ids);
        ids.clear();
        ids.extend(self.units.iter().enumerate().filter_map(|(j, u)| {
            (u.hp > 0
                && u.kind == KIND_BASE
                && u.side == side
                && house.is_none_or(|h| self.controlling_house(j) == Some(h)))
            .then_some(u.id)
        }));
        let accepted = self.seek_team_facility(side, id, kind, ids.iter().copied());
        ids.clear();
        self.order_ids = ids;
        accepted
    }

    fn seek_team_facility(
        &mut self,
        side: u8,
        id: u32,
        kind: BuildingUse,
        buildings: impl Iterator<Item = u32>,
    ) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].side != side || !self.units[ui].has_combat_position() {
            return false;
        }
        let from = self.object_center_256(ui);
        let mut best = None;
        for target in buildings {
            let Some(ti) = self.index_of(target) else {
                continue;
            };
            if self.units[ti].side != side || !self.facility_structure_ok(ti, kind) {
                continue;
            }
            if kind == BuildingUse::Grinder
                && !self.agents[ti]
                    .quarters
                    .as_ref()
                    .is_some_and(|q| q.grinding)
            {
                continue;
            }
            let to = self.object_center_256(ti);
            let square = (0..3).fold(0u64, |sum, axis| {
                sum.saturating_add(u64::from(from[axis].abs_diff(to[axis])).pow(2))
            });
            // Equal distances prefer the more recently activated facility.
            let key = (
                super::range_square(square).isqrt(),
                core::cmp::Reverse(self.sight_visit_order(ti)),
                core::cmp::Reverse(target),
            );
            if best.is_some_and(|prior| key >= prior) {
                continue;
            }
            if !self.team_facility_accepts(ui, ti, kind) {
                continue;
            }
            best = Some(key);
        }
        let Some((_, _, core::cmp::Reverse(target))) = best else {
            return false;
        };
        if kind == BuildingUse::BattleBunker {
            self.commit_garrison_batch(&[id], target, false)
        } else {
            self.commit_enter_batch(&[id], target, kind, side, true)
        }
    }

    /// A team reserves the same berth and approach as an individual vehicle.
    /// A later member must see that reservation even before the lift starts.
    pub(super) fn team_facility_accepts(&self, ui: usize, ti: usize, kind: BuildingUse) -> bool {
        if kind == BuildingUse::BattleBunker {
            return self.script_garrison_ok(self.units[ui].id, self.units[ti].id);
        }
        self.can_request_entry(ui, ti, kind, true)
            && self
                .facility_room(ti, kind)
                .is_none_or(|room| room >= u32::from(self.entry_cost(ui, kind)))
            && (kind != BuildingUse::TankBunker || self.bunker_lane_open(ui, ti))
    }

    fn enter_admission(
        &self,
        ids: &[u32],
        target: u32,
        kind: BuildingUse,
        side: u8,
        player: bool,
    ) -> Option<Vec<u32>> {
        if self.winner.is_some() || ids.is_empty() {
            return None;
        }
        let ti = self.index_of(target)?;
        if !self.facility_structure_ok(ti, kind) {
            return None;
        }
        if kind != BuildingUse::Garrison && !self.entry_host_authorized(ti, kind, side, player) {
            return None;
        }
        if kind == BuildingUse::Garrison || kind == BuildingUse::BattleBunker {
            // BattleBunker already required non-map quarters above; garrison uses shelter gates.
            if player {
                return self.garrison_admission(ids, target);
            }
            if ids.len() != 1 {
                return None;
            }
            let id = ids[0];
            self.script_garrison_admission(id, target)
                .map(|u| alloc::vec![u])
        } else {
            let mut batch = ids.to_vec();
            batch.sort_unstable();
            batch.dedup();
            if batch.is_empty() {
                return None;
            }
            let mut need = 0u32;
            for &id in &batch {
                let ui = self.index_of(id)?;
                if !self.entry_authorized(ui, kind, side, player) {
                    return None;
                }
                // New orders reject units already queued (own or other facility).
                if !self.can_request_entry(ui, ti, kind, player) {
                    return None;
                }
                need = need.saturating_add(u32::from(self.entry_cost(ui, kind)));
            }
            if self
                .facility_room(ti, kind)
                .is_some_and(|slots| need > slots)
            {
                return None;
            }
            Some(batch)
        }
    }

    fn entry_host_authorized(
        &self,
        ti: usize,
        kind: BuildingUse,
        issuer: u8,
        player: bool,
    ) -> bool {
        let side = self.units[ti].side;
        side == issuer
            || kind == BuildingUse::Service
            || (kind == BuildingUse::Armory && self.allied(side, issuer))
            || (player && kind == BuildingUse::BioReactor)
            || (player
                && self.campaign
                && kind == BuildingUse::TankBunker
                && self.player_controls_at(ti))
    }

    fn entry_authorized(&self, ui: usize, kind: BuildingUse, issuer: u8, player: bool) -> bool {
        // During a shared simulation step several human seats can be active.
        // Only a campaign can grant command of an additional house.
        if player
            && self.campaign
            && matches!(
                kind,
                BuildingUse::Service | BuildingUse::BioReactor | BuildingUse::TankBunker
            )
        {
            return self.player_controls_at(ui);
        }
        self.units[ui].side == issuer
    }

    fn can_request_entry(&self, ui: usize, ti: usize, kind: BuildingUse, playable: bool) -> bool {
        self.facility_unit_ok(ui, ti, kind, None)
            && (!playable
                || kind != BuildingUse::Grinder
                || (self.agents[ui]
                    .quarters
                    .as_ref()
                    .is_some_and(|q| q.refund > 0)
                    && self.locomotor_of(self.units[ui].id) != super::LocomotorKind::Chrono))
    }

    pub(super) fn facility_structure_ok(&self, ti: usize, kind: BuildingUse) -> bool {
        if ti >= self.units.len() {
            return false;
        }
        let b = self.units[ti];
        if b.hp <= 0 || b.kind != KIND_BASE {
            return false;
        }
        if kind != BuildingUse::Grinder && self.is_controlled(b.id) {
            return false;
        }
        if self.building_up(ti) {
            return false;
        }
        let q = self.agents[ti].quarters.as_ref();
        match kind {
            BuildingUse::Garrison => self.is_shelter_unit(ti) && !self.at_or_below_red(ti),
            BuildingUse::BattleBunker => {
                let Some(q) = q else {
                    return false;
                };
                q.capacity > 0 && !q.map_garrison && !self.at_or_below_red(ti)
            }
            BuildingUse::Service => {
                self.abilities.rows.get(ti).is_some_and(|r| r.dock.enabled)
                    && self.weapon_powered(ti)
            }
            BuildingUse::TankBunker => q.is_some_and(|q| q.bunker),
            BuildingUse::BioReactor => {
                q.is_some_and(|q| q.infantry_absorb || q.unit_absorb) && self.agents[ti].lift[0] > 0
            }
            BuildingUse::Hospital => q.is_some_and(|q| q.hospital),
            BuildingUse::Armory => {
                q.is_some_and(|q| q.armory.is_some_and(|capacity| q.courses_used < capacity))
            }
            BuildingUse::Grinder => q.is_some_and(|q| self.recycler(q)),
        }
    }

    /// A pending order owns its reservation. New requests compete for a free
    /// seat and must obtain a fresh invitation from the current host.
    fn facility_unit_ok(
        &self,
        ui: usize,
        ti: usize,
        kind: BuildingUse,
        pending: Option<&PendingEnter>,
    ) -> bool {
        if ui >= self.units.len() {
            return false;
        }
        let u = self.units[ui];
        if !u.has_combat_position() || u.kind == KIND_BASE {
            return false;
        }
        if self.agents[ui].mobility == MOBILITY_FLY || self.agents[ui].motion.bridge_fall != 0 {
            return false;
        }
        let accepts_controlled = matches!(
            kind,
            BuildingUse::Service
                | BuildingUse::Grinder
                | BuildingUse::BioReactor
                | BuildingUse::TankBunker
        );
        if self.is_carried(u.id) || (!accepts_controlled && self.is_controlled(u.id)) {
            return false;
        }
        if self.control_links().any(|(c, _)| c == u.id) {
            return false;
        }
        if pending.is_none() && (self.entry_pending_unit(u.id) || self.scenario_pending(u.id)) {
            return false;
        }
        if self.agents[ui].engineer_target.is_some() || self.agents[ui].garrison_target.is_some() {
            return false;
        }
        let uq = self.agents[ui].quarters.as_ref();
        if uq.is_some_and(|q| q.berth_partner.is_some()) {
            return false;
        }
        let bq = self.agents[ti].quarters.as_ref();
        match kind {
            BuildingUse::Service => {
                self.service_vehicle(ui, ti, pending.and_then(|p| p.service_houses))
            }
            BuildingUse::TankBunker => {
                // A mission can transfer the pad without changing its
                // tactical side while the vehicle is still driving in.
                u.kind == KIND_TANK
                    && self.same_owner(ui, ti)
                    && uq.is_some_and(|q| q.bunkerable)
                    && (!self.parasite_attached(u.id) || self.on_berth(u.id))
            }
            BuildingUse::BioReactor => {
                let absorb_inf = bq.is_some_and(|q| q.infantry_absorb);
                let absorb_unit = bq.is_some_and(|q| q.unit_absorb);
                let ok =
                    (u.kind == KIND_INFANTRY && absorb_inf) || (u.kind == KIND_TANK && absorb_unit);
                if !ok || !self.declared_ally(ui, ti) || !self.declared_ally(ti, ui) {
                    return false;
                }
                let limit = self.agents[ti].lift[1];
                let size = self.lift_size(ui);
                !(size > limit && limit > 0)
            }
            BuildingUse::Armory => {
                u.kind == KIND_INFANTRY
                    && !self.is_deployed(u.id)
                    && self
                        .abilities
                        .rows
                        .get(ui)
                        .is_some_and(|row| !row.veteran.is_max(&self.abilities.globals.veteran))
            }
            BuildingUse::Hospital => u.kind == KIND_INFANTRY && u.hp < self.unit_max_hp(ui),
            BuildingUse::Grinder => {
                let grinding = bq.is_some_and(|q| q.grinding);
                // Engineers never recycle; chrono / fly already gated.
                if self.agents[ui].special.engineer {
                    return false;
                }
                if u.kind == KIND_INFANTRY {
                    bq.is_some_and(|q| self.recycler(q))
                } else if u.kind == KIND_TANK {
                    grinding
                } else {
                    false
                }
            }
            BuildingUse::Garrison | BuildingUse::BattleBunker => false,
        }
    }

    fn lift_size(&self, ui: usize) -> u8 {
        self.agents[ui].lift[2].max(1)
    }

    pub fn entry_destination(&self, id: u32) -> Option<u32> {
        self.entries
            .pending
            .iter()
            .find(|p| p.player && p.unit == id)
            .map(|p| p.building)
    }

    /// Any active entry, including a team reservation that has no player order line.
    pub fn entry_pending_unit(&self, id: u32) -> bool {
        self.entries.pending.iter().any(|p| p.unit == id)
    }

    /// The vehicle has arrived at the bunker, which now raises its walls. A
    /// parasite that attacks this late does not interrupt the entry.
    fn on_berth(&self, unit: u32) -> bool {
        self.entries
            .pending
            .iter()
            .any(|p| p.unit == unit && p.landed.is_some())
    }

    // A bunker has one vehicle berth and a hospital has one treatment bed.
    // Only the absorb building counts passengers by their transport size.
    fn entry_cost(&self, ui: usize, kind: BuildingUse) -> u8 {
        if kind == BuildingUse::BioReactor {
            self.lift_size(ui)
        } else {
            1
        }
    }

    fn facility_capacity(&self, ti: usize, kind: BuildingUse) -> u32 {
        if kind == BuildingUse::BioReactor {
            u32::from(self.agents[ti].lift[0])
        } else {
            1
        }
    }

    fn facility_room(&self, ti: usize, kind: BuildingUse) -> Option<u32> {
        if kind == BuildingUse::Armory {
            // One contact at a time. Other members of a group may approach
            // the door, but a course is not a seat reserved for each of them.
            return self
                .hospital_waiting(self.units[ti].id, self.entries.pending.len())
                .then_some(0);
        }
        if !matches!(kind, BuildingUse::TankBunker | BuildingUse::BioReactor) {
            return None;
        }
        let building = self.units[ti].id;
        if kind == BuildingUse::TankBunker
            && (self.agents[ti].quarters.as_ref()?.berth_partner.is_some()
                || self.bunker_lowering(building).is_some())
        {
            return Some(0);
        }
        let mut n = self.transport_occupied_size(building);
        for p in &self.entries.pending {
            if p.building != building {
                continue;
            }
            if let Some(ui) = self.index_of(p.unit) {
                n = n.saturating_add(u32::from(self.entry_cost(ui, p.kind)));
            }
        }
        Some(self.facility_capacity(ti, kind).saturating_sub(n))
    }

    fn bunker_lane_open(&self, ui: usize, ti: usize) -> bool {
        let (x, y) = self.bunker_goal(ui, ti);
        self.cell_index(x, y)
            .is_some_and(|cell| self.vehicle_lane(ti, cell, self.units[ui].id))
    }

    pub(super) fn commit_enter_batch(
        &mut self,
        batch: &[u32],
        target: u32,
        kind: BuildingUse,
        side: u8,
        playable: bool,
    ) -> bool {
        let player = playable && side == self.human_side;
        if matches!(kind, BuildingUse::Garrison | BuildingUse::BattleBunker) {
            return if player {
                self.garrison(batch, target)
            } else if batch.len() == 1 {
                self.script_garrison(batch[0], target)
            } else {
                false
            };
        }

        self.ensure_occupancy();
        let mut service_moves = Vec::new();
        for &id in batch {
            let Some(ui) = self.index_of(id) else {
                return false;
            };
            let Some(ti) = self.index_of(target) else {
                return false;
            };
            let open = match kind {
                BuildingUse::TankBunker => self.bunker_lane_open(ui, ti),
                BuildingUse::Service
                    if player
                        && self.campaign
                        && !self.armed(ui)
                        && !self.declared_ally(ui, ti) =>
                {
                    // The depot invited a driver that considers it hostile.
                    // An unarmed driver moves once, without ordering repairs.
                    let Some(goal) = self.unarmed_service_approach(ui, ti) else {
                        return false;
                    };
                    service_moves.push((id, goal));
                    true
                }
                BuildingUse::Service => self.service_goal(ui, ti).is_some(),
                _ => {
                    self.adjacent_to_capture_target(ui, ti)
                        || self.capture_approach_cell(ui, ti).is_some()
                }
            };
            if !open {
                return false;
            }
        }

        self.cancel_boarding(batch);
        self.cancel_capture(batch);
        self.cancel_garrison(batch);
        self.cancel_entry(batch);

        let mut training_contact = false;
        let mut service_moves = service_moves.into_iter().peekable();
        for &id in batch {
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            let Some(ti) = self.index_of(target) else {
                break;
            };
            self.leave_stance(ui);
            self.clear_maneuver(ui);
            self.agents[ui].retaliate = false;
            self.agents[ui].path_outside = !playable;
            self.agents[ui].outside_source = super::MoveSource::Automatic;
            self.agents[ui].engineer_target = None;
            self.agents[ui].garrison_target = None;

            if kind == BuildingUse::Armory {
                if training_contact {
                    self.park_facility_entrant(ui, ti);
                    continue;
                }
                training_contact = true;
            }
            if let Some((_, (x, y))) = service_moves.next_if(|&(unit, _)| unit == id) {
                self.agents[ui].order = Order::Move { x, y };
                continue;
            }
            let mut pending = PendingEnter {
                unit: id,
                building: target,
                kind,
                side,
                player,
                service_houses: None,
                next_service: None,
                landed: None,
            };
            if kind == BuildingUse::Service {
                if self.units[ui].hp >= self.unit_max_hp(ui) {
                    self.agents[ui].order = Order::Idle;
                    continue;
                }
                if player {
                    pending.service_houses = self.service_agreement(ui, ti);
                }
                self.entries.pending.push(pending);
                self.dispatch_service(ui, ti, self.entries.pending.len() - 1);
            } else if kind == BuildingUse::TankBunker {
                let (x, y) = self.bunker_goal(ui, ti);
                self.entries.pending.push(pending);
                self.agents[ui].order = Order::Move { x, y };
            } else if kind == BuildingUse::Grinder && self.agents[ui].motion.scale != 0 {
                if !self.start_facility_ingress(ui, ti) {
                    continue;
                }
                self.entries.pending.push(pending);
            } else if kind.queued_ingress() && self.is_walking_infantry(ui) {
                self.dispatch_absorber(ui, ti, pending);
            } else if self.adjacent_to_capture_target(ui, ti) {
                self.agents[ui].order = Order::Idle;
                if kind.single_bed() && self.hospital_waiting(target, self.entries.pending.len()) {
                    self.entries.pending.push(pending);
                    continue;
                }
                // Resolve immediately when already at the door.
                if !self.apply_enter_arrival(ui, ti, kind) {
                    continue;
                }
            } else if let Some((x, y)) = self.capture_approach_cell(ui, ti) {
                self.agents[ui].order = Order::Move { x, y };
                self.entries.pending.push(pending);
            }
        }
        true
    }

    fn start_facility_ingress(&mut self, ui: usize, ti: usize) -> bool {
        // The foundation is the destination throughout the mission. A separate
        // perimeter order would split the route and force an extra turn.
        let (x, y) = self.entry_goal(ti);
        self.clear_maneuver(ui);
        self.agents[ui].facility_ingress = Some(self.units[ti].id);
        self.begin_ingress(ui);
        self.agents[ui].order = Order::Move { x, y };
        true
    }

    fn valid_entry_contact(&self, pending: PendingEnter, ui: usize, ti: usize) -> bool {
        self.units[ui].hp > 0
            && self.entry_authorized(ui, pending.kind, pending.side, pending.player)
            && self.facility_structure_ok(ti, pending.kind)
            && (self.entry_host_authorized(ti, pending.kind, pending.side, pending.player)
                || (pending.kind == BuildingUse::Garrison && self.units[ti].side == SIDE_NEUTRAL))
            && self.facility_unit_ok(ui, ti, pending.kind, Some(&pending))
    }

    /// Both the mission timer and the path across the foundation must use
    /// the live reservation, including the house that issued the order.
    pub(super) fn reserved_ingress(&self, ui: usize, target: u32) -> Option<usize> {
        let ti = self.index_of(target)?;
        let pending = self
            .entries
            .pending
            .iter()
            .find(|entry| entry.unit == self.units[ui].id && entry.building == target)?;
        self.valid_entry_contact(*pending, ui, ti).then_some(ti)
    }

    pub(super) fn missed_contact_visit(&self, id: u32) -> bool {
        !self.entries.displaced.is_empty() && self.entries.displaced.binary_search(&id).is_ok()
    }

    fn move_into_visited_slot(&mut self, id: u32) {
        let Some(peer) = self.index_of(id) else {
            return;
        };
        self.entries.displaced.push(id);
        let a = &mut self.agents[peer];
        if a.move_cooldown != 0 && a.motion.walk.is_some() {
            a.motion.walk_arrival = a.motion.walk_arrival.saturating_add(1);
        }
    }

    /// Finishing the last walking stride can remove its owner. The next
    /// object then occupies the slot just visited, so its clocks and motion
    /// resume on the following visit. Pending seats alone never stop a peer.
    pub(super) fn visit_contact_clocks(&mut self) -> bool {
        self.tick_cargo_cooldowns();
        self.entries.displaced.clear();
        let arriving = self.finish_leading_contact();
        let boarding = self.order_bank.next_activation != 0 && self.has_boarding_contact();
        if self.order_bank.next_activation == 0
            || !boarding
                && !self.entries.pending.iter().any(|p| {
                    p.kind.queued_ingress()
                        && self.index_of(p.unit).is_some_and(|ui| {
                            self.agents[ui].facility_ingress == Some(p.building)
                                && self.agents[ui].move_cooldown == 1
                                && self
                                    .index_of(p.building)
                                    .is_some_and(|ti| self.on_shelter_footprint(ui, ti))
                        })
                })
        {
            // A timer gives us its immediate successor directly. No visit
            // list or sort is needed when no ingress changes the roster.
            if let Some(id) = arriving {
                self.move_into_visited_slot(id);
            }
            return false;
        }
        let mut active = self.take_active_visits();
        let mut cursor = active.iter();
        while let Some(&(_, id)) = cursor.next() {
            if arriving == Some(id) {
                self.move_into_visited_slot(id);
                continue;
            }
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            let boarding_stride = boarding && self.agents[ui].move_cooldown == 1;
            self.tick_agent_clock(ui);
            if boarding_stride && self.finish_boarding_contact(ui) {
                if let Some(&(_, next)) = cursor.next() {
                    self.move_into_visited_slot(next);
                }
                continue;
            }
            let Some(target) = self.agents[ui].facility_ingress else {
                continue;
            };
            if self.agents[ui].move_cooldown != 0 || self.chrono_frozen(ui) {
                continue;
            }
            let Some(ti) = self.index_of(target) else {
                continue;
            };
            if !self.on_shelter_footprint(ui, ti) {
                continue;
            }
            let Some(i) = self
                .entries
                .pending
                .iter()
                .position(|p| p.unit == id && p.building == target)
            else {
                continue;
            };
            let pending = self.entries.pending[i];
            if !pending.kind.queued_ingress()
                || !self.valid_entry_contact(pending, ui, ti)
                || !self.visit_ingress(ui)
            {
                continue;
            }
            if self.finish_facility_ingress(i, ui, ti)
                && let Some(&(_, next)) = cursor.next()
            {
                self.move_into_visited_slot(next);
            }
        }
        active.clear();
        self.order_bank.visit_order = active;
        self.entries.displaced.sort_unstable();
        true
    }

    fn finish_facility_ingress(&mut self, i: usize, ui: usize, ti: usize) -> bool {
        self.agents[ui].order = Order::Idle;
        self.agents[ui].facility_ingress = None;
        self.agents[ui].ingress_visit = 0;
        let pending = self.release_entry(i);
        self.apply_enter_arrival(ui, ti, pending.kind)
    }

    fn tick_pending_enters(&mut self, debit: &mut super::DebitRepair<'_>) {
        let mut i = 0;
        while i < self.entries.pending.len() {
            let pending = self.entries.pending[i];
            let Some(ui) = self.index_of(pending.unit) else {
                self.release_entry(i);
                continue;
            };
            let Some(ti) = self.index_of(pending.building) else {
                self.clear_pending_at(i);
                continue;
            };
            if !self.valid_entry_contact(pending, ui, ti) {
                self.clear_pending_at(i);
                continue;
            }
            if self.missed_contact_visit(pending.unit) {
                i += 1;
                continue;
            }
            if pending.kind == BuildingUse::Service {
                self.tick_service(ui, ti, i, debit);
                i += 1;
                continue;
            }
            if pending.kind.queued_ingress()
                && self.is_walking_infantry(ui)
                && self.agents[ui].facility_ingress.is_none()
            {
                // A seat reservation alone does not admit a walker onto the
                // foundation. Finish the reserved stride before changing orders.
                if self.agents[ui].move_cooldown == 0
                    && (!pending.kind.single_bed() || self.cargo_count(pending.building) == 0)
                    && !self.entries.pending[..i]
                        .iter()
                        .any(|p| p.building == pending.building)
                    && !self.start_facility_ingress(ui, ti)
                {
                    self.clear_pending_at(i);
                } else {
                    i += 1;
                }
                continue;
            }
            if self.agents[ui].facility_ingress == Some(pending.building) {
                if !self.on_shelter_footprint(ui, ti) {
                    i += 1;
                    continue;
                }
                self.agents[ui].order = Order::Idle;
                if self.agents[ui].move_cooldown != 0 {
                    i += 1;
                    continue;
                }
                self.finish_facility_ingress(i, ui, ti);
                continue;
            }
            if pending.kind == BuildingUse::TankBunker {
                if !self.tick_berth(ui, ti, i) {
                    i += 1;
                    continue;
                }
            } else if !self.adjacent_to_capture_target(ui, ti) {
                self.ensure_occupancy();
                if self.capture_move_still_valid(ui, ti) {
                    i = i.saturating_add(1);
                    continue;
                }
                if let Some((x, y)) = self.capture_approach_cell(ui, ti) {
                    match self.agents[ui].order {
                        Order::Move { x: ox, y: oy } if ox == x && oy == y => {}
                        _ => {
                            self.agents[ui].order = Order::Move { x, y };
                            self.agents[ui].retaliate = false;
                        }
                    }
                    i = i.saturating_add(1);
                } else {
                    self.clear_pending_at(i);
                }
                continue;
            }
            if pending.kind.single_bed() && self.hospital_waiting(pending.building, i) {
                self.agents[ui].order = Order::Idle;
                i += 1;
                continue;
            }
            // Keep a parked vehicle's physical track until the walls have lowered.
            if pending.kind == BuildingUse::TankBunker {
                self.entries.pending[i].landed = None;
            }
            // Arrive: remove pending first so capacity math excludes this seat.
            self.release_entry(i);
            if !self.apply_enter_arrival(ui, ti, pending.kind)
                && pending.kind == BuildingUse::TankBunker
            {
                self.clear_berth_track(pending.unit);
            }
            // Roster may have shrunk (grind / embark); do not advance i.
        }
    }

    /// Both scripted and ordered arrivals settle once, before the actor is culled.
    pub(super) fn recycle_entrant(&mut self, ui: usize, ti: usize, grinding: bool) -> bool {
        let unit_id = self.units[ui].id;
        let building_id = self.units[ti].id;
        let side = self.units[ui].side;
        let mut refund = self.roster_recycling_value(ui);
        self.cancel_boarding(&[unit_id]);
        self.cancel_capture(&[unit_id]);
        self.cancel_garrison(&[unit_id]);
        let Some(ui) = self.index_of(unit_id) else {
            return false;
        };
        self.agents[ui].order = Order::Idle;
        self.agents[ui].retaliate = false;
        self.agents[ui].maneuver = Maneuver::None;
        self.agents[ui].path_outside = false;
        self.detach_scenario_control(&[unit_id]);
        self.record_campaign_event(super::CampaignEvent::Enter {
            target: building_id,
            actor: unit_id,
        });
        if self.units[ui].kind == KIND_TANK {
            refund = refund
                .saturating_add(self.recycle_cargo(unit_id))
                .saturating_add(self.release_recycled_host(unit_id));
        }
        self.occ_clear_unit_cells(ui);
        self.units[ui].hp = 0;
        if side == SIDE_PLAYER && refund > 0 {
            self.grant(refund);
        }
        self.record_campaign_event(super::CampaignEvent::Consumed { id: unit_id });
        if grinding && let Some(quarters) = self.agents[ti].quarters.as_mut() {
            quarters.facility_start = Some(self.tick);
        }
        self.facility_cues.push(super::FacilityCue::Recycled {
            tick: self.tick,
            building: building_id,
            actor: unit_id,
            source: self.agents[ui].catalog_index,
            side,
            x: self.units[ui].x,
            y: self.units[ui].y,
            grinding,
        });
        self.push_building_pulse(BuildingPulse::Recycled {
            actor: unit_id,
            side,
            refund,
            grinding,
        });
        true
    }

    /// Apply door arrival. `ui`/`ti` must be live indices. Returns false when rejected.
    fn hospital_waiting(&self, building: u32, prior: usize) -> bool {
        self.cargo_count(building) != 0
            || self.entries.pending[..prior]
                .iter()
                .any(|p| p.building == building)
    }

    fn apply_enter_arrival(&mut self, ui: usize, ti: usize, kind: BuildingUse) -> bool {
        let unit_id = self.units[ui].id;
        let building_id = self.units[ti].id;
        match kind {
            BuildingUse::Grinder => {
                let grinding = self.agents[ti]
                    .quarters
                    .as_ref()
                    .is_some_and(|q| q.grinding);
                self.recycle_entrant(ui, ti, grinding)
            }
            BuildingUse::TankBunker
            | BuildingUse::BioReactor
            | BuildingUse::Hospital
            | BuildingUse::Armory => {
                let size = self.entry_cost(ui, kind);
                let capacity = self.facility_capacity(ti, kind);
                let occupied = self.transport_occupied_size(building_id);
                if occupied.saturating_add(u32::from(size)) > capacity {
                    return false;
                }
                self.cancel_capture(&[unit_id]);
                self.cancel_garrison(&[unit_id]);
                let Some(ui) = self.index_of(unit_id) else {
                    return false;
                };
                self.agents[ui].path_outside = false;
                if kind == BuildingUse::TankBunker {
                    self.agents[ui].order = Order::Idle;
                    self.agents[ui].retaliate = false;
                    for (i, peer) in [(ui, building_id), (ti, unit_id)] {
                        if let Some(q) = self.agents[i].quarters.as_mut() {
                            q.raising_with = None;
                            q.berth_partner = Some(peer);
                        }
                    }
                    self.record_campaign_event(super::CampaignEvent::Enter {
                        target: building_id,
                        actor: unit_id,
                    });
                    self.emit_visual(
                        ti,
                        super::CombatVisualKind::BunkerWalls {
                            raised: true,
                            vehicle: unit_id,
                        },
                    );
                    return true;
                }
                if kind.single_bed() {
                    let training = kind == BuildingUse::Armory;
                    let Some(q) = self.agents[ti].quarters.as_mut() else {
                        return false;
                    };
                    let mut ticks = q.course_ticks.max(1);
                    if training {
                        if q.courses_used >= q.armory.unwrap_or(0) {
                            return false;
                        }
                        q.courses_used += 1;
                    } else {
                        let period = self.abilities.globals.repair.i_repair_period;
                        ticks = ticks.saturating_add(u32::from(period.saturating_sub(1)));
                    }
                    let ready_at = self.tick.saturating_add(ticks);
                    self.entries.hospital.push(HospitalJob {
                        building: building_id,
                        patient: unit_id,
                        ready_at,
                        training,
                        healed: false,
                    });
                }
                if kind == BuildingUse::BioReactor {
                    self.restore_reactor_passenger(unit_id);
                }
                self.embark_at(ui, size, building_id, true);
                true
            }
            BuildingUse::Garrison | BuildingUse::BattleBunker | BuildingUse::Service => false,
        }
    }

    /// Front and rear candidates alternate across the width before
    /// probing the side walls. A friendly infantry spot can share the exit.
    fn hospital_exit(&self, ti: usize, patient: u32) -> Option<((i32, i32), (i32, i32))> {
        let host = self.units[ti];
        let (w, h) = self.structure_size(host.id).unwrap_or((1, 1));
        let (x, y) = (-1..=w)
            .flat_map(|x| [(x, h), (x, -1)])
            .chain((0..h).flat_map(|y| [(w, y), (-1, y)]))
            .map(|(dx, dy)| (host.x + dx, host.y + dy))
            .find(|&(x, y)| {
                self.cell_playable(x, y)
                    && self.terrain_passable(x, y, MOBILITY_LAND)
                    && self
                        .cell_index(x, y)
                        .is_some_and(|cell| self.walk_cell_open(cell, false, patient, host.side))
            })?;
        let door = (
            x.clamp(host.x, host.x + w - 1),
            y.clamp(host.y, host.y + h - 1),
        );
        Some(((x, y), door))
    }

    fn tick_hospital_jobs(&mut self) {
        let mut i = 0;
        while i < self.entries.hospital.len() {
            let mut job = self.entries.hospital[i];
            if self.tick < job.ready_at {
                i = i.saturating_add(1);
                continue;
            }
            // Patient must still be limbo cargo of this hospital.
            if !self.carrier_holds(job.building, job.patient) {
                self.entries.hospital.remove(i);
                continue;
            }
            let Some(ti) = self.index_of(job.building) else {
                self.entries.hospital.remove(i);
                continue;
            };
            if self.units[ti].hp <= 0
                || !self.agents[ti].quarters.as_ref().is_some_and(|q| {
                    if job.training {
                        q.armory.is_some()
                    } else {
                        q.hospital
                    }
                })
            {
                self.entries.hospital.remove(i);
                continue;
            }
            if !job.training && !job.healed {
                let repair = self.abilities.globals.repair;
                job.healed = self.treat_carried_patient(job.patient, repair.i_repair_step);
                if !job.healed {
                    job.ready_at = self
                        .tick
                        .saturating_add(u32::from(repair.i_repair_period.max(1)));
                    self.entries.hospital[i] = job;
                    i += 1;
                    continue;
                }
                self.entries.hospital[i] = job;
                self.push_building_pulse(BuildingPulse::Healed {
                    building: job.building,
                    actor: job.patient,
                });
            }
            self.ensure_occupancy();
            let exit = if job.training {
                let (x, y) = self.entry_goal(ti);
                self.infantry_sub_free_at(x, y).then_some(((x, y), (x, y)))
            } else {
                self.hospital_exit(ti, job.patient)
            };
            let Some(((x, y), door)) = exit else {
                // Exit blocked — keep the healed patient queued (do not destroy).
                i = i.saturating_add(1);
                continue;
            };
            // Graduates stand at the center of the building. An occupied
            // center still goes through the normal free-spot lookup.
            let spot = job.training.then_some(0);
            if !self.exit_passenger_at(job.building, x, y, spot) {
                i = i.saturating_add(1);
                continue;
            }
            if job.training {
                // Passenger restoration puts the ability row back on the roster,
                // where the rank change can also switch weapons and passives.
                self.graduate_infantry(job.patient);
            } else {
                self.face_exiting_infantry(job.patient, x - door.0, y - door.1);
                if let Some(ui) = self.index_of(job.patient)
                    && self.is_walking_infantry(ui)
                {
                    self.agents[ui].move_cooldown = self.walk_from_door(ui, door);
                }
            }
            self.entries.hospital.remove(i);
        }
    }

    fn exit_building_cargo(&mut self, carrier: u32) -> bool {
        if let Some(ti) = self.index_of(carrier)
            && let Some(unit) = self.agents[ti]
                .quarters
                .as_ref()
                .filter(|q| q.bunker)
                .and_then(|q| q.berth_partner)
        {
            self.ensure_occupancy();
            return self.request_departure(ti, unit);
        }
        if let Some(ti) = self.index_of(carrier)
            && self.agents[ti]
                .quarters
                .as_ref()
                .is_some_and(|q| q.infantry_absorb)
        {
            return self.begin_absorber_exit(ti);
        }
        if self.is_shelter(carrier) {
            return self.release_sold_garrison(carrier);
        }
        if self.passengers_of(carrier).next().is_some() {
            self.ensure_occupancy();
            while self.passengers_of(carrier).next().is_some() {
                let Some(ti) = self.index_of(carrier) else {
                    break;
                };
                let (bx, by, w, h) = match self.footprint(carrier) {
                    Some(fp) => (self.units[ti].x, self.units[ti].y, fp.w.max(1), fp.h.max(1)),
                    None => (self.units[ti].x, self.units[ti].y, 1, 1),
                };
                let Some((x, y)) = self.first_entry_perimeter_free(bx, by, w, h, MOBILITY_LAND)
                else {
                    break;
                };
                if !self.exit_passenger(carrier, x, y) {
                    break;
                }
            }
            self.entries.hospital.retain(|j| j.building != carrier);
            return true;
        }
        false
    }

    fn first_entry_perimeter_free(
        &self,
        bx: i32,
        by: i32,
        w: i32,
        h: i32,
        mode: u8,
    ) -> Option<(i32, i32)> {
        let x0 = bx.saturating_sub(1);
        let y0 = by.saturating_sub(1);
        let x1 = bx.saturating_add(w);
        let y1 = by.saturating_add(h);
        let mut y = y0;
        while y <= y1 {
            let mut x = x0;
            while x <= x1 {
                if entry_dist_to_rect(x, y, bx, by, w, h) == 1
                    && self.terrain_passable(x, y, mode)
                    && self
                        .cell_index(x, y)
                        .is_some_and(|i| self.layer_mark(i, mode) == 0)
                {
                    // Same-layer only so ground exits may land under an air occupant.
                    return Some((x, y));
                }
                x = x.saturating_add(1);
            }
            y = y.saturating_add(1);
        }
        None
    }

    fn clear_pending_at(&mut self, index: usize) {
        let pending = self.release_entry(index);
        if let Some(ui) = self.index_of(pending.unit) {
            self.agents[ui].order = Order::Idle;
            self.agents[ui].retaliate = false;
            self.agents[ui].path_outside = false;
            self.clear_maneuver(ui);
        }
    }

    fn prune_entry_state(&mut self) {
        // Drop hospital jobs whose building or patient vanished.
        let mut w = 0usize;
        let n = self.entries.hospital.len();
        for i in 0..n {
            let j = self.entries.hospital[i];
            let building_ok = self
                .index_of(j.building)
                .is_some_and(|ti| self.units[ti].hp > 0);
            let patient_ok = self.carrier_holds(j.building, j.patient);
            if building_ok && patient_ok {
                self.entries.hospital[w] = j;
                w = w.saturating_add(1);
            }
        }
        self.entries.hospital.truncate(w);
    }
}

fn entry_dist_to_rect(px: i32, py: i32, bx: i32, by: i32, w: i32, h: i32) -> i32 {
    let x2 = bx.saturating_add(w).saturating_sub(1);
    let y2 = by.saturating_add(h).saturating_sub(1);
    let cx = if px < bx {
        bx
    } else if px > x2 {
        x2
    } else {
        px
    };
    let cy = if py < by {
        by
    } else if py > y2 {
        y2
    } else {
        py
    };
    let dx = (px - cx).abs();
    let dy = (py - cy).abs();
    dx.max(dy)
}

#[cfg(test)]
mod tests;
