//! Structure footprint reservation and sell/remove for kind-2 anchors.
//! Occupancy is painted into `Battle::occ` so BFS, reinforce, and placement share one grid.
//! Player mobile-base deploy/undeploy uses [`Battle::morph_unit`]; AI expand uses
//! [`Battle::deploy_ai_base`] / [`Battle::can_deploy_ai_at`]; campaign TeamType Deploy uses
//! [`Battle::script_deploy_vehicle`] (shared occupancy commit).

use crate::map::terrain::SpeedClass;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SiteUse {
    Authored,
    MapObject,
    Movement,
    Construction,
    TriggerConstruction,
}

use super::{
    Battle, KIND_BASE, KIND_TANK, MOBILITY_FLY, MOBILITY_LAND, MOBILITY_WATER, Order, SIDE_PLAYER,
    Unit,
};

/// Membership at the last update of a house's centre. An incoming building
/// joins the roster after the calculation; a transfer out has already left it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BaseRefresh {
    pub incoming: Option<u32>,
    /// A live sale or pack is counted before the object leaves the map.
    /// Preserve its centre and type across removal and id reuse.
    pub departing: Option<([i32; 3], Option<u16>)>,
    pub tick: u32,
}

impl Battle {
    /// Take the final membership change of a house in the current world
    /// transaction.
    pub fn take_base_refresh(&mut self, side: u8) -> Option<BaseRefresh> {
        let at = self.base_refreshes.iter().position(|r| r.0 == side)?;
        Some(self.base_refreshes.swap_remove(at).1)
    }

    pub(super) fn note_base_refresh(&mut self, side: u8, incoming: Option<u32>) {
        let refresh = BaseRefresh {
            incoming,
            departing: None,
            tick: self.tick,
        };
        self.set_base_refresh(side, refresh);
    }

    /// Keep one pending change per house. A later one replaces it.
    fn set_base_refresh(&mut self, side: u8, refresh: BaseRefresh) {
        match self.base_refreshes.iter_mut().find(|r| r.0 == side) {
            Some(pending) => pending.1 = refresh,
            None => self.base_refreshes.push((side, refresh)),
        }
    }

    fn before_departure(&self, ui: usize) -> BaseRefresh {
        BaseRefresh {
            incoming: None,
            departing: Some((self.object_center_256(ui), self.agents[ui].catalog_index)),
            tick: self.tick,
        }
    }

    pub(super) fn assign_side(&mut self, ui: usize, side: u8) {
        self.transfer_owner(ui, side, self.agents[ui].house);
    }

    /// Commit side and house together. A side can represent multiple houses,
    /// and an old house binding may be invalid on the receiving side.
    pub(super) fn transfer_owner(&mut self, ui: usize, side: u8, house: Option<(u32, u8)>) {
        let u = self.units[ui];
        let changed = side != u.side || self.controlling_house(ui) != self.owner_slot(side, house);
        // Initial mission bindings are not transfers. Expiry runs after the
        // new owner is visible so Hunt can keep a still-hostile Attack.
        let expire = changed && (side != u.side || self.agents[ui].house.is_some());
        let transfer = u.kind == KIND_BASE && changed;
        if transfer {
            self.dirty_grid(ui);
            // Initial placement only binds a house. Later changes of owner can
            // activate or vacate a site even within the same tactical side.
            let bound = self.agents[ui].house.is_some() || self.agents[ui].commissioned;
            if side != u.side || bound {
                if let Some(row) = self.abilities.rows.get_mut(ui) {
                    row.captured = true;
                }
                self.agents[ui].commissioned = self.is_combatant(side)
                    && !self
                        .owner_slot(side, house)
                        .is_some_and(|slot| self.passive_house(slot));
            }
        }
        if u.kind == KIND_BASE {
            // The owner decides which units may break through a structure.
            self.flow.invalidate();
            if changed {
                self.discard_marches();
            }
        }
        if u.kind == KIND_BASE && side != u.side {
            self.note_base_refresh(side, Some(u.id));
            self.note_base_refresh(u.side, None);
        }
        if side != u.side && self.agents[ui].wing_slots != 0 {
            self.wing_missions.remove(&u.id);
        }
        self.side_rows.reindex_owner(ui, u.side, side);
        self.units[ui].side = side;
        self.agents[ui].house = house;
        if transfer {
            self.dirty_grid(ui);
        }
        // Scenario and control transfers can follow the detector tick. No query
        // in the same step should see the old owner credited for this disk.
        if side != u.side {
            self.restamp_sensor_id(u.id);
        }
        if expire {
            self.recheck_target_owner(ui);
        }
    }
}

/// What a house finds on the ground it picked for a finished building.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SiteAnswer {
    Open,
    /// Only allied mobile units stand there, and they are on their way out.
    Busy,
    Shut,
}

/// Reserved multi-cell footprint for a living kind-2 unit (anchor = unit.x/y).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct StructureFootprint {
    pub id: u32,
    pub w: i32,
    pub h: i32,
    dock: DockAccess,
    pub roof_levels: u8,
}

/// Final access of a newly placed building. Its whole site must be vacant,
/// including the part on which units can subsequently travel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoundationAccess {
    Solid,
    FactoryApron,
    Refinery { apron: bool },
}

/// The unloading slot is always the center of the edge. A bib changes
/// through traffic independently of that slot and of the placement mask.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DockAccess {
    None,
    Berth,
    Apron,
}

/// Interleaved north/south then west/east cells, omitting duplicate corners.
fn launch_ring(x: i32, y: i32, r: i32) -> impl Iterator<Item = (i32, i32)> + Clone {
    let rows = (-r..=r).flat_map(move |d| [(x + d, y - r), (x + d, y + r)]);
    let sides = (1 - r..r).flat_map(move |d| [(x - r, y + d), (x + r, y + d)]);
    rows.chain(sides)
}

impl Battle {
    /// Whether a `w×h` footprint with inclusive origin `(x,y)` is free.
    /// Checks map bounds, land terrain (blocked / void / water), playable mask, units, and structures.
    pub fn can_place(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        self.can_place_ignoring(x, y, w, h, None)
    }

    /// Check live construction rules for every cell of a new land foundation.
    pub fn can_build(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        self.can_build_ignoring(x, y, w, h, None)
    }

    /// A trigger places its building on the exact waypoint. Reserve all
    /// nearby destinations before touching a unit, decoration or random stream.
    pub fn create_scenario_structure(&mut self, unit: Unit, w: i32, h: i32) -> bool {
        let Unit { id, x, y, .. } = unit;
        if !self.campaign
            || unit.kind != KIND_BASE
            || unit.hp <= 0
            || id == 0
            || !self.can_append_unit_id(id)
            || !self.rect_extent_ok(x, y, w, h)
        {
            return false;
        }
        self.ensure_occupancy();
        let mut occupants = Vec::new();
        for cy in y..y + h {
            for cx in x..x + w {
                if !self.foundation_cell(cx, cy, false, SiteUse::TriggerConstruction)
                    || self.apron_held_where(cx, cy, |_| true)
                {
                    return false;
                }
                self.visit_ground_marks(cx, cy, |ui| occupants.push(ui));
            }
        }
        // A subcell and the solid mark can refer to the same foot soldier.
        occupants.sort_unstable();
        occupants.dedup();
        let mut moves = Vec::with_capacity(occupants.len());
        for ui in occupants {
            if self.units[ui].kind == KIND_BASE || !self.unit_mobile(ui) {
                return false;
            }
            let target = self.nearby_ground_at(ui, None, self.tick, |tx, ty| {
                if ((x..x + w).contains(&tx) && (y..y + h).contains(&ty))
                    || moves.iter().any(|&(_, pos, _, _)| pos == (tx, ty))
                    || self.field_has_live_crate(tx, ty)
                {
                    return None;
                }
                self.warp_site(ui, tx, ty).map(|(_, deck)| deck)
            });
            let Some((tx, ty)) = target else {
                return false;
            };
            let Some((cell, deck)) = self.warp_site(ui, tx, ty) else {
                return false;
            };
            moves.push((ui, (tx, ty), cell, deck));
        }
        for (ui, pos, cell, deck) in moves {
            self.finish_warp(ui, pos, cell, deck, true);
        }
        for cy in y..y + h {
            for cx in x..x + w {
                if self.rubble_at(cx, cy) {
                    self.field_clear_overlay(cx, cy);
                }
            }
        }
        self.insert_arrival(unit, super::idle_agent(), None, None);
        self.commit_footprint(id, w, h, FoundationAccess::Solid);
        self.clear_foundation_marks(x, y, w, h);
        true
    }

