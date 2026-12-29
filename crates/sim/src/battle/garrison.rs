//! Building garrison: approach edge, walk into footprint, embark into cargo,
//! evacuate, occupy-fire rotation.
//! Parent owns `Agent::{quarters,garrison_target}`, tick / fire wiring, and SIDE_NEUTRAL.
//! Approach Move targets the near perimeter; scaled movers then step onto
//! the target footprint (ignoring only that shelter) before embark. Unbound
//! (`motion.scale == 0`) keeps the legacy adjacent-embark contract.
//! [`Battle::garrison_display_cell`] exposes the shelter interior for UI order lines.
//! Reuses engineer footprint BFS and transport cargo; no transport-internal access.
//!
//! Both voluntary and emergency exits reserve infantry slots around one
//! threshold. All available occupants start a stride together.

mod door;

use alloc::boxed::Box;
use alloc::vec::Vec;

use super::{
    Ballistics, Battle, KIND_BASE, KIND_INFANTRY, MOBILITY_FLY, MOBILITY_LAND, Order, SIDE_ALLY,
    SIDE_ENEMY, SIDE_NEUTRAL, SIDE_PLAYER, UnitSpec, WeaponSpec, chebyshev, maneuvers::Maneuver,
};

/// First arrival or last departure. Preserve the owning house before a
/// civilian building reverts and the position before an infantryman embarks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GarrisonCue {
    pub tick: u32,
    pub building: u32,
    pub side: u8,
    pub entering: bool,
    pub x: i32,
    pub y: i32,
}

/// Snapshot the entrant's position before consumption removes its unit row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FacilityCue {
    Garrison(GarrisonCue),
    Recycled {
        tick: u32,
        building: u32,
        actor: u32,
        source: Option<u16>,
        side: u8,
        x: i32,
        y: i32,
        grinding: bool,
    },
    /// An engineer brought a building back to full strength.
    Repaired {
        building: u32,
        side: u8,
        x: i32,
        y: i32,
    },
    /// A service pad started on a vehicle, or applied its last step.
    Serviced {
        tick: u32,
        building: u32,
        side: u8,
        x: i32,
        y: i32,
        finished: bool,
    },
}

impl Battle {
    pub fn facility_cues(&self) -> &[FacilityCue] {
        &self.facility_cues
    }

    pub fn clear_facility_cues(&mut self) {
        self.settled_facilities = 0;
        self.facility_cues.clear();
    }

    pub fn drain_garrison_cues(&mut self) -> impl Iterator<Item = GarrisonCue> + '_ {
        self.settled_facilities = 0;
        self.facility_cues.drain(..).filter_map(|cue| match cue {
            FacilityCue::Garrison(garrison) => Some(garrison),
            FacilityCue::Recycled { .. }
            | FacilityCue::Repaired { .. }
            | FacilityCue::Serviced { .. } => None,
        })
    }
}

/// Sentinel: shelter has not recorded a claim-side yet.
const CLAIM_UNSET: u8 = 0xFF;

/// Per-techno garrison / facility / occupier profile bound via [`Battle::configure_quarters`].
///
/// Capacity>0 marks a shelter. Zero-capacity rows still carry facility admission
/// flags (hospital, grinding, bunker, absorb, repairable, spyable) and unit-side
/// marks (occupier, infiltrate, bunkerable, refund).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Quarters {
    pub capacity: u8,
    pub can_fire: bool,
    /// Use the building's own weapon slot for occupied fire reports.
    pub building_reports: bool,
    /// Current physical seat and the count used by the shared reload clock.
    pub firing_port: u8,
    pub firing_count: u8,
    pub occupy_rof_1000: u32,
    /// Length of a building's animated pre-fire sequence, in simulation steps.
    pub delayed_fire: u16,
    pub red_percent: u8,
    pub occupier: bool,
    pub weapon: Option<WeaponSpec>,
    pub ballistics: Ballistics,
    /// `TechLevel=-1` map shelter: auto-evac at ConditionRed; empty → civilian.
    pub map_garrison: bool,
    /// Side recorded when an empty shelter was first claimed (`CLAIM_UNSET` if none).
    pub claim_side: u8,
    /// Mission house bound to the building at that moment, with its side.
    pub claim_house: Option<(u32, u8)>,
    /// Earliest tick for a pending evacuation, including blocked-door retries.
    pub evac_at: Option<u32>,
    /// A pending sale closes the door independently of construction policy.
    pub sale_pending: bool,
    /// Building can be repaired by an engineer or the paid repair tool.
    pub repairable: bool,
    /// ClickRepairable further restricts only the paid repair tool.
    pub click_repairable: bool,
    /// Building has an UndeploysInto link to a vehicle type.
    pub undeploys_to_vehicle: bool,
    /// This facility both gathers and receives ore, unlike a plain refinery.
    pub gathering_destination: bool,
    /// Explicit CanC4=no, independent of visibility and immunity.
    pub resists_demolition: bool,
    /// Engineers restore a nearby broken span instead of healing this building.
    pub bridge_repair_hut: bool,
    /// An idle vehicle must leave the footprint of a newly restored high span.
    pub too_big_to_fit_under_bridge: bool,
    /// Building accepts spy infiltrate (`Spyable=yes`).
    pub spyable: bool,
    /// Infantry hospital enter / heal (`Hospital=yes`).
    pub hospital: bool,
    /// Number of courses this building can issue over its lifetime.
    pub armory: Option<u32>,
    /// Courses consumed on physical entry, independent of passenger capacity.
    pub courses_used: u32,
    pub course_ticks: u32,
    /// Grinder / recycle plant (`Grinding=yes`).
    pub grinding: bool,
    /// Start tick of the recycling, wall lift or wall retraction animation.
    pub facility_start: Option<u32>,
    /// When the building can observe the last unload for its active layer.
    pub empty_layer_at: Option<u32>,
    /// Cloning vat recycle of infantry (`Cloning=yes`).
    pub cloning: bool,
    /// Tank bunker building (`Bunker=yes`).
    pub bunker: bool,
    /// The installed vehicle and its building stay on the active roster.
    pub berth_partner: Option<u32>,
    /// Presentation partner during the wall lift. No combat or order privileges yet.
    pub raising_with: Option<u32>,
    /// Bio reactor / absorb building accepts infantry (`InfantryAbsorb=yes`).
    pub infantry_absorb: bool,
    /// Absorb building accepts vehicles (`UnitAbsorb=yes`).
    pub unit_absorb: bool,
    /// Spy infantry (`Infiltrate=yes`).
    pub infiltrate: bool,
    /// Vehicle may enter a tank bunker (`Bunkerable=yes`).
    pub bunkerable: bool,
    /// Recycle refund credits for this unit (caller-bound sell value).
    pub refund: u32,
}