    fn can_build_ignoring(&self, x: i32, y: i32, w: i32, h: i32, ignore: Option<u32>) -> bool {
        self.can_place_rect((x, y, w, h), ignore, false, SiteUse::Construction)
    }

    /// Probe the same foundation and ownership gate as the relocation order.
    pub fn site_can_be_cleared(&self, side: u8, x: i32, y: i32, w: i32, h: i32) -> bool {
        self.rect_extent_ok(x, y, w, h)
            && (y..y + h).all(|cy| {
                (x..x + w).all(|cx| {
                    self.placement_cell_clear(cx, cy, false, |u| {
                        u.kind == KIND_BASE || !self.allied(side, u.side)
                    })
                })
            })
    }

    /// Look at a foundation again right before a building goes up on it. Allied
    /// mobile units are told to leave, and the house can ask again later.
    pub fn ask_for_site(&mut self, side: u8, x: i32, y: i32, w: i32, h: i32) -> SiteAnswer {
        if self.can_build(x, y, w, h) {
            return SiteAnswer::Open;
        }
        if !self.site_can_be_cleared(side, x, y, w, h) {
            return SiteAnswer::Shut;
        }
        let parked: Vec<(u32, u8)> = self
            .units
            .iter()
            .zip(&self.agents)
            .filter(|(u, a)| {
                u.hp > 0
                    && a.mobility != MOBILITY_FLY
                    && (x..x + w).contains(&u.x)
                    && (y..y + h).contains(&u.y)
                    && !matches!(a.order, Order::Move { x, y } if (x, y) != (u.x, u.y))
            })
            .map(|(u, _)| (u.id, u.side))
            .collect();
        for (id, owner) in parked {
            self.clear_site_member(owner, id);
        }
        SiteAnswer::Busy
    }

    /// Whether a `w×h` water footprint with inclusive origin `(x,y)` is free.
    /// Requires explicit surfaces: every cell water and non-void, plus clear ground occupancy.
    /// Honours the playable mask when bound.
    pub fn can_place_water(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        self.can_place_water_ignoring(x, y, w, h, None)
    }

    pub(super) fn staging_area(
        &self,
        (x, y): (i32, i32),
        mode: u8,
        speed: SpeedClass,
        frame: u32,
    ) -> Option<(i32, i32)> {
        // A staging cell is the origin of an empty rectangle. Even an
        // object occupying just one infantry position prevents assembly.
        let mut probe = self.ground_mover_at(0, mode, None);
        probe.speed = speed;
        self.nearby_ground_for((x, y), &probe, None, 0, frame, |_, cx, cy| {
            (cy..cy + 3)
                .all(|ty| {
                    (cx..cx + 3).all(|tx| {
                        self.cell_index(tx, ty).is_some_and(|cell| {
                            self.cell_playable(tx, ty)
                                && self.layer_mark(cell, mode) == 0
                                && !self.apron_held_where(tx, ty, |_| true)
                                && self.terrain_object_mask(tx, ty).unwrap_or(0) == 0
                                && self.ground_cell_ok_at(cell, false, &probe)
                        })
                    })
                })
                .then_some(false)
        })
    }

    /// Script gathering needs a clear 3x3 area for the leader's locomotor.
    /// Search in rings without changing the simulation random stream.
    pub fn team_assembly_cell(&self, leader: u32, x: i32, y: i32) -> Option<(i32, i32)> {
        if !self.in_bounds(x, y) || self.width < 3 || self.height < 3 {
            return None;
        }
        let ui = self.index_of(leader)?;
        let mode = self.agents[ui].mobility;
        if self.campaign && mode != MOBILITY_FLY {
            let speed = self.ground_mover_at(leader, mode, Some(ui)).speed;
            return self.staging_area((x, y), mode, speed, self.tick.saturating_sub(1));
        }
        let open = |&(cx, cy): &(i32, i32)| {
            (cy - 1..=cy + 1).all(|ty| {
                (cx - 1..=cx + 1).all(|tx| {
                    self.cell_index(tx, ty).is_some_and(|cell| {
                        self.cell_playable(tx, ty)
                            && self.terrain_passable_at(cell, mode)
                            && self.layer_mark(cell, mode) == 0
                    })
                })
            })
        };
        if open(&(x, y)) {
            return Some((x, y));
        }
        for r in 1..self.width.max(self.height) {
            let mut options = launch_ring(x, y, r).filter(open);
            let count = options.clone().count();
            if count != 0 {
                return options.nth(self.tick.saturating_sub(1) as usize % count);
            }
        }
        None
    }

    /// Open water for a dock of a computer house, one clear cell wider than the
    /// foundation on two sides. The search goes ring by ring from `(x, y)`, and
    /// the frame selects among the first cells of the nearest ring.
    pub fn dock_site(&self, x: i32, y: i32, w: i32, h: i32) -> Option<(i32, i32)> {
        self.dock_site_where((x, y), (w, h), |_, _| true)
    }

    pub(super) fn dock_site_where(
        &self,
        (x, y): (i32, i32),
        (w, h): (i32, i32),
        eligible: impl Fn(i32, i32) -> bool,
    ) -> Option<(i32, i32)> {
        const RINGS: i32 = 32;
        const CHOICES: usize = 24;
        (0..RINGS).find_map(|radius| {
            let mut open = launch_ring(x, y, radius)
                .filter(|&(tx, ty)| self.can_place_water(tx, ty, w + 2, h + 2) && eligible(tx, ty))
                .take(CHOICES);
            let count = open.clone().count();
            (count != 0).then(|| open.nth(self.tick.saturating_sub(1) as usize % count))?
        })
    }

    /// Initial naval rendezvous is the centre of a clear five-cell-wide
    /// launch area. A preplaced yard opens before painting its own footprint.
    pub fn shipyard_rendezvous(&self, producer: u32, x: i32, y: i32) -> Option<(i32, i32)> {
        if !self.in_bounds(x, y) {
            return None;
        }
        let unpainted = (self.tick == 0).then_some(producer);
        for radius in 1..=self.width.max(self.height) {
            let mut water = launch_ring(x, y, radius)
                .filter(|&(tx, ty)| self.can_place_water_ignoring(tx, ty, 5, 5, unpainted));
            let count = water.clone().count();
            if count > 0 {
                let (tx, ty) = water.nth(self.tick.saturating_sub(1) as usize % count)?;
                return Some((tx + 2, ty + 2));
            }
        }
        None
    }

    /// A rendezvous chosen during opening can be obstructed by the time a
    /// vessel launches. Resolve it from the ship's side of the obstacle.
    pub fn shipyard_departure(&self, berth: (i32, i32), target: (i32, i32)) -> Option<(i32, i32)> {
        let (x, y) = target;
        if !self.in_bounds(x, y) || berth == target {
            return None;
        }
        let available = |&(tx, ty): &(i32, i32)| {
            self.cell_playable(tx, ty)
                && self.structure_water_terrain_ok(tx, ty)
                && !self.cell_held_by_other(tx, ty, None)
        };
        if available(&target) {
            return Some(target);
        }
        for r in 1..=self.width.max(self.height) {
            if let Some(dest) = launch_ring(x, y, r)
                .filter(available)
                .min_by_key(|&(tx, ty)| {
                    i64::from(tx - berth.0).pow(2) + i64::from(ty - berth.1).pow(2)
                })
            {
                return Some(dest);
            }
        }
        None
    }

    /// Launch toward an assigned rally from the centre of the water foundation.
    /// Without an open directed exit, select in frame order among the free
    /// water of the nearest ring. Moored ships push the launch further out.
    pub fn shipyard_exit(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        rally: Option<(i32, i32)>,
    ) -> Option<(i32, i32)> {
        self.shipyard_exit_for((x, y, w, h), rally, MOBILITY_WATER, None)
    }

    /// Test the product's movement class, independently of the construction
    /// surface of its producer. A hovercraft can use a beach a hull cannot.
    pub fn shipyard_exit_for(
        &self,
        (x, y, w, h): (i32, i32, i32, i32),
        rally: Option<(i32, i32)>,
        mode: u8,
        speed: Option<SpeedClass>,
    ) -> Option<(i32, i32)> {
        /// The nearby-cell search gives up beyond this ring.
        const REACH: i32 = 32;
        /// It also compares no more than this many cells of one ring.
        const CHOICES: usize = 24;
        if !self.surfaces || !self.rect_extent_ok(x, y, w, h) {
            return None;
        }
        let mut vessel = self.ground_mover_at(0, mode, None);
        if let Some(class) = speed {
            vessel.speed = class;
        }
        let (cx, cy) = (x + w / 2, y + h / 2);
        let free = |&(tx, ty): &(i32, i32)| {
            chebyshev_to_rect(tx, ty, x, y, w, h) != 0
                && self.cell_playable(tx, ty)
                && self.cell_index(tx, ty).is_some_and(|cell| {
                    !self.blocked[cell] && self.ground_cell_ok_at(cell, false, &vessel)
                })
                && !self.cell_held_by_other(tx, ty, None)
        };
        if let Some((rx, ry)) = rally.filter(|&p| p != (x, y)) {
            let yaw = super::turret::yaw32_from_delta(rx.saturating_sub(x), ry.saturating_sub(y));
            let (dx, dy) = crate::movement::Facing((yaw + 16) / 32).to_cell_dir();
            let (mut tx, mut ty) = (cx, cy);
            while (x..x + w).contains(&tx) && (y..y + h).contains(&ty) {
                tx += i32::from(dx.signum());
                ty += i32::from(dy.signum());
            }
            if free(&(tx, ty)) {
                return Some((tx, ty));
            }
        }
        for r in (w.min(h) + 1) / 2..REACH {
            let mut berths = launch_ring(cx, cy, r).filter(free).take(CHOICES);
            let count = berths.clone().count();
            if count != 0 {
                // The house pays and releases the product on the current
                // step. No render or subsequent object visit advances this draw.
                return berths.nth(self.tick as usize % count);
            }
        }
        None
    }

    /// First free water cell on the Chebyshev-1 ring outside a dock footprint.
    /// Row-major order; never spirals outward. `None` when extents are invalid or the ring is sealed.
    pub fn water_exit(&self, x: i32, y: i32, w: i32, h: i32) -> Option<(i32, i32)> {
        if !self.rect_extent_ok(x, y, w, h) {
            return None;
        }
        // Outer box of the Chebyshev-1 ring; walk only the perimeter (O(w+h)).
        let x0 = x.saturating_sub(1);
        let y0 = y.saturating_sub(1);
        let x1 = x.saturating_add(w);
        let y1 = y.saturating_add(h);
        let free = |b: &Self, cx: i32, cy: i32| -> bool {
            // Saturating clamp can pull edges onto the footprint; keep dist==1 filter.
            chebyshev_to_rect(cx, cy, x, y, w, h) == 1
                && b.structure_water_terrain_ok(cx, cy)
                && !b.cell_held_by_other(cx, cy, None)
        };
        // Top edge.
        let mut cx = x0;
        loop {
            if free(self, cx, y0) {
                return Some((cx, y0));
            }
            if cx >= x1 {
                break;
            }
            let next = cx.saturating_add(1);
            if next == cx {
                break;
            }
            cx = next;
        }
        // Middle rows: left then right (row-major).
        let mut cy = y0.saturating_add(1);
        while cy < y1 {
            if free(self, x0, cy) {
                return Some((x0, cy));
            }
            if x1 != x0 && free(self, x1, cy) {
                return Some((x1, cy));
            }
            let next = cy.saturating_add(1);
            if next == cy {
                break;
            }
            cy = next;
        }
        // Bottom edge (skip when collapsed into the top by saturating arithmetic).
        if y1 != y0 {
            cx = x0;
            loop {
                if free(self, cx, y1) {
                    return Some((cx, y1));
                }
                if cx >= x1 {
                    break;
                }
                let next = cx.saturating_add(1);
                if next == cx {
                    break;
                }
                cx = next;
            }
        }
        None
    }

    /// Reserve `w×h` around an existing living kind-2 unit's anchor.
    /// Cells already held by the same id are allowed (self-occupancy).
    /// Water-bound buildings (`agent.mobility == MOBILITY_WATER`) use water placement rules.
    pub fn reserve_structure(&mut self, id: u32, w: i32, h: i32) -> bool {
        self.reserve_footprint(id, w, h, false, SiteUse::MapObject)
    }

    /// Commit a newly constructed footprint, as opposed to loading an
    /// existing site. Failed placements leave ground decorations intact.
    pub fn place_structure(&mut self, id: u32, w: i32, h: i32) -> bool {
        self.place_structure_with_access(id, w, h, FoundationAccess::Solid)
    }

    /// Validate as a complete construction site, then paint the final footprint
    /// once. Opening an existing building's exit is a separate topology change.
    pub fn place_structure_with_access(
        &mut self,
        id: u32,
        w: i32,
        h: i32,
        access: FoundationAccess,
    ) -> bool {
        if !self.accepts_footprint(id, w, h, false, SiteUse::MapObject)
            || !self.commit_footprint(id, w, h, access)
        {
            return false;
        }
        let unit = self.units[self.index_of(id).expect("reserved structure")];
        self.clear_foundation_marks(unit.x, unit.y, w, h);
        true
    }

    /// An existing map site may straddle rocks and water. Keep all surface
    /// masks intact so removal exposes the original terrain.
    pub fn reserve_starting_site(&mut self, id: u32, w: i32, h: i32) -> bool {
        self.reserve_starting_site_with_bib(id, w, h, false)
    }

    /// Authored sites can also share their bib with a ground unit at map load.
    pub fn reserve_starting_site_with_bib(&mut self, id: u32, w: i32, h: i32, bib: bool) -> bool {
        self.tick == 0 && self.reserve_footprint(id, w, h, bib && w > 1, SiteUse::Authored)
    }

    /// A scenario can start with a mobile on an existing producer's bib.
    /// New placements still need the entire foundation to be vacant.
    pub fn reserve_starting_factory(&mut self, id: u32, w: i32, h: i32) -> bool {
        self.tick == 0 && w > 1 && self.reserve_footprint(id, w, h, true, SiteUse::MapObject)
    }

    fn reserve_footprint(&mut self, id: u32, w: i32, h: i32, bib: bool, usage: SiteUse) -> bool {
        let access = if bib {
            FoundationAccess::FactoryApron
        } else {
            FoundationAccess::Solid
        };
        self.accepts_footprint(id, w, h, bib, usage) && self.commit_footprint(id, w, h, access)
    }