impl Default for Quarters {
    fn default() -> Self {
        Self {
            capacity: 0,
            can_fire: false,
            building_reports: false,
            firing_port: 0,
            firing_count: 0,
            occupy_rof_1000: 1000,
            delayed_fire: 0,
            red_percent: 0,
            occupier: false,
            weapon: None,
            ballistics: Ballistics::default(),
            map_garrison: false,
            claim_side: CLAIM_UNSET,
            claim_house: None,
            evac_at: None,
            sale_pending: false,
            repairable: false,
            click_repairable: true,
            undeploys_to_vehicle: false,
            gathering_destination: false,
            resists_demolition: false,
            bridge_repair_hut: false,
            too_big_to_fit_under_bridge: false,
            spyable: false,
            hospital: false,
            armory: None,
            courses_used: 0,
            course_ticks: 1,
            grinding: false,
            facility_start: None,
            empty_layer_at: None,
            cloning: false,
            bunker: false,
            berth_partner: None,
            raising_with: None,
            infantry_absorb: false,
            unit_absorb: false,
            infiltrate: false,
            bunkerable: false,
            refund: 0,
        }
    }
}

impl Battle {
    /// Bind quarters on a living unit. Always succeeds for a living id (defaults ok).
    /// Preserves in-progress [`Quarters::claim_side`] / [`Quarters::evac_at`] across rebinds.
    pub fn configure_quarters(&mut self, id: u32, mut quarters: Quarters) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        if let Some(old) = self.agents[i].quarters.as_ref() {
            if old.armory.is_some() && quarters.armory.is_some() {
                quarters.courses_used = old.courses_used;
            }
            if old.infantry_absorb == quarters.infantry_absorb {
                quarters.empty_layer_at = old.empty_layer_at;
            }
            if old.grinding == quarters.grinding
                && old.bunker == quarters.bunker
                && old.infantry_absorb == quarters.infantry_absorb
            {
                quarters.facility_start = old.facility_start;
                quarters.berth_partner = old.berth_partner;
                quarters.raising_with = old.raising_with;
            }
            if old.capacity == quarters.capacity && old.can_fire == quarters.can_fire {
                quarters.firing_port = old.firing_port;
                quarters.firing_count = old.firing_count;
            }
            if old.claim_side != CLAIM_UNSET {
                quarters.claim_side = old.claim_side;
                quarters.claim_house = old.claim_house;
            }
            quarters.sale_pending = old.sale_pending;
            if old.evac_at.is_some() {
                quarters.evac_at = old.evac_at;
            }
        }
        if self.units[i].kind == KIND_BASE
            && self.agents[i].quarters.as_ref().is_some_and(|q| q.cloning) != quarters.cloning
        {
            if quarters.cloning {
                self.entries.cloning_sites.push(id);
            } else {
                self.entries.cloning_sites.retain(|&site| site != id);
            }
        }
        if let Some(slot) = self.agents[i].quarters.as_mut() {
            **slot = quarters;
        } else {
            self.agents[i].quarters = Some(Box::new(quarters));
        }
        true
    }

    /// Production visits only registered sites. An exit can append infantry
    /// without invalidating the site cursor or borrowing the roster.
    pub fn next_cloning_site(&self, side: u8, cursor: &mut usize) -> Option<super::Unit> {
        while let Some(&id) = self.entries.cloning_sites.get(*cursor) {
            *cursor += 1;
            let Some(i) = self.index_of(id) else { continue };
            let u = self.units[i];
            if u.hp > 0
                && u.side == side
                && u.kind == KIND_BASE
                && self.agents[i].quarters.as_ref().is_some_and(|q| q.cloning)
            {
                return Some(u);
            }
        }
        None
    }

    /// Read-only quarters snapshot for a living unit (facility / shelter marks).
    pub fn quarters(&self, id: u32) -> Option<Quarters> {
        let i = self.index_of(id)?;
        if self.units[i].hp <= 0 {
            return None;
        }
        self.agents
            .get(i)
            .and_then(|a| a.quarters.as_ref().map(|q| **q))
    }

    /// Read-only admission: shelter / capacity / first-occupant / control (no pathing).
    ///
    /// Path reachability still gates [`Self::garrison`] via engineer BFS scratch.
    pub fn can_garrison(&self, ids: &[u32], target: u32) -> bool {
        self.garrison_admission(ids, target).is_some()
    }

    /// Order living player occupier infantry into a neutral / player shelter.
    /// Whole-batch validation (capacity includes cargo + reservations); no partial mutate.
    pub fn garrison(&mut self, ids: &[u32], target: u32) -> bool {
        let Some(batch) = self.garrison_admission(ids, target) else {
            return false;
        };
        self.commit_garrison_batch(&batch, target, false)
    }

    /// Read-only structural admission for campaign script enter (action 64).
    ///
    /// Allows any combatant side. Does **not** relax [`Self::can_garrison`] /
    /// [`Self::garrison`] player authorization. House / passive ownership is
    /// checked by the script layer via `owner_by_unit` before issuing.
    pub fn script_garrison_ok(&self, id: u32, target: u32) -> bool {
        self.script_garrison_admission(id, target).is_some()
    }

    /// Campaign script: order one living occupier into a shelter (walk-in, no teleport).
    ///
    /// Non-player sides may enter when structural admission passes. Player
    /// [`Self::garrison`] / [`Self::can_garrison`] stay player-gated.
    pub fn script_garrison(&mut self, id: u32, target: u32) -> bool {
        if !self.campaign || self.winner.is_some() {
            return false;
        }
        let Some(uid) = self.script_garrison_admission(id, target) else {
            return false;
        };
        self.commit_garrison_batch(&[uid], target, true)
    }

    /// Pending garrison approach target for `id`, if any.
    pub fn garrison_target_of(&self, id: u32) -> Option<u32> {
        self.index_of(id)
            .and_then(|i| self.agents.get(i))
            .and_then(|a| a.garrison_target)
    }

    /// Display aim for a pending player garrison approach: shelter interior center.
    ///
    /// Actual [`Order::Move`] may still point at a perimeter cell
    /// during approach, or at the interior during scaled Move-Inside. Embark
    /// waits until the unit stands on the target footprint (scaled) or, when
    /// motion is unbound, still fires from any adjacent edge. UI overlays should
    /// use this cell so multi-unit lines converge on the visible building
    /// interior instead of edge scatter. Returns `None` when ended, non-player,
    /// dead, no pending approach, or the shelter is missing / dead.
    pub fn garrison_display_cell(&self, id: u32) -> Option<(i32, i32)> {
        if self.winner.is_some() {
            return None;
        }
        let ui = self.index_of(id)?;
        if !self.player_controls_at(ui) {
            return None;
        }
        let target = self.agents.get(ui)?.garrison_target?;
        let ti = self.index_of(target)?;
        if self.units[ti].hp <= 0 || !self.is_shelter_unit(ti) {
            return None;
        }
        Some(self.shelter_center_cell(ti))
    }

    pub fn drain_shelter_exits(&mut self) -> impl Iterator<Item = (u32, i32, i32)> + '_ {
        self.transport.exits.drain(..)
    }

    /// A player command can release the entire garrison on the command tick.
    pub fn begin_shelter_exit(&mut self, id: u32) -> bool {
        if !self.evacuate(id) {
            return false;
        }
        if let Some(i) = self.index_of(id)
            && self.agents[i].quarters.as_ref().and_then(|q| q.evac_at) == Some(self.tick)
        {
            self.release_garrison(id, false);
        }
        true
    }

    /// Schedule an evacuation. Only occupants without a legal exit must wait.
    pub fn evacuate(&mut self, id: u32) -> bool {
        if self.winner.is_some() {
            return false;
        }
        let Some(ti) = self.index_of(id) else {
            return false;
        };
        if !self.is_shelter_unit(ti) || !self.player_controls_at(ti) {
            return false;
        }
        if self.shelter_cargo_count(id) == 0 {
            return false;
        }
        self.arm_door_evacuate(ti);
        true
    }

    /// Scripted arm of normal door evacuate by id. Campaign only; no-op when ended.
    ///
    /// Same evacuation path as player evacuate. Only living shelters with cargo are
    /// armed; vehicle transports are ignored. Ids are sorted and deduped.
    pub fn scenario_evict(&mut self, ids: &[u32]) -> Vec<u32> {
        if !self.campaign || self.winner.is_some() || ids.is_empty() {
            return Vec::new();
        }
        self.order_ids.clear();
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            if self.units[i].hp <= 0 || !self.is_shelter_unit(i) {
                continue;
            }
            if self.shelter_cargo_count(id) == 0 {
                continue;
            }
            self.order_ids.push(id);
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        let batch = core::mem::take(&mut self.order_ids);
        let mut out = Vec::with_capacity(batch.len());
        for &id in &batch {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            if self.units[i].hp <= 0 || !self.is_shelter_unit(i) {
                continue;
            }
            if self.shelter_cargo_count(id) == 0 {
                continue;
            }
            self.arm_door_evacuate(i);
            out.push(id);
        }
        out
    }

    /// Occupation of a civilian site transfers control but never makes it an asset.
    /// A faction fortification remains the owner's property even while occupied.
    pub fn is_temporary_garrison(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.temporary_garrison_at(i))
    }

    pub(super) fn temporary_garrison_at(&self, i: usize) -> bool {
        self.agents[i]
            .quarters
            .as_deref()
            .is_some_and(|q| q.capacity > 0 && (q.map_garrison || q.claim_side == SIDE_NEUTRAL))
    }

    pub fn set_garrison_sale_pending(&mut self, id: u32, pending: bool) {
        if let Some(i) = self.index_of(id)
            && let Some(q) = self.agents[i].quarters.as_deref_mut()
        {
            q.sale_pending = pending;
        }
    }

    fn garrison_sale_pending(&self, i: usize) -> bool {
        self.agents[i]
            .quarters
            .as_deref()
            .is_some_and(|q| q.sale_pending)
    }

    /// Sale releases everyone from a common door, including a lone occupant.
    /// Keep the exit armed if no legal step is available on the first visit.
    pub(super) fn release_sold_garrison(&mut self, carrier: u32) -> bool {
        let Some(i) = self.index_of(carrier) else {
            return false;
        };
        if !self.is_shelter_unit(i) || self.shelter_cargo_count(carrier) == 0 {
            return false;
        }
        self.arm_door_evacuate(i);
        self.release_garrison(carrier, true);
        true
    }

    /// Whether `id` is a living capacity>0 base with quarters (neutral or occupied).
    pub fn is_shelter(&self, id: u32) -> bool {
        match self.index_of(id) {
            Some(i) => self.is_shelter_unit(i),
            None => false,
        }
    }

    /// Script-issued approaches can belong to a non-player house. Infantry of
    /// the computer walks up to a full building and turns away at the door.
    pub(super) fn pending_shelter(&self, ui: usize, target: u32) -> Option<usize> {
        let ti = self.index_of(target)?;
        let side = self.units[ui].side;
        let capacity = u32::from(self.agents[ti].quarters.as_ref()?.capacity);
        (self.script_occupant_ok(ui)
            && self.shelter_structure_ok(ti)
            && self.shelter_owner_permits(ti, ui)
            && self.shelter_accepts_side(target, side)
            && (self.computer_controlled(ui) || self.shelter_cargo_count(target) < capacity))
            .then_some(ti)
    }

    /// Walking destinations are claimed at stride start; passengers only
    /// transfer into cargo on landing. Count these claims from the building's
    /// local spots so interruption, death and retargeting release them without
    /// a separate reservation table. Distant approaches have no priority.
    pub(super) fn wait_for_shelter_seat(&self, ui: usize, target: u32) -> bool {
        let Some(ti) = self.index_of(target) else {
            return true;
        };
        if !self.adjacent_to_capture_target(ui, ti) || self.on_shelter_footprint(ui, ti) {
            return false;
        }
        if self.pending_shelter(ui, target).is_none() {
            return true;
        }
        !self.shelter_seat_free(ui, ti)
    }

    fn shelter_full(&self, ti: usize) -> bool {
        self.agents[ti]
            .quarters
            .as_ref()
            .is_none_or(|q| self.shelter_cargo_count(self.units[ti].id) >= u32::from(q.capacity))
    }

    fn shelter_seat_free(&self, ui: usize, ti: usize) -> bool {
        let Some(quarters) = self.agents[ti].quarters.as_ref() else {
            return false;
        };
        let shelter = self.units[ti];
        let capacity = u32::from(quarters.capacity);
        let mut taken = self.shelter_cargo_count(shelter.id);
        if taken >= capacity {
            return false;
        }
        let (x, y, w, h) = self.shelter_footprint(ti);
        for cy in y..y + h {
            for cx in x..x + w {
                let Some(spots) = self.occ_subs.sub_slots(cx, cy) else {
                    continue;
                };
                for &id in spots.slots() {
                    if id == 0 {
                        continue;
                    }
                    let Some(other) = self.index_of(id) else {
                        continue;
                    };
                    let entrant = self.units[other];
                    if other == ui
                        || entrant.hp <= 0
                        || (entrant.x, entrant.y) != (cx, cy)
                        || self.agents[other].garrison_target != Some(shelter.id)
                    {
                        continue;
                    }
                    taken += 1;
                    if taken >= capacity || entrant.side != self.units[ui].side {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Approach / embark pending garrison orders; auto-evacuate TechLevel=-1 at/below red.
    pub(super) fn tick_garrisons(&mut self) {
        let mut ui = 0;
        while ui < self.units.len() {
            let Some(target) = self.agents[ui].garrison_target else {
                ui += 1;
                continue;
            };
            let Some(ti) = self.pending_shelter(ui, target) else {
                self.clear_garrison_at(ui);
                ui += 1;
                continue;
            };
            let occ_side = self.units[ui].side;
            let inside = self.on_shelter_footprint(ui, ti);
            if !inside && !self.adjacent_to_capture_target(ui, ti) {
                self.ensure_occupancy();
                if self.capture_move_still_valid(ui, ti) {
                    ui += 1;
                    continue;
                }
                if let Some((x, y)) = self.ingress_approach_cell(ui, ti) {
                    match self.agents[ui].order {
                        Order::Move { x: ox, y: oy } if ox == x && oy == y => {}
                        _ => {
                            self.agents[ui].order = Order::Move { x, y };
                            self.agents[ui].retaliate = false;
                        }
                    }
                } else {
                    self.clear_garrison_at(ui);
                }
                ui += 1;
                continue;
            }
            if self.shelter_full(ti) {
                self.step_off_building(ui, ti);
                ui += 1;
                continue;
            }
            if !inside && self.building_uses_ingress(ui) {
                // Adjacent with bound motion: finish edge stride, then walk inside.
                let (cx, cy) = self.entry_goal(ti);
                match self.agents[ui].order {
                    Order::Move { x: ox, y: oy } if ox == cx && oy == cy => {}
                    _ => {
                        self.agents[ui].order = Order::Move { x: cx, y: cy };
                        self.agents[ui].retaliate = false;
                    }
                }
                ui += 1;
                continue;
            }
            // Scaled ingress: stay visible through the landing stride before embark.
            if inside && self.building_uses_ingress(ui) && self.agents[ui].move_cooldown > 0 {
                self.agents[ui].order = Order::Idle;
                ui += 1;
                continue;
            }
            // An unscaled arrival must not take a seat already claimed
            // by a walker on its final stride.
            if !inside && !self.shelter_seat_free(ui, ti) {
                ui += 1;
                continue;
            }
            // Inside footprint (stride done), or unbound adjacent embark (scale==0).
            let was_empty = self.shelter_cargo_count(target) == 0;
            let prior_side = self.units[ti].side;
            // Houses can place units and buildings on different sides. Moving
            // into a building of one's own house transfers nothing.
            let transfers = !self.same_owner(ui, ti);
            // Real garrison embark (not Full preload) — Enter once per occupant.
            let arriving = self.units[ui];
            let guest_house = self.controlling_house(ui);
            self.embark_at(ui, 1, target, true);
            // Roster shrank at `ui`; re-resolve building by id.
            if let Some(bi) = self.index_of(target) {
                if was_empty {
                    let prior_house = self.agents[bi].house;
                    if let Some(q) = self.agents[bi].quarters.as_mut()
                        && q.claim_side == CLAIM_UNSET
                    {
                        q.claim_side = prior_side;
                        q.claim_house = prior_house;
                    }
                    if transfers {
                        self.transfer_owner(bi, occ_side, guest_house.map(|slot| (slot, occ_side)));
                        self.lapse_errands(target);
                    }
                    self.facility_cues.push(FacilityCue::Garrison(GarrisonCue {
                        tick: self.tick,
                        building: target,
                        side: occ_side,
                        entering: true,
                        x: arriving.x,
                        y: arriving.y,
                    }));
                    // Permanent house flip only — same-owner first claim is silent.
                    if transfers {
                        self.set_auto_repair(target, false);
                        self.record_campaign_event(super::CampaignEvent::OwnerChanged {
                            id: target,
                        });
                    }
                }
                self.apply_occupy_fire(bi);
            }
            // Do not advance `ui`: next unit slid into this slot.
        }

        // TechLevel=-1 only: urgent auto-evac at/below ConditionRed.
        for i in 0..self.units.len() {
            if !self.is_shelter_unit(i) {
                continue;
            }
            let Some(q) = self.agents[i].quarters.as_ref().filter(|q| q.map_garrison) else {
                continue;
            };
            let id = self.units[i].id;
            // An empty city site can start under a military house or be
            // reassigned by a trigger. Reconcile it before the next team
            // search, without replacing the identity of an occupied site.
            if let Some(slot) = self.diplomacy.civilian_house
                && q.claim_side == CLAIM_UNSET
                && self.controlling_house(i) != Some(slot)
                && !self.is_controlled(id)
                // Full preloads have no prior claim.
                && !self.passengers().any(|(carrier, _)| carrier == id)
            {
                self.transfer_owner(i, SIDE_NEUTRAL, Some((slot, SIDE_NEUTRAL)));
                self.set_auto_repair(id, false);
                self.record_campaign_event(super::CampaignEvent::OwnerChanged { id });
            } else if self.at_or_below_red(i) && self.shelter_cargo_count(id) > 0 {
                self.arm_door_evacuate(i);
            }
        }

        // Processes a damaged shelter and any outstanding order just once.
        self.tick_door_evacuations();
    }

    /// Clear `garrison_target` for the listed unit ids.
    pub(super) fn cancel_garrison(&mut self, ids: &[u32]) {
        if ids.is_empty() {
            return;
        }
        for &id in ids {
            if let Some(ui) = self.index_of(id)
                && self.agents[ui].garrison_target.is_some()
            {
                self.clear_garrison_at(ui);
            }
        }
    }

    /// Advance only a successful release. Keeping the physical cargo stable
    /// preserves seat identity, exit order and firing positions across volleys.
    pub(super) fn rotate_garrison(&mut self, ui: usize) {
        if ui >= self.units.len() {
            return;
        }
        if !self.is_shelter_unit(ui) {
            return;
        }
        if !self.agents[ui]
            .quarters
            .as_ref()
            .is_some_and(|q| q.can_fire)
        {
            return;
        }
        let Some(q) = self.agents[ui].quarters.as_mut() else {
            return;
        };
        if q.firing_count == 0 {
            return;
        }
        q.firing_port = (q.firing_port + 1) % q.firing_count;
        let seat = q.firing_port;
        self.bind_firing_port(ui, seat);
    }

    fn clear_garrison_at(&mut self, ui: usize) {
        if ui >= self.agents.len() {
            return;
        }
        let target = self.agents[ui].garrison_target.take();
        self.agents[ui].ingress_visit = 0;
        self.agents[ui].order = Order::Idle;
        self.agents[ui].retaliate = false;
        self.clear_maneuver(ui);
        // Interrupt mid Move-Inside: eject off the footprint so building / ring
        // occupancy is not left polluted by a cancelled entrant.
        if let Some(tid) = target
            && let Some(ti) = self.index_of(tid)
            && self.on_shelter_footprint(ui, ti)
        {
            self.eject_ingress_to_door(ui, ti);
        }
    }

    /// Bound motion (`scale > 0`) uses Move-Inside before embark.
    #[inline]
    pub(super) fn building_uses_ingress(&self, ui: usize) -> bool {
        self.ingress_target(ui).is_some()
    }

    fn ingress_target(&self, ui: usize) -> Option<u32> {
        let a = self.agents.get(ui)?;
        if a.motion.scale == 0 {
            return None;
        }
        a.garrison_target
            .or(a.engineer_target)
            .or(a.facility_ingress)
            .or_else(|| {
                let Order::Attack { target } = a.order else {
                    return None;
                };
                (self.demolition_delay(ui).is_some()
                    && self.is_walking_infantry(ui)
                    && self.index_of(target).is_some_and(|ti| self.c4_pair(ui, ti)))
                .then_some(target)
            })
    }

    /// True when unit cell lies on the shelter's reserved footprint (or 1×1 anchor).
    #[inline]
    pub(super) fn on_shelter_footprint(&self, ui: usize, ti: usize) -> bool {
        if ui >= self.units.len() || ti >= self.units.len() {
            return false;
        }
        let (bx, by, w, h) = self.shelter_footprint(ti);
        let u = self.units[ui];
        u.x >= bx && u.y >= by && u.x < bx.saturating_add(w) && u.y < by.saturating_add(h)
    }

    #[inline]
    pub(super) fn cell_on_shelter(&self, ti: usize, x: i32, y: i32) -> bool {
        if ti >= self.units.len() {
            return false;
        }
        let (bx, by, w, h) = self.shelter_footprint(ti);
        x >= bx && y >= by && x < bx.saturating_add(w) && y < by.saturating_add(h)
    }

    /// Soft-stack preserve: mark belongs to this unit's garrison target building.
    #[inline]
    pub(super) fn building_ingress_covers_mark(&self, ui: usize, mark: u32) -> bool {
        if mark == 0 {
            return false;
        }
        let Some(target) = self.ingress_target(ui) else {
            return false;
        };
        let oi = (mark as usize).saturating_sub(1);
        self.units
            .get(oi)
            .is_some_and(|u| u.id == target && u.kind == KIND_BASE)
    }

    /// One ingress step toward the interior, ignoring only the target shelter.
    /// Other buildings and units still block. Used from [`Battle::resolve_movement`].
    pub(super) fn building_ingress_step(&self, ui: usize) -> Option<(i32, i32)> {
        let target = self.ingress_target(ui)?;
        let ti = self.index_of(target)?;
        let goal = match self.agents[ui].order {
            Order::Move { x, y } if !self.on_shelter_footprint(ui, ti) => (x, y),
            Order::Attack { target: id } if id == target => self.entry_goal(ti),
            _ => return None,
        };
        self.step_toward_interior(ui, ti, goal)
    }

    /// Allow a stride onto or across only the destination's foundation.
    pub(super) fn step_toward_interior(
        &self,
        ui: usize,
        ti: usize,
        (gx, gy): (i32, i32),
    ) -> Option<(i32, i32)> {
        if !self.cell_on_shelter(ti, gx, gy) || !self.adjacent_to_capture_target(ui, ti) {
            return None;
        }
        let ux = self.units[ui].x;
        let uy = self.units[ui].y;
        if ux == gx && uy == gy {
            return None;
        }
        let uid = self.units[ui].id;
        let mode = self.agents[ui].mobility;
        let cur = (
            chebyshev(ux, uy, gx, gy),
            (gx - ux).abs().saturating_add((gy - uy).abs()),
        );
        let mut best: Option<((i32, i32), (i32, i32))> = None;
        // 8-neighbour: matches scaled foot routing once at the door.
        const DIRS: [(i32, i32); 8] = [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ];
        for (dx, dy) in DIRS {
            let nx = ux.saturating_add(dx);
            let ny = uy.saturating_add(dy);
            if !self.terrain_passable(nx, ny, mode) {
                continue;
            }
            if !self.building_ingress_cell_ok(ti, nx, ny, uid, mode) {
                continue;
            }
            let key = (
                chebyshev(nx, ny, gx, gy),
                (gx - nx).abs().saturating_add((gy - ny).abs()),
            );
            if key >= cur {
                continue;
            }
            let better = match best {
                None => true,
                Some((bk, (bx, by))) => key < bk || (key == bk && (ny, nx) < (by, bx)),
            };
            if better {
                best = Some((key, (nx, ny)));
            }
        }
        best.map(|(_, p)| p)
    }

    fn building_ingress_cell_ok(&self, ti: usize, x: i32, y: i32, uid: u32, mode: u8) -> bool {
        let Some(c) = self.cell_index(x, y) else {
            return false;
        };
        let shelter_id = self.units[ti].id;
        if self.cell_on_shelter(ti, x, y) {
            let occ = self.layer_mark(c, mode);
            if occ == 0 {
                return true;
            }
            let oi = (occ as usize).saturating_sub(1);
            if oi >= self.units.len() {
                return false;
            }
            let id = self.units[oi].id;
            // Only self or the target shelter — never other buildings / peers.
            return id == uid || id == shelter_id;
        }
        // Off-footprint: ordinary passability (other buildings stay sealed).
        let occ = self.layer_mark(c, mode);
        if occ == 0 {
            return true;
        }
        let oi = (occ as usize).saturating_sub(1);
        oi < self.units.len() && self.units[oi].id == uid
    }

    /// Snap a cancelled / cleared entrant from the footprint onto the shared door.
    pub(super) fn eject_ingress_to_door(&mut self, ui: usize, ti: usize) {
        let (bx, by, w, h) = self.shelter_footprint(ti);
        let Some((dx, dy)) = door::shelter_door(self, bx, by, w, h) else {
            return;
        };
        if self.units[ui].x == dx && self.units[ui].y == dy {
            return;
        }
        let uid = self.units[ui].id;
        let mode = self.agents[ui].mobility;
        let mark = (ui as u32).saturating_add(1);
        let ox = self.units[ui].x;
        let oy = self.units[ui].y;
        let infantry = self.units[ui].kind == KIND_INFANTRY;
        if infantry {
            self.infantry_release_at(uid, ox, oy);
        }
        if let Some(f) = self.cell_index(ox, oy) {
            self.occ_vacate_ground(f, mode, mark);
        }
        // Prefer the shared door; if occupied by a non-infantry peer, stay put
        // after vacating (building mark restored via occ_covered).
        let door_ok = self.cell_index(dx, dy).is_some_and(|c| {
            let occ = self.layer_mark(c, mode);
            occ == 0 || occ == mark || self.mark_is_living_infantry(occ)
        });
        if !door_ok {
            // Restore onto a free ring cell if the door is sealed.
            if let Some((rx, ry)) = self.capture_approach_cell(ui, ti) {
                self.units[ui].x = rx;
                self.units[ui].y = ry;
            } else {
                self.units[ui].x = dx;
                self.units[ui].y = dy;
            }
        } else {
            self.units[ui].x = dx;
            self.units[ui].y = dy;
        }
        let nx = self.units[ui].x;
        let ny = self.units[ui].y;
        if let Some(t) = self.cell_index(nx, ny) {
            let cur = self.layer_mark(t, mode);
            if cur != 0 && cur != mark && self.mark_is_living_infantry(cur) {
                self.occ_covered.entry(t).or_insert(cur);
            }
            self.set_layer_mark(t, mode, mark);
        }
        if infantry {
            let _ = self.infantry_claim_at(uid, nx, ny, None);
        }
    }

    /// Check actual seats once per selection. A directed group may send
    /// more occupants than there are seats. The first arrivals take them.
    pub(super) fn shelter_open(&self, ti: usize) -> bool {
        let target = self.units[ti].id;
        self.shelter_structure_ok(ti)
            && self.player_shelter_owner(ti)
            && self.agents[ti]
                .quarters
                .as_ref()
                .is_some_and(|q| self.shelter_cargo_count(target) < u32::from(q.capacity))
    }

    pub(super) fn approach_shelter(&mut self, id: u32, target: u32) -> bool {
        self.commit_garrison_batch(&[id], target, false)
    }

    /// Shared static admission for [`Self::can_garrison`] / [`Self::garrison`].
    /// Returns sorted unique applicant ids when the whole batch is legal.
    pub(super) fn garrison_admission(&self, ids: &[u32], target: u32) -> Option<Vec<u32>> {
        if self.winner.is_some() || ids.is_empty() {
            return None;
        }
        let ti = self.index_of(target)?;
        if !self.shelter_structure_ok(ti) {
            return None;
        }
        // Player path: only neutral / player shelters (same as prior side gate).
        if !self.player_shelter_owner(ti) {
            return None;
        }
        let capacity = match self.agents[ti].quarters.as_ref() {
            Some(q) if q.capacity > 0 => u32::from(q.capacity),
            _ => return None,
        };

        let mut batch = Vec::with_capacity(ids.len());
        for &id in ids {
            batch.push(id);
        }
        batch.sort_unstable();
        batch.dedup();
        if batch.is_empty() {
            return None;
        }

        let cargo = self.shelter_cargo_count(target);
        let reserved = self.shelter_reserved_excluding(target, &batch);
        let need = batch.len() as u32;
        if cargo.saturating_add(reserved).saturating_add(need) > capacity {
            return None;
        }

        for &id in &batch {
            let ui = self.index_of(id)?;
            // Player authorization — not relaxed for script paths.
            if !self.garrison_occupant_ok(ui, ti) {
                return None;
            }
        }
        Some(batch)
    }

    /// Single-unit script admission for any combatant house.
    pub(super) fn script_garrison_admission(&self, id: u32, target: u32) -> Option<u32> {
        let free = self.script_seats_free(id, target)?;
        (self.shelter_reserved_excluding(target, &[id]) < free).then_some(id)
    }

    /// Whether a team may send this infantryman inside: into a civilian building
    /// or one of its own house, while a seat is free. Who comes too late finds
    /// out at the door.
    pub fn script_shelter_open(&self, id: u32, target: u32) -> bool {
        self.script_seats_free(id, target).is_some()
    }

    /// Send a member of a team inside. One that is already on its way walks on.
    pub fn script_enter_shelter(&mut self, id: u32, target: u32) -> bool {
        self.garrison_target_of(id) == Some(target)
            || (self.script_shelter_open(id, target)
                && self.commit_garrison_batch(&[id], target, true))
    }

    /// Seats without an occupant, for an infantryman that may take one. Those
    /// on their way do not count.
    fn script_seats_free(&self, id: u32, target: u32) -> Option<u32> {
        if self.winner.is_some() {
            return None;
        }
        let ti = self.index_of(target)?;
        if !self.shelter_structure_ok(ti) {
            return None;
        }
        let capacity = match self.agents[ti].quarters.as_ref() {
            Some(q) if q.capacity > 0 => u32::from(q.capacity),
            _ => return None,
        };
        let ui = self.index_of(id)?;
        if !self.script_occupant_ok(ui) {
            return None;
        }
        let occ_side = self.units[ui].side;
        if !self.shelter_owner_permits(ti, ui) {
            return None;
        }
        if !self.shelter_accepts_side(target, occ_side) {
            return None;
        }
        capacity
            .checked_sub(self.shelter_cargo_count(target))
            .filter(|&free| free > 0)
    }

    /// Commit approach / adjacent idle for a pre-validated batch (stable id order).
    pub(super) fn commit_garrison_batch(
        &mut self,
        batch: &[u32],
        target: u32,
        path_outside: bool,
    ) -> bool {
        self.ensure_occupancy();
        for &id in batch {
            let Some(ui) = self.index_of(id) else {
                return false;
            };
            let Some(ti) = self.index_of(target) else {
                return false;
            };
            if !self.adjacent_to_capture_target(ui, ti)
                && self.ingress_approach_cell(ui, ti).is_none()
            {
                return false;
            }
        }

        self.cancel_boarding(batch);
        self.cancel_capture(batch);
        self.cancel_entry(batch);
        for &id in batch {
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            let Some(ti) = self.index_of(target) else {
                break;
            };
            self.leave_stance(ui);
            self.clear_maneuver(ui);
            self.agents[ui].garrison_target = Some(target);
            self.begin_ingress(ui);
            self.agents[ui].retaliate = false;
            // Script approaches may leave the playable mask; player garrison does not.
            self.agents[ui].path_outside = path_outside;
            self.agents[ui].outside_source = super::MoveSource::Automatic;
            if self.on_shelter_footprint(ui, ti) {
                // Already inside: idle until tick embarks (same tick if called mid-frame).
                self.agents[ui].order = Order::Idle;
            } else if self.adjacent_to_capture_target(ui, ti) {
                if self.building_uses_ingress(ui) {
                    let (cx, cy) = self.entry_goal(ti);
                    self.agents[ui].order = Order::Move { x: cx, y: cy };
                } else {
                    // Unbound: idle; tick embarks on the adjacent edge.
                    self.agents[ui].order = Order::Idle;
                }
            } else if let Some((x, y)) = self.ingress_approach_cell(ui, ti) {
                self.agents[ui].order = Order::Move { x, y };
            } else {
                self.clear_garrison_at(ui);
            }
        }
        true
    }

    pub(super) fn is_shelter_unit(&self, ui: usize) -> bool {
        if ui >= self.units.len() {
            return false;
        }
        let u = self.units[ui];
        if u.hp <= 0 || u.kind != KIND_BASE {
            return false;
        }
        self.agents[ui]
            .quarters
            .as_ref()
            .is_some_and(|q| q.capacity > 0)
    }

    /// Shelter structure gates shared by player, script, and arrival recheck.
    ///
    /// Sales close the door in every profile. Strict admission also requires
    /// completed construction and a playable footprint centre.
    fn shelter_structure_ok(&self, ti: usize) -> bool {
        if !self.is_shelter_unit(ti) {
            return false;
        }
        if self.at_or_below_red(ti) {
            return false;
        }
        if self.is_controlled(self.units[ti].id) || self.garrison_sale_pending(ti) {
            return false;
        }
        if self.strict_garrison {
            if self.building_up(ti) {
                return false;
            }
            let (cx, cy) = self.shelter_center_cell(ti);
            if !self.cell_playable(cx, cy) {
                return false;
            }
        }
        true
    }

    /// Footprint center cell: `anchor + floor(size/2 - 0.5)` = `(w-1)/2`, `(h-1)/2`.
    /// No reserved footprint → building anchor.
    fn shelter_center_cell(&self, ti: usize) -> (i32, i32) {
        let b = self.units[ti];
        match self.footprint(b.id) {
            Some(fp) => {
                let ox = fp.w.saturating_sub(1) / 2;
                let oy = fp.h.saturating_sub(1) / 2;
                (b.x.saturating_add(ox), b.y.saturating_add(oy))
            }
            None => (b.x, b.y),
        }
    }

    /// The owner can change while a team approaches. Check the live house
    /// on each admission, including the final stride into the building.
    fn shelter_owner_permits(&self, ti: usize, ui: usize) -> bool {
        self.same_owner(ui, ti) || self.passive_owner(ti)
    }

    fn player_shelter_owner(&self, ti: usize) -> bool {
        self.player_controls_at(ti) || self.passive_owner(ti)
    }

    /// First living passenger side for `carrier`, if any.
    fn shelter_first_side(&self, carrier: u32) -> Option<u8> {
        self.passengers()
            .find(|(c, u)| *c == carrier && u.hp > 0)
            .map(|(_, u)| u.side)
    }

    /// Empty shelter accepts any legal owner; occupied requires matching first occupant.
    fn shelter_accepts_side(&self, carrier: u32, side: u8) -> bool {
        match self.shelter_first_side(carrier) {
            Some(first) => first == side,
            None => true,
        }
    }

    /// Player-only occupant gate for [`Self::can_garrison`] / [`Self::garrison`].
    pub(super) fn garrison_occupant_ok(&self, ui: usize, ti: usize) -> bool {
        self.player_controls_at(ui)
            && self.script_occupant_ok(ui)
            && self.shelter_owner_permits(ti, ui)
            && self.shelter_accepts_side(self.units[ti].id, self.units[ui].side)
    }

    /// Occupier infantry of any combatant side (shared by script issue + tick).
    fn script_occupant_ok(&self, ui: usize) -> bool {
        if ui >= self.units.len() {
            return false;
        }
        let u = self.units[ui];
        if !matches!(u.side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY) && !self.ai_team_active(u.side) {
            return false;
        }
        if u.hp <= 0 || u.kind != KIND_INFANTRY {
            return false;
        }
        if self.agents[ui].mobility == MOBILITY_FLY || self.agents[ui].motion.bridge_fall != 0 {
            return false;
        }
        if !self.agents[ui]
            .quarters
            .as_ref()
            .is_some_and(|q| q.occupier)
        {
            return false;
        }
        if self.engaged_in_control(u.id) {
            return false;
        }
        if self.is_carried(u.id) {
            return false;
        }
        true
    }

    pub(super) fn at_or_below_red(&self, ui: usize) -> bool {
        let red = match self.agents[ui].quarters.as_ref() {
            Some(q) => q.red_percent,
            None => return false,
        };
        let hp = self.units[ui].hp;
        let max = self.unit_max_hp(ui);
        if max <= 0 {
            return hp <= 0;
        }
        i64::from(hp).saturating_mul(100) <= i64::from(max).saturating_mul(i64::from(red))
    }

    pub(super) fn shelter_cargo_count(&self, carrier: u32) -> u32 {
        let mut n = 0u32;
        for (c, _) in self.passengers() {
            if c == carrier {
                n = n.saturating_add(1);
            }
        }
        n
    }

    fn shelter_reserved_excluding(&self, target: u32, skip: &[u32]) -> u32 {
        let mut n = 0u32;
        for i in 0..self.agents.len() {
            if self.agents[i].garrison_target != Some(target) {
                continue;
            }
            let id = self.units[i].id;
            if skip.binary_search(&id).is_ok() {
                continue;
            }
            n = n.saturating_add(1);
        }
        n
    }

    fn shelter_footprint(&self, ti: usize) -> (i32, i32, i32, i32) {
        let b = self.units[ti];
        match self.footprint(b.id) {
            Some(fp) => (b.x, b.y, fp.w.max(1), fp.h.max(1)),
            None => (b.x, b.y, 1, 1),
        }
    }

    fn arm_door_evacuate(&mut self, ti: usize) {
        if let Some(q) = self.agents[ti].quarters.as_mut()
            && q.evac_at.is_none()
        {
            q.evac_at = Some(self.tick);
        }
    }

    /// A blocked exit remains armed until ground space becomes available.
    fn tick_door_evacuations(&mut self) {
        self.order_ids.clear();
        for i in 0..self.units.len() {
            if !self.is_shelter_unit(i) {
                continue;
            }
            let Some(ready) = self.agents[i].quarters.as_ref().and_then(|q| q.evac_at) else {
                continue;
            };
            let id = self.units[i].id;
            if self.shelter_cargo_count(id) == 0 {
                // Clear the latch and restore the owner even if cargo vanished.
                self.order_ids.push(id);
                continue;
            }
            if self.tick < ready {
                continue;
            }
            self.order_ids.push(id);
        }
        let batch = core::mem::take(&mut self.order_ids);
        for &id in &batch {
            let Some(ti) = self.index_of(id) else {
                continue;
            };
            if self.shelter_cargo_count(id) == 0 {
                self.finish_empty_shelter(ti);
                continue;
            }
            self.release_garrison(
                id,
                self.garrison_sale_pending(ti) || self.at_or_below_red(ti),
            );
        }
        self.order_ids = batch;
        self.order_ids.clear();
    }

    fn release_garrison(&mut self, carrier: u32, urgent: bool) {
        let Some(ti) = self.index_of(carrier) else {
            return;
        };
        self.walk_out_garrison(carrier, self.shelter_footprint(ti), urgent);
        // Restoring a passenger inserts it in id order, invalidating ti.
        if let Some(ti) = self.index_of(carrier) {
            if self.shelter_cargo_count(carrier) == 0 {
                self.finish_empty_shelter(ti);
            } else if let Some(q) = self.agents[ti].quarters.as_mut() {
                q.evac_at = Some(self.tick.saturating_add(1));
            }
        }
    }

    /// Destruction can remove the building before the cargo pass. The same
    /// threshold and walk apply, without restoring a destroyed site's owner.
    pub(super) fn walk_out_garrison(
        &mut self,
        carrier: u32,
        (bx, by, w, h): (i32, i32, i32, i32),
        urgent: bool,
    ) {
        self.ensure_occupancy();
        let exit = if urgent {
            door::first_free_ring(self, bx, by, w, h, MOBILITY_LAND)
        } else {
            door::shelter_door(self, bx, by, w, h)
                .filter(|&(x, y)| door::door_clear(self, x, y, MOBILITY_LAND))
        };
        let Some((dx, dy)) = exit else { return };
        let cargo = self.shelter_cargo_count(carrier);
        // Even one walking soldier starts at the threshold and clears it.
        // Unbound single-passenger scripts use the door as their final cell.
        let stride = urgent
            || cargo > 1
            || self
                .transport
                .firing_occupant(carrier, 0)
                .is_some_and(|slot| self.transport.rider_combat(slot).1.motion.scale > 0);
        let Some(from) = self.cell_index(dx, dy) else {
            return;
        };
        for _ in 0..cargo {
            let Some((rider, agent)) = self.next_passenger(carrier) else {
                break;
            };
            let pid = rider.id;
            let mover = self.exiting_walker(rider, agent);
            // The door is an origin, not a one-unit queue. Each stride claims
            // its destination immediately, just like ordinary infantry movement.
            let mut landing = None;
            if stride {
                let start = self.scenario_rng.range(0..=7) as usize;
                for step in 0..8 {
                    let (ox, oy) = super::infantry_scatter::scatter_delta(start, step);
                    let (x, y) = (dx + ox, dy + oy);
                    let Some(to) = self.cell_index(x, y) else {
                        continue;
                    };
                    if door::dist_to_rect(x, y, bx, by, w, h) == 0
                        || !self.cell_playable(x, y)
                        || !self.terrain_passable(x, y, MOBILITY_LAND)
                        || self.ground_edge_arrive(from, to, false, &mover) != Some(false)
                        || self.rad_level_at(x, y) > self.rad_level_at(dx, dy)
                    {
                        continue;
                    }
                    if self.infantry_sub_free_at(x, y) {
                        landing = Some((x, y));
                        break;
                    }
                }
            }
            let (x, y) = landing.unwrap_or((dx, dy));
            let crowded = landing.is_none() && !self.infantry_sub_free_at(x, y);
            if crowded && !urgent {
                break;
            }
            if !self.exit_passenger(carrier, x, y) {
                break;
            }
            // A surrounded threshold can hold the entire emergency party.
            // Keep the five normal reservations exclusive. Additional men
            // stand at centre until a spot opens or they move away.
            if crowded {
                self.set_unit_sub_cell(pid, 0);
                self.door_crowds.entry(from).or_default().push(pid);
            }
            let origin = if landing.is_some() || urgent {
                (dx, dy)
            } else {
                (dx.clamp(bx, bx + w - 1), dy.clamp(by, by + h - 1))
            };
            self.face_exiting_infantry(pid, x - origin.0, y - origin.1);
            self.transport.exits.push((pid, origin.0, origin.1));
            if let Some(ui) = self.index_of(pid) {
                self.agents[ui].move_cooldown = if self.is_walking_infantry(ui) {
                    self.walk_from_door(ui, origin)
                } else if self.agents[ui].motion.scale > 0 {
                    self.start_stride_clock(ui, x != origin.0 && y != origin.1)
                } else {
                    0
                };
            }
        }
    }

    /// A mover or casualty frees only its own claim. Each released spot goes
    /// to one survivor already at the same door, never to a remote walker.
    pub(super) fn leave_crowded_door(&mut self, id: u32, x: i32, y: i32) {
        let Some(cell) = self.cell_index(x, y) else {
            return;
        };
        let Some(waiting) = self.door_crowds.get_mut(&cell) else {
            return;
        };
        if let Some(at) = waiting.iter().position(|&other| other == id) {
            waiting.remove(at);
        } else if self.infantry_sub_free_at(x, y) {
            while let Some(&next) = self.door_crowds[&cell].last() {
                let living = self.index_of(next).is_some_and(|i| {
                    let u = self.units[i];
                    u.hp > 0 && (u.x, u.y) == (x, y)
                });
                if living && self.infantry_claim_at(next, x, y, None).is_none() {
                    break;
                }
                self.door_crowds.get_mut(&cell).unwrap().pop();
                if living {
                    break;
                }
            }
        }
        if self.door_crowds[&cell].is_empty() {
            self.door_crowds.remove(&cell);
        }
    }

    fn finish_empty_shelter(&mut self, ti: usize) {
        let (map_garrison, claim, house) = match self.agents[ti].quarters.as_ref() {
            Some(q) => (q.map_garrison, q.claim_side, q.claim_house),
            None => (false, CLAIM_UNSET, None),
        };
        // TechLevel=-1 / civilian claim / unset (legacy missing-info) → neutral.
        // Faction bunkers restore the recorded owner and keep it.
        let revert = map_garrison || claim == SIDE_NEUTRAL || claim == CLAIM_UNSET;
        let new_side = if revert { SIDE_NEUTRAL } else { claim };
        let id = self.units[ti].id;
        let prior_side = self.units[ti].side;
        if prior_side != SIDE_NEUTRAL && claim != CLAIM_UNSET {
            self.facility_cues.push(FacilityCue::Garrison(GarrisonCue {
                tick: self.tick,
                building: id,
                side: prior_side,
                entering: false,
                x: self.units[ti].x,
                y: self.units[ti].y,
            }));
        }
        let prior_owner = self.controlling_house(ti);
        let owner = if map_garrison && let Some(slot) = self.diplomacy.civilian_house {
            Some((slot, new_side))
        } else if claim != CLAIM_UNSET {
            house
        } else {
            self.agents[ti].house
        };
        self.transfer_owner(ti, new_side, owner);
        // Last occupant left and house restored — permanent OwnerChanged only.
        if prior_side != new_side || prior_owner != self.controlling_house(ti) {
            self.set_auto_repair(id, false);
            self.record_campaign_event(super::CampaignEvent::OwnerChanged { id });
        }
        if let Some(q) = self.agents[ti].quarters.as_mut() {
            q.claim_side = CLAIM_UNSET;
            q.claim_house = None;
            q.evac_at = None;
        }
        self.agents[ti].order = Order::Idle;
        self.agents[ti].retaliate = false;
        self.agents[ti].maneuver = Maneuver::None;
        self.clear_occupy_fire(ti);
        // Drop pending approaches to this emptied building.
        let n = self.agents.len();
        let mut i = 0;
        while i < n {
            if self.agents[i].garrison_target == Some(id) {
                self.clear_garrison_at(i);
            }
            i = i.saturating_add(1);
        }
    }

    fn apply_occupy_fire(&mut self, ti: usize) {
        if !self.agents[ti]
            .quarters
            .as_ref()
            .is_some_and(|q| q.can_fire)
        {
            self.clear_occupy_fire(ti);
            return;
        }
        let count = self.shelter_cargo_count(self.units[ti].id) as u8;
        let Some(q) = self.agents[ti].quarters.as_mut() else {
            return;
        };
        q.firing_count = count;
        if q.firing_port >= count {
            q.firing_port = 0;
        }
        let seat = q.firing_port;
        self.bind_firing_port(ti, seat);
    }

    /// Exits pop the last seat. A blocked door can leave the rest of the
    /// team inside, so release their share of the reload clock immediately.
    pub(super) fn remove_firing_seat(&mut self, ti: usize) {
        let Some(q) = self.agents[ti].quarters.as_deref_mut() else {
            return;
        };
        if q.firing_count == 0 {
            return;
        }
        q.firing_count -= 1;
        if q.firing_count == 0 {
            self.clear_occupy_fire(ti);
        } else if q.firing_port >= q.firing_count {
            q.firing_port = 0;
            self.bind_firing_port(ti, 0);
        }
    }

    pub(super) fn bind_firing_port(&mut self, ti: usize, port: u8) {
        let Some((slot, mut weapon, ballistics)) = self.occupant_weapon(ti, port) else {
            self.clear_occupy_fire(ti);
            return;
        };
        if !self.agents[ti]
            .quarters
            .as_deref()
            .is_some_and(|q| q.building_reports)
        {
            let (_, _, fw, fh) = self.shelter_footprint(ti);
            let bonus = fw.min(fh) / 2;
            weapon.range_256 = weapon.range_256.saturating_add(bonus.saturating_mul(256));
        }
        let max_hp = self.unit_max_hp(ti);
        let (armor, speed) = match self.agents[ti].spec {
            Some(s) => (s.armor, s.speed),
            None => (0, 0),
        };
        // Keep the live range available to guard queries. Enable only the
        // selected slot so its projectile and sound retain their identity.
        self.agents[ti].spec = Some(UnitSpec {
            max_hp,
            targets: if slot == 0 { weapon.targets } else { 0 },
            range_256: weapon.range_256,
            damage: weapon.damage,
            rof: weapon.rof,
            speed,
            armor,
            verses: weapon.verses,
            secondary: (slot == 1).then_some(weapon),
        });
        self.agents[ti].ballistics[usize::from(slot)] = ballistics;
    }

    fn clear_occupy_fire(&mut self, ti: usize) {
        if let Some(q) = self.agents[ti].quarters.as_mut() {
            q.firing_port = 0;
            q.firing_count = 0;
        }
        if let Some(spec) = self.agents[ti].spec.as_mut() {
            spec.targets = 0;
            spec.range_256 = 0;
            spec.damage = 0;
            spec.rof = 0;
            spec.secondary = None;
        }
        self.agents[ti].ballistics = [Ballistics::default(); 2];
        self.agents[ti].scan.ordered();
        self.agents[ti].order = Order::Idle;
        self.agents[ti].retaliate = false;
    }
}

#[cfg(test)]
mod tests;