    fn accepts_footprint(&self, id: u32, w: i32, h: i32, bib: bool, usage: SiteUse) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let unit = self.units[ui];
        if unit.hp <= 0 || unit.kind != KIND_BASE {
            return false;
        }
        let water = self
            .agents
            .get(ui)
            .map(|a| a.mobility == MOBILITY_WATER)
            .unwrap_or(false);
        // Initial / scripted footprints use the full map (no playable gate).
        if bib {
            !water
                && self.rect_extent_ok(unit.x, unit.y, w, h)
                && self.can_place_rect((unit.x, unit.y, w - 1, h), Some(id), false, usage)
                && (unit.y..unit.y + h).all(|y| {
                    let x = unit.x + w - 1;
                    self.foundation_cell(x, y, false, usage)
                        && !self.cell_held_where(x, y, |u| u.id != id && u.kind == KIND_BASE)
                })
        } else {
            self.can_place_rect((unit.x, unit.y, w, h), Some(id), water, usage)
        }
    }

    fn commit_footprint(&mut self, id: u32, w: i32, h: i32, access: FoundationAccess) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        self.invalidate_targeting_index();
        let (old, i) = self.resize_footprint(id, w, h);
        let mut changed_dock = false;
        let bib = match access {
            FoundationAccess::Solid => false,
            FoundationAccess::FactoryApron => true,
            FoundationAccess::Refinery { apron } if w > 1 => {
                let dock = if apron {
                    DockAccess::Apron
                } else {
                    DockAccess::Berth
                };
                changed_dock = self.structures[i].dock != dock;
                self.structures[i].dock = dock;
                true
            }
            FoundationAccess::Refinery { .. } => false,
        };
        let opened = bib && self.register_factory_apron(id);
        self.repaint_footprint(ui, old, (w, h));
        // The east edge of an expanded site was outside its former
        // footprint. Keeping that column walkable opens no new shortcut.
        // With an unchanged east edge the berth may move down that edge,
        // uncovering an old solid cell even when the foundation only grows.
        let moved_berth = self.structures[i].dock == DockAccess::Berth && old.1 / 2 != h / 2;
        if ((opened || changed_dock || moved_berth) && old.0 == w) || old.0 > w || old.1 > h {
            self.discard_marches();
        } else if old != (w, h) {
            let u = self.units[ui];
            self.block_marches(u.x, u.y, w, h);
        }
        true
    }

    /// The occupancy of an unreserved building is its single anchor cell.
    fn resize_footprint(&mut self, id: u32, w: i32, h: i32) -> ((i32, i32), usize) {
        match self.structures.binary_search_by_key(&id, |s| s.id) {
            Ok(si) => {
                let fp = &mut self.structures[si];
                let old = (fp.w, fp.h);
                (fp.w, fp.h) = (w, h);
                (old, si)
            }
            Err(pos) => {
                self.structures.insert(
                    pos,
                    StructureFootprint {
                        id,
                        w,
                        h,
                        dock: DockAccess::None,
                        roof_levels: 0,
                    },
                );
                ((1, 1), pos)
            }
        }
    }

    /// An isolated site changes only the ground cells of the two footprints.
    /// Shared marks and overlapping aprons instead need ordered unit painting
    /// to restore the correct owner. Check both rectangles before any write.
    pub(super) fn repaint_footprint(&mut self, ui: usize, old: (i32, i32), new: (i32, i32)) {
        let u = self.units[ui];
        let mark = (ui as u32).saturating_add(1);
        let isolated = |w, h, expected| {
            self.rect_extent_ok(u.x, u.y, w, h)
                && (0..h).all(|dy| {
                    let row = (u.y + dy) as usize * self.width as usize + u.x as usize;
                    // Only check newly covered cells on the second pass.
                    let left = if expected == 0 && dy < old.1 {
                        old.0
                    } else {
                        0
                    };
                    (left..w).all(|dx| {
                        let cell = row + dx as usize;
                        self.occ.get(cell) == Some(&expected)
                            && !self.occ_covered.contains_key(&cell)
                            && !self.apron_cells.contains_key(&cell)
                    })
                })
        };
        if !self.occ_dirty
            && self.agents[ui].motion.bridge_fall == 0
            && isolated(old.0, old.1, mark)
            && isolated(new.0, new.1, 0)
        {
            for y in u.y..u.y + old.1 {
                let row = y as usize * self.width as usize + u.x as usize;
                self.occ[row..row + old.0 as usize].fill(0);
            }
            self.paint_structure_occ(ui, u.x, u.y, new.0, new.1);
        } else {
            self.rebuild_occupancy();
        }
        self.flow.invalidate();
    }

    /// A refinery with no apron still has its individual unloading berth.
    pub fn set_refinery_dock(&mut self, id: u32) -> bool {
        self.set_refinery_access(id, false)
    }

    /// Flight needs the actual structure height, not the garrison's firing height.
    pub fn set_structure_roof(&mut self, id: u32, levels: u8) {
        if let Ok(i) = self.structures.binary_search_by_key(&id, |fp| fp.id) {
            self.structures[i].roof_levels = levels;
        }
    }

    pub fn set_refinery_access(&mut self, id: u32, apron: bool) -> bool {
        let Ok(i) = self.structures.binary_search_by_key(&id, |fp| fp.id) else {
            return false;
        };
        if self.structures[i].w < 2 {
            return false;
        }
        let old = self.structures[i].dock;
        let new = if apron {
            DockAccess::Apron
        } else {
            DockAccess::Berth
        };
        self.structures[i].dock = new;
        let registered = self.has_factory_apron(id);
        if !self.set_factory_apron(id) {
            self.structures[i].dock = old;
            return false;
        }
        if registered && old != new {
            self.rebuild_occupancy();
            self.invalidate_structure_paths();
        }
        true
    }

    pub fn has_refinery_dock(&self, id: u32) -> bool {
        self.footprint(id)
            .is_some_and(|fp| fp.dock != DockAccess::None)
    }

    /// Sell / remove a living player kind-2 building. Releases footprint; does not edit terrain.
    ///
    /// Footprint stays recorded until [`Battle::cull_dead`] clears occupancy cells, then
    /// [`Battle::prune_dead_structures`] drops the record — clearing early would leave
    /// non-anchor footprint cells marked and block walk-in after sale.
    pub fn remove_structure(&mut self, id: u32) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let unit = self.units[ui];
        if unit.side != self.human_side || unit.hp <= 0 || unit.kind != KIND_BASE {
            return false;
        }
        self.evacuate_airfield(id);
        self.clear_entries_for_building(id);
        let refresh = self.before_departure(ui);
        self.units[ui].hp = 0;
        self.cull_dead();
        self.release_lost_control();
        self.set_base_refresh(unit.side, refresh);
        true
    }

    /// Scripted sell of living buildings by id. Campaign only; no-op when ended.
    ///
    /// Scenario actions can target any owner, including more than one house.
    pub fn scenario_sell(&mut self, ids: &[u32]) -> Vec<u32> {
        if !self.campaign {
            return Vec::new();
        }
        self.sell_batch(ids, None)
    }

    /// AI liquidation rechecks ownership without switching the match to campaign mode.
    pub fn sell_owned_structures(&mut self, side: u8, ids: &[u32]) -> Vec<u32> {
        self.sell_batch(ids, Some(side))
    }

    fn sell_batch(&mut self, ids: &[u32], owner: Option<u8>) -> Vec<u32> {
        if self.winner.is_some() || ids.is_empty() {
            return Vec::new();
        }
        self.order_ids.clear();
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if u.hp <= 0 || u.kind != KIND_BASE {
                continue;
            }
            if owner.is_some_and(|side| u.side != side) || self.temporary_garrison_at(i) {
                continue;
            }
            self.order_ids.push(id);
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        let sold = core::mem::take(&mut self.order_ids);
        if sold.is_empty() {
            return Vec::new();
        }
        let mut departures: Vec<(u8, BaseRefresh)> = Vec::new();
        for &id in &sold {
            // Exiting infantry rejoin the sorted roster and can shift this building's index.
            self.release_sold_garrison(id);
            let Some(i) = self.index_of(id) else {
                continue;
            };
            if self.units[i].hp <= 0 {
                continue;
            }
            self.evacuate_airfield(id);
            self.clear_entries_for_building(id);
            departures.push((self.units[i].side, self.before_departure(i)));
            self.units[i].hp = 0;
        }
        // Single cull prunes footprints and remaps occupancy for the whole batch.
        self.cull_dead();
        self.release_lost_control();
        for (side, refresh) in departures {
            self.set_base_refresh(side, refresh);
        }
        sold
    }

    /// Atomically relocate and retarget a living player unit between tank and base kinds.
    ///
    /// On success: writes `(x,y,kind,hp)`, updates or clears the kind-2 footprint `(w,h)`,
    /// releases the old occupancy, paints the new one (self cells ignored during the check),
    /// and clears orders / spec / mobility. Does not refresh winners. Caller rebinds
    /// [`Battle::configure`] and [`Battle::set_mobility`] afterward.
    ///
    /// Legal kind pairs only: tank→base and base→tank. Failures leave state unchanged.
    /// Skirmish AI expand uses [`Battle::deploy_ai_base`] instead (player-only gate stays).
    #[allow(clippy::too_many_arguments)] // single occupancy transaction for deploy/undeploy
    pub fn morph_unit(
        &mut self,
        id: u32,
        x: i32,
        y: i32,
        kind: u8,
        hp: i32,
        w: i32,
        h: i32,
    ) -> bool {
        if self.winner.is_some() {
            return false;
        }
        if hp <= 0 || w <= 0 || h <= 0 {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let unit = self.units[ui];
        if unit.side != self.human_side || unit.hp <= 0 {
            return false;
        }
        if !morph_kind_allowed(unit.kind, kind) {
            return false;
        }
        // Mobile form is a single ground cell; multi-cell footprints are base-only.
        if kind != KIND_BASE && (w != 1 || h != 1) {
            return false;
        }
        let usage = if kind == KIND_BASE {
            SiteUse::Construction
        } else {
            SiteUse::Movement
        };
        if !self.can_place_rect((x, y, w, h), Some(id), false, usage) {
            return false;
        }
        self.commit_morph(ui, id, x, y, kind, hp, w, h);
        true
    }

    /// Units that changed between a vehicle and a building since the last
    /// call. They still have the rules of their former type.
    pub fn take_converted(&mut self) -> Vec<u32> {
        core::mem::take(&mut self.converted)
    }

    /// Vehicle position relative to the deployed foundation's upper-left cell.
    /// Compact axes keep the origin. Wider axes use the next cell inwards.
    pub const fn deployment_pivot(w: i32, h: i32) -> (i32, i32) {
        ((w > 2) as i32, (h > 2) as i32)
    }

    /// Pack a completed mobile facility at its own anchor. Its session
    /// validated the deployment pair, this layer validates the live seat.
    pub fn pack_ai_base(&mut self, side: u8, id: u32, hp: i32) -> bool {
        if self.winner.is_some()
            || hp <= 0
            || !self.ai_deploy_seat_ok(side)
            || self.is_controlled(id)
            || self.buildup(id).is_some()
        {
            return false;
        }
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let unit = self.units[i];
        if unit.side != side || unit.hp <= 0 || unit.kind != KIND_BASE {
            return false;
        }
        let Some((w, h)) = self.structure_size(id) else {
            return false;
        };
        let (dx, dy) = Self::deployment_pivot(w, h);
        let (x, y) = (unit.x.saturating_add(dx), unit.y.saturating_add(dy));
        if !self.can_place_ignoring(x, y, 1, 1, Some(id)) {
            return false;
        }
        self.commit_morph(i, id, x, y, KIND_TANK, hp, 1, 1);
        true
    }

    /// Expand a living computer vehicle into a kind-2 base at its deployment pivot.
    ///
    /// Campaign workers and registered skirmish computers only. Requires an
    /// idle, on-map (not limbo cargo) own tank. Does not forge owners or teleport: placement is
    /// always derived from the unit's current coordinates. Failures leave state unchanged.
    pub fn deploy_ai_base(&mut self, side: u8, id: u32, hp: i32, w: i32, h: i32) -> bool {
        if self.winner.is_some() {
            return false;
        }
        if hp <= 0 || w <= 0 || h <= 0 {
            return false;
        }
        if !self.ai_deploy_seat_ok(side) {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        // Roster presence already excludes limbo passengers (`is_carried`).
        let unit = self.units[ui];
        if unit.side != side || unit.hp <= 0 || unit.kind != KIND_TANK {
            return false;
        }
        if !matches!(self.agents[ui].order, Order::Idle) {
            return false;
        }
        let (dx, dy) = Self::deployment_pivot(w, h);
        let Some(x) = unit.x.checked_sub(dx) else {
            return false;
        };
        let Some(y) = unit.y.checked_sub(dy) else {
            return false;
        };
        if !self.can_build_ignoring(x, y, w, h, Some(id)) {
            return false;
        }
        self.commit_morph(ui, id, x, y, KIND_BASE, hp, w, h);
        true
    }

    /// Whether a `w×h` AI yard would fit if vehicle `id` stood at `(vehicle_x, vehicle_y)`.
    ///
    /// The origin depends on the deployment pivot. Only this vehicle is
    /// ignored for occupancy; peers, terrain, and map edges are strict. Seat / owner gates
    /// match [`Battle::deploy_ai_base`] (idle not required — used to probe other candidates).
    pub fn can_deploy_ai_at(
        &self,
        side: u8,
        id: u32,
        vehicle_x: i32,
        vehicle_y: i32,
        w: i32,
        h: i32,
    ) -> bool {
        if self.winner.is_some() {
            return false;
        }
        if w <= 0 || h <= 0 {
            return false;
        }
        if !self.ai_deploy_seat_ok(side) {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let unit = self.units[ui];
        if unit.side != side || unit.hp <= 0 || unit.kind != KIND_TANK {
            return false;
        }
        let (dx, dy) = Self::deployment_pivot(w, h);
        let Some(x) = vehicle_x.checked_sub(dx) else {
            return false;
        };
        let Some(y) = vehicle_y.checked_sub(dy) else {
            return false;
        };
        self.can_build_ignoring(x, y, w, h, Some(id))
    }

    /// An economic vehicle can deploy for a campaign computer as well as a skirmish seat.
    fn ai_deploy_seat_ok(&self, side: u8) -> bool {
        (self.campaign || self.skirmish_configured())
            && side != SIDE_PLAYER
            && self.mining_side(side)
    }

    /// Live footprint check for both the deploy cursor and the vehicle order.
    /// Only the deploying vehicle's reservation may overlap the new foundation.
    pub fn can_unfold(&self, side: u8, id: u32, w: i32, h: i32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let u = self.units[i];
        let (dx, dy) = Self::deployment_pivot(w, h);
        self.winner.is_none()
            && u.side == side
            && u.hp > 0
            && u.kind == KIND_TANK
            && !self.is_controlled(id)
            && !self.factory_delivering(i)
            && self.agents[i].motion.bridge_fall == 0
            && u.x >= dx
            && u.y >= dy
            && w > 0
            && h > 0
            && self.can_build_ignoring(u.x - dx, u.y - dy, w, h, Some(id))
    }

    /// A live player command only installs the mission. The synchronous
    /// request API has no native visit loop and performs its first visit here.
    pub fn request_unfold(
        &mut self,
        side: u8,
        id: u32,
        w: i32,
        h: i32,
        facing: u8,
    ) -> Option<bool> {
        self.arm_unfold(
            side,
            id,
            (w, h),
            facing,
            false,
            self.order_bank.next_activation == 0,
        )
    }

    /// None rejects an occupied site before changing orders. False waits for
    /// the committed stride and hull pivot. True allows the caller to morph.
    pub fn prepare_unfold(
        &mut self,
        side: u8,
        id: u32,
        w: i32,
        h: i32,
        facing: u8,
        scripted: bool,
    ) -> Option<bool> {
        self.arm_unfold(side, id, (w, h), facing, scripted, true)
    }

    fn arm_unfold(
        &mut self,
        side: u8,
        id: u32,
        (w, h): (i32, i32),
        facing: u8,
        scripted: bool,
        visit_now: bool,
    ) -> Option<bool> {
        if !self.can_unfold(side, id, w, h) {
            return None;
        }
        let i = self.index_of(id)?;
        let order = Order::Unfold {
            side,
            facing,
            scripted,
        };
        if self.agents[i].order == order {
            return Some(false);
        }
        self.clear_maneuver(i);
        if visit_now
            && self.agents[i].move_cooldown == 0
            && !self.agents[i].motion.track.bending()
            && self.face_for_unfold(i, facing)
        {
            return Some(true);
        }
        self.agents[i].order = order;
        self.agents[i].retaliate = false;
        Some(false)
    }

    /// Handle first and final mission visits in active object order. The
    /// locomotor advances independently between them. A successful conversion
    /// removes the vehicle from the active list and appends the new building.
    /// Advancing the list cursor then passes over the object shifted into the
    /// vacated slot, even when that object was outside the selection.
    pub fn visit_unfolds(&mut self, mut commit: impl FnMut(&mut Self, u8, u32)) {
        if self.order_bank.unfold_ready.is_empty() {
            return;
        }
        let mut ready = core::mem::take(&mut self.order_bank.unfold_ready);
        if ready.len() == 1 || self.order_bank.next_activation == 0 {
            for &id in &ready {
                self.visit_unfold(id, &mut commit);
            }
        } else {
            // Build the complete visit order only on concurrent mission
            // boundaries. No extra roster walk on ordinary movement ticks.
            let mut active = self.take_active_visits();
            ready.sort_unstable();
            let mut cursor = active.iter();
            while let Some(&(_, id)) = cursor.next() {
                if ready.binary_search(&id).is_ok() && self.visit_unfold(id, &mut commit) {
                    cursor.next();
                }
            }
            active.clear();
            self.order_bank.visit_order = active;
        }
        ready.clear();
        self.order_bank.unfold_ready = ready;
    }

    fn visit_unfold(&mut self, id: u32, commit: &mut impl FnMut(&mut Self, u8, u32)) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let Order::Unfold {
            side,
            facing,
            scripted: false,
        } = self.agents[i].order
        else {
            return false;
        };
        if self.units[i].hp <= 0 || self.units[i].side != side || self.is_controlled(id) {
            self.agents[i].order = Order::Idle;
            return false;
        }
        if !self.face_for_unfold(i, facing) {
            return false;
        }
        self.agents[i].order = Order::Idle;
        let serial = self.agents[i].activation;
        commit(self, side, id);
        self.index_of(id)
            .is_none_or(|i| self.agents[i].activation != serial)
    }

    /// Campaign / team-script vehicle→building expand for the real owning `side`.
    ///
    /// Origin is calculated from the live cell and deployment pivot — no teleport and no
    /// temporary side rewrite. Exact side match only (allies are not owners). Rejects ended
    /// battles, mind-controlled units, missing / dead / non-tank ids, and illegal footprints
    /// without partial mutation. Roster presence already excludes limbo passengers. Does not
    /// invent a default yard when the caller lacks a deploy rule — that gate stays upstream.
    pub fn script_deploy_vehicle(&mut self, side: u8, id: u32, hp: i32, w: i32, h: i32) -> bool {
        if self.winner.is_some() {
            return false;
        }
        if hp <= 0 || w <= 0 || h <= 0 {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let unit = self.units[ui];
        if unit.side != side || unit.hp <= 0 || unit.kind != KIND_TANK {
            return false;
        }
        if self.is_controlled(unit.id) {
            return false;
        }
        let (dx, dy) = Self::deployment_pivot(w, h);
        let Some(x) = unit.x.checked_sub(dx) else {
            return false;
        };
        let Some(y) = unit.y.checked_sub(dy) else {
            return false;
        };
        if !self.can_build_ignoring(x, y, w, h, Some(id)) {
            return false;
        }
        self.commit_morph(ui, id, x, y, KIND_BASE, hp, w, h);
        true
    }

    /// Shared tank/base occupancy handoff: footprint bookkeeping, idle/clear, paint.
    ///
    /// Verified single-cell ground expand-in-place clears the old cell then
    /// [`paint_structure_occ`] without wiping the whole map. Stacking, remote
    /// relocate, undeploy, or unproven occupancy keep the full rebuild.
    #[allow(clippy::too_many_arguments)] // mirrors morph / AI deploy occupancy transaction
    fn commit_morph(
        &mut self,
        ui: usize,
        id: u32,
        x: i32,
        y: i32,
        kind: u8,
        hp: i32,
        w: i32,
        h: i32,
    ) {
        self.activate_object(ui);
        let old_x = self.units[ui].x;
        let old_y = self.units[ui].y;
        let local = self.morph_occ_local_ok(ui, (old_x, old_y), (x, y), kind, (w, h));
        if kind != self.units[ui].kind {
            let side = self.units[ui].side;
            self.dirty_grid(ui);
            self.agents[ui].grid_visit_hp = 0;
            if kind == KIND_BASE {
                self.note_base_refresh(side, Some(id));
            } else {
                self.set_base_refresh(side, self.before_departure(ui));
            }
            self.record_deployment(
                ui,
                if kind == KIND_BASE {
                    super::DeploymentChange::Unfold
                } else {
                    super::DeploymentChange::Pack
                },
            );
            self.agents[ui].catalog_index = None;
            self.converted.push(id);
            if let Some(row) = self.abilities.rows.get_mut(ui) {
                row.captured = false;
            }
        }

        self.units[ui].x = x;
        self.units[ui].y = y;
        self.invalidate_targeting_index();
        self.side_rows.reindex_kind(ui, self.units[ui].kind, kind);
        self.units[ui].kind = kind;
        self.units[ui].hp = hp;

        if kind == KIND_BASE {
            self.clear_foundation_marks(x, y, w, h);
            self.resize_footprint(id, w, h);
        } else {
            self.clear_structure_record(id);
        }

        self.agents[ui].order = Order::Idle;
        self.agents[ui].retaliate = false;
        self.agents[ui].spec = None;
        self.agents[ui].mobility = MOBILITY_LAND;
        // Deploy / undeploy / replace must not keep a prior buildup window.
        self.clear_buildup_at(ui);
        self.clear_maneuver(ui);

        if local {
            // Index unchanged: only vacate the proven old ground cell, then paint the yard.
            let mark = (ui as u32).saturating_add(1);
            if let Some(c) = self.cell_index(old_x, old_y)
                && self.layer_mark(c, MOBILITY_LAND) == mark
            {
                self.set_layer_mark(c, MOBILITY_LAND, 0);
            }
            self.paint_structure_occ(ui, x, y, w, h);
        } else {
            // Full paint keeps peer occupancy and id→index mapping coherent.
            self.rebuild_occupancy();
        }
        self.invalidate_structure_paths();
    }

    /// Whether tank→base may update occupancy locally (no full-layer wipe).
    fn morph_occ_local_ok(
        &self,
        ui: usize,
        old: (i32, i32),
        at: (i32, i32),
        kind: u8,
        size: (i32, i32),
    ) -> bool {
        let (old_x, old_y) = old;
        let (x, y) = at;
        let (w, h) = size;
        // Expand only; undeploy / kind changes always rebuild.
        if kind != KIND_BASE || self.units[ui].kind != KIND_TANK {
            return false;
        }
        // Single-cell vehicle: any prior footprint needs a full release.
        if self.footprint(self.units[ui].id).is_some() {
            return false;
        }
        let mode = self
            .agents
            .get(ui)
            .map(|a| a.mobility)
            .unwrap_or(MOBILITY_LAND);
        if mode == MOBILITY_FLY {
            return false;
        }
        // In-place: old cell must lie inside the new foundation.
        let x1 = x.saturating_add(w);
        let y1 = y.saturating_add(h);
        if old_x < x || old_y < y || old_x >= x1 || old_y >= y1 {
            return false;
        }
        if self.occ_dirty {
            return false;
        }
        let Some(c) = self.cell_index(old_x, old_y) else {
            return false;
        };
        let mark = (ui as u32).saturating_add(1);
        // Exclusive ground ownership; stacked cover cannot be proven safe.
        if self.layer_mark(c, mode) != mark {
            return false;
        }
        if self.occ_covered.contains_key(&c) {
            return false;
        }
        true
    }

    /// Drop footprint bookkeeping for `id` without touching terrain.
    pub(super) fn clear_structure_record(&mut self, id: u32) {
        if let Ok(si) = self.structures.binary_search_by_key(&id, |s| s.id) {
            self.structures.remove(si);
            self.gates.remove(&id);
            self.invalidate_structure_paths();
        }
    }

    /// Remove footprint records for units that are dead or missing (called before compact).
    pub(super) fn prune_dead_structures(&mut self) {
        if self.structures.is_empty() {
            self.prune_dead_factory_aprons();
            return;
        }
        let before = self.structures.len();
        let units = &self.units;
        self.structures.retain(|s| {
            units
                .binary_search_by_key(&s.id, |u| u.id)
                .ok()
                .map(|i| units[i].hp > 0 && units[i].kind == KIND_BASE)
                .unwrap_or(false)
        });
        if self.structures.len() != before {
            self.gates
                .retain(|id, _| self.structures.binary_search_by_key(id, |s| s.id).is_ok());
            self.flow.invalidate();
        }
        self.prune_dead_factory_aprons();
    }

    pub(super) fn footprint(&self, id: u32) -> Option<StructureFootprint> {
        self.structures
            .binary_search_by_key(&id, |s| s.id)
            .ok()
            .map(|i| self.structures[i])
    }

    /// Completed buildings of the current owner, in stable id order. Only
    /// walk reserved structures, keeping distinct mission houses separate.
    pub fn completed_structures_of(&self, id: u32) -> impl Iterator<Item = u32> + '_ {
        let owner = self.index_of(id);
        self.structures.iter().filter_map(move |structure| {
            let i = self.index_of(structure.id)?;
            let unit = &self.units[i];
            (unit.hp > 0
                && unit.kind == KIND_BASE
                && self.same_owner(owner?, i)
                && !self.building_up(i))
            .then_some(unit.id)
        })
    }

    /// Successfully retained footprint size `(w, h)` for living kind-2 `id`, if any.
    /// Read-only; does not invent fallbacks for unreserved anchors.
    pub fn structure_size(&self, id: u32) -> Option<(i32, i32)> {
        self.footprint(id).map(|fp| (fp.w, fp.h))
    }

    /// Ground pathing consults the top mark. A transport sharing a mission
    /// entry must block other walkers in either creation order, including on
    /// a later rebuild. Infantry still owns its sub-cell below the vehicle.
    pub(super) fn stack_ground_marks(&mut self, cell: usize, prior: u32, incoming: u32) {
        let old = (prior - 1) as usize;
        let new = (incoming - 1) as usize;
        if !self.column_drives.is_empty() && self.same_column(cell, old, new) {
            let members = self.vehicle_columns.entry(cell).or_default();
            if members.is_empty() {
                members.push(prior);
            }
            members.push(incoming);
            self.occ_covered.insert(cell, prior);
            self.set_layer_mark(cell, MOBILITY_LAND, incoming);
            return;
        }
        let keep = self.agents[old].motion.crush_layer == Some(false)
            || (self.campaign
                && self.units[old].kind == KIND_TANK
                && self.agents[old].lift[0] > 0
                && self.units[new].kind == super::KIND_INFANTRY
                && self.units[new].side == self.units[old].side);
        let (top, covered) = if keep {
            (prior, incoming)
        } else {
            (incoming, prior)
        };
        // A cell keeps one covered mark. Infantry that shares the cell is found
        // again through its sub-cells. A building or vehicle has no other
        // record here, so it stays below any number of walkers.
        let solid_below = self
            .occ_covered
            .get(&cell)
            .and_then(|&mark| self.units.get((mark as usize).checked_sub(1)?))
            .is_some_and(|u| u.hp > 0 && u.kind != super::KIND_INFANTRY);
        if !solid_below {
            self.occ_covered.insert(cell, covered);
        }
        self.set_layer_mark(cell, MOBILITY_LAND, top);
    }

    /// Paint every living unit into ground `occ` / air `air_occ` by mobility.
    /// Kind-2 footprints always land on the ground layer (bases cannot fly).
    pub(super) fn rebuild_occupancy_with_structures(&mut self) {
        self.occ.fill(0);
        self.air_occ.clear();
        self.air_transit.clear();
        self.apron_cells.clear();
        self.deck_traffic.clear();
        self.occ_covered.clear();
        self.vehicle_columns.clear();
        let n = self.units.len();
        for i in 0..n {
            let u = self.units[i];
            if u.hp <= 0 || self.agents[i].motion.bridge_fall != 0 {
                continue;
            }
            let mark = (i as u32).saturating_add(1);
            if let Some(fp) = self.footprint(u.id) {
                self.paint_structure_occ(i, u.x, u.y, fp.w, fp.h);
            } else if let Some(c) = self.cell_index(u.x, u.y) {
                let mode = self
                    .agents
                    .get(i)
                    .map(|a| a.mobility)
                    .unwrap_or(MOBILITY_LAND);
                if mode != MOBILITY_FLY
                    && self.agents[i].motion.flags & super::FLAG_ON_BRIDGE != 0
                    && self.high_deck_at(c)
                {
                    // Keep an in-flight vehicle above the occupied cell
                    // independently of the two objects' creation order.
                    let prior = self.deck_traffic.get(&c).map_or(0, |deck| deck.id);
                    let reserved = prior != 0
                        && self
                            .index_of(prior)
                            .is_some_and(|j| self.agents[j].motion.crush_layer == Some(true));
                    let deck = self.deck_traffic.entry(c).or_default();
                    if reserved {
                        deck.covered = u.id;
                    } else {
                        if self.agents[i].motion.crush_layer == Some(true) {
                            deck.covered = prior;
                        }
                        deck.id = u.id;
                    }
                    if u.kind == super::KIND_INFANTRY {
                        let _ = self.infantry_claim_at(u.id, u.x, u.y, self.unit_sub_cell(u.id));
                    }
                    continue;
                }
                if mode != MOBILITY_FLY {
                    let cur = self.occ.get(c).copied().unwrap_or(0);
                    if cur != 0 && cur != mark {
                        self.stack_ground_marks(c, cur, mark);
                        continue;
                    }
                }
                self.set_layer_mark(c, mode, mark);
            }
        }
        self.occ_dirty = false;
    }

    /// A map can seed overlapping factories. Restore the same last living
    /// owner as an ordered occupancy repaint, only when an apron is removed.
    pub(super) fn release_apron_cell(&mut self, cell: usize, x: i32, y: i32, leaving: u32) {
        let prior = self.factory_aprons.iter().rev().copied().find(|&id| {
            if id == leaving {
                return false;
            }
            let Some(u) = self.index_of(id).map(|i| self.units[i]) else {
                return false;
            };
            if u.hp <= 0 || u.y > y || u.x >= x {
                return false;
            }
            self.footprint(id).is_some_and(|fp| {
                x == u.x.saturating_add(fp.w - 1)
                    && y < u.y.saturating_add(fp.h)
                    && (fp.dock != DockAccess::Berth || y == u.y + fp.h / 2)
            })
        });
        if let Some(id) = prior {
            self.apron_cells.insert(cell, id);
        } else {
            self.apron_cells.remove(&cell);
        }
    }

    fn paint_structure_occ(&mut self, ui: usize, x: i32, y: i32, w: i32, h: i32) {
        let mark = (ui as u32).saturating_add(1);
        let id = self.units.get(ui).map(|u| u.id).unwrap_or(0);
        // Apron only clears the east column when a wider footprint still paints the rest.
        let skip_east = self.has_factory_apron(id) && w > 1;
        let berth = skip_east
            && self
                .footprint(id)
                .is_some_and(|fp| fp.dock == DockAccess::Berth);
        let mut dy = 0;
        while dy < h {
            let mut dx = 0;
            while dx < w {
                let cx = x.saturating_add(dx);
                let cy = y.saturating_add(dy);
                if let Some(c) = self.cell_index(cx, cy) {
                    if skip_east && dx == w - 1 && (!berth || dy == h / 2) {
                        self.apron_cells.insert(c, id);
                        dx += 1;
                        continue;
                    }
                    // Bases stay on the ground layer even if mobility were wrong.
                    let cur = self.occ.get(c).copied().unwrap_or(0);
                    if cur != 0 && cur != mark {
                        // A crossing unit can have a lower id than the gate.
                        if self.gates.contains_key(&id) {
                            self.occ_covered.insert(c, mark);
                            dx += 1;
                            continue;
                        }
                        self.occ_covered.insert(c, cur);
                    }
                    self.set_layer_mark(c, MOBILITY_LAND, mark);
                }
                dx = dx.saturating_add(1);
            }
            dy = dy.saturating_add(1);
        }
    }

    /// Preview shares the same terrain and occupancy walk as a real placement.
    /// The caller supplies its visibility gate so hidden units are not disclosed.
    pub fn placement_cell_clear(
        &self,
        x: i32,
        y: i32,
        water: bool,
        visible: impl Fn(&Unit) -> bool,
    ) -> bool {
        self.foundation_cell(x, y, water, SiteUse::Construction)
            && !self.cell_held_where(x, y, visible)
    }

    fn foundation_cell(&self, x: i32, y: i32, water: bool, usage: SiteUse) -> bool {
        if usage == SiteUse::Authored {
            return self
                .cell_index(x, y)
                .is_some_and(|cell| !self.surfaces || !self.voids[cell]);
        }
        let surface = if water {
            self.structure_water_terrain_ok(x, y)
        } else {
            self.structure_terrain_ok(x, y)
        };
        let construction = matches!(usage, SiteUse::Construction | SiteUse::TriggerConstruction);
        surface
            && (usage == SiteUse::MapObject || self.cell_playable(x, y))
            && (water
                || !construction
                || self.buildable_land_at(x, y, usage == SiteUse::TriggerConstruction))
            && self.terrain_object_mask(x, y).is_none()
    }

    /// Player / expand placement: terrain plus playable mask.
    fn can_place_ignoring(&self, x: i32, y: i32, w: i32, h: i32, ignore_id: Option<u32>) -> bool {
        self.can_place_rect((x, y, w, h), ignore_id, false, SiteUse::Movement)
    }

    fn can_place_water_ignoring(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        ignore_id: Option<u32>,
    ) -> bool {
        self.can_place_rect((x, y, w, h), ignore_id, true, SiteUse::Movement)
    }

    fn can_place_rect(
        &self,
        (x, y, w, h): (i32, i32, i32, i32),
        ignore_id: Option<u32>,
        water: bool,
        usage: SiteUse,
    ) -> bool {
        if !self.rect_extent_ok(x, y, w, h) {
            return false;
        }
        for cy in y..y + h {
            for cx in x..x + w {
                if !self.foundation_cell(cx, cy, water, usage)
                    || self.cell_held_by_other(cx, cy, ignore_id)
                {
                    return false;
                }
            }
        }
        true
    }

    /// Reject non-positive extents, overflow origins, and rectangles that leave the map.
    fn rect_extent_ok(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        // Reject origins that break extent arithmetic.
        if x == i32::MIN || y == i32::MIN {
            return false;
        }
        let Some(x1) = x.checked_add(w) else {
            return false;
        };
        let Some(y1) = y.checked_add(h) else {
            return false;
        };
        x >= 0 && y >= 0 && x1 <= self.width && y1 <= self.height
    }

    /// Land building rules: in-bounds, not blocked, not void, not water.
    fn structure_terrain_ok(&self, x: i32, y: i32) -> bool {
        if !self.in_bounds(x, y) {
            return false;
        }
        let i = self.cell_index(x, y).unwrap();
        if self.blocked[i] {
            return false;
        }
        if self.surfaces && (self.voids[i] || self.water[i]) {
            return false;
        }
        !self
            .terrain_grid()
            .and_then(|g| g.get(x, y))
            .is_some_and(|cell| cell.wall)
    }

    /// Water building rules: explicit surfaces, water cell, non-void, non-blocked.
    fn structure_water_terrain_ok(&self, x: i32, y: i32) -> bool {
        if !self.surfaces || !self.in_bounds(x, y) {
            return false;
        }
        let i = self.cell_index(x, y).unwrap();
        // Blocked cliffs/reefs reject docks even when the cell is marked water.
        self.water[i] && !self.voids[i] && !self.blocked[i]
    }

    /// Whether the footprint of a living building covers the cell.
    pub fn structure_on_cell(&self, x: i32, y: i32) -> bool {
        self.cell_held_where(x, y, |u| u.kind == KIND_BASE)
    }

    /// True when a living ground unit or reserved footprint other than `ignore_id` covers the cell.
    /// Air (`MOBILITY_FLY`) units share the cell with buildings and never block placement/morph.
    fn cell_held_by_other(&self, x: i32, y: i32, ignore_id: Option<u32>) -> bool {
        self.cell_held_where(x, y, |unit| Some(unit.id) != ignore_id)
    }

    fn cell_held_where(&self, x: i32, y: i32, include: impl Fn(&Unit) -> bool) -> bool {
        // Fast path when occ is synced: O(1) for unstacked cells. Only the cells that
        // actually appear in `occ_covered` pay the roster walk — a stack elsewhere must
        // not force every placement probe into a full-table scan.
        if !self.occ_dirty {
            if let Some(c) = self.cell_index(x, y) {
                if self.occ_covered.contains_key(&c) {
                    return self.cell_held_scan(x, y, include);
                }
                let mark = self.occ.get(c).copied().unwrap_or(0);
                if mark == 0 {
                    // The paint pass records every omitted apron cell. A
                    // negative lookup rejects empty ground without probing
                    // every factory. Check current owners on a positive hit.
                    return self.apron_cells.contains_key(&c)
                        && self.apron_held_where(x, y, include);
                }
                let ui = (mark as usize).saturating_sub(1);
                if let Some(u) = self.units.get(ui) {
                    if u.hp <= 0 {
                        return self.apron_held_where(x, y, include);
                    }
                    return include(u) || self.apron_held_where(x, y, include);
                }
                // Stale mark index: fall through to the scan.
            } else {
                return false;
            }
        }
        self.cell_held_scan(x, y, include)
    }

    /// Slow path: walk living units and footprints (dirty occ or this cell is stacked).
    fn cell_held_scan(&self, x: i32, y: i32, include: impl Fn(&Unit) -> bool) -> bool {
        for (i, u) in self.units.iter().enumerate() {
            if u.hp <= 0 {
                continue;
            }
            if let Some(fp) = self.footprint(u.id) {
                if cell_in_footprint(u, fp, x, y) && include(u) {
                    return true;
                }
            } else if u.x == x && u.y == y {
                let mode = self
                    .agents
                    .get(i)
                    .map(|a| a.mobility)
                    .unwrap_or(MOBILITY_LAND);
                if mode != MOBILITY_FLY && include(u) {
                    return true;
                }
            }
        }
        false
    }
}

fn cell_in_footprint(u: &Unit, fp: StructureFootprint, x: i32, y: i32) -> bool {
    x >= u.x && y >= u.y && x < u.x.saturating_add(fp.w) && y < u.y.saturating_add(fp.h)
}

/// Chebyshev distance from a point to an axis-aligned `w×h` footprint at `(bx,by)`.
fn chebyshev_to_rect(px: i32, py: i32, bx: i32, by: i32, w: i32, h: i32) -> i32 {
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

fn morph_kind_allowed(from: u8, to: u8) -> bool {
    matches!((from, to), (KIND_TANK, KIND_BASE) | (KIND_BASE, KIND_TANK))
}

#[cfg(test)]
mod tests;
