//! Global map field simulation: radiation, crates, bridges, overlays, lighting,
//! smudges, and gas clouds.
//!
//! Active gas particles take their turn between weapon dispatch and
//! projectile impact. The field pass then admits new particles. Standalone
//! callers can run both passes with [`Battle::tick_field`].
//!
//! # Main-loop bind points
//!
//! | Phase | Call |
//! |---|---|
//! | Open / rules | [`Battle::set_radiation_rules`], [`Battle::field_configure_crates`], [`Battle::field_set_invuln_ticks`], [`Battle::field_set_powerups`], [`Battle::field_set_lighting`], [`Battle::field_add_overlay`], [`Battle::field_add_smudge`], [`Battle::field_add_bridge`] |
//! | Warhead impact | [`Battle::create_rad_site`] |
//! | Anim / warhead FX | [`Battle::field_spawn_gas`] |
//! | Mission crate | [`Battle::field_spawn_crate`] / [`Battle::field_spawn_random_crate`] |
//! | Cab hut | [`Battle::field_repair_bridge`] |
//! | Per tick | [`Battle::tick_field`] |
//! | After tick | [`Battle::field_drain_crate_grants`], [`Battle::field_drain_gas_events`] |
//! | Cull | [`Battle::field_forget`] |

mod bridges;
mod crates;
mod gas;
mod radiation;
mod rubble;
pub use gas::{GasEmitter, GasProfile, GasSample};
mod walls;

pub use walls::{WallMaterial, WallSite};

use alloc::{collections::BTreeMap, vec::Vec};

use super::{Battle, MOBILITY_FLY, MOBILITY_LAND, TICKS_PER_SECOND};
use crate::map::terrain::{LandKind, OverlayLand};

pub use bridges::{BridgeHead, BridgeKind, BridgePiece, BridgeSite, BridgeSpec, overlay_ids};
pub use crates::{CrateBonuses, CrateGrant, CrateRules, FieldCrate, PowerupKind, PowerupWeight};
pub use radiation::{RadSite, RadiationRules};

/// Leptons per tile (baseline `Coords.LEPTONS_PER_TILE`).
const LEPTONS: i32 = 256;
/// Milliscale lighting channel (1000 = 1.0).
pub type LightMilli = i32;

/// Map ambient lighting (integer milliscale; baseline float MapLighting).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LightingState {
    pub ambient: LightMilli,
    pub red: LightMilli,
    pub green: LightMilli,
    pub blue: LightMilli,
}

impl Default for LightingState {
    fn default() -> Self {
        Self {
            ambient: 1000,
            red: 1000,
            green: 1000,
            blue: 1000,
        }
    }
}

/// Non-bridge overlay cell (wall / misc). Ore stays in match harvest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldOverlay {
    pub x: i16,
    pub y: i16,
    pub overlay_id: u16,
    pub value: u8,
    /// Wall hit points; `0` = non-wall / indestructible marker.
    pub wall_hp: u16,
}

/// Terrain effect resolved at the middle of an animation. Dimensions and
/// timing come from the animation's art, the available marks from the map.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GroundEffect {
    pub crater: bool,
    pub scorch: bool,
    pub big: bool,
    pub wide: bool,
    pub delay: u32,
}

/// Ground smudge (crater / burn).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldSmudge {
    pub x: i16,
    pub y: i16,
    /// Rules row index / name hash (match maps to art).
    pub kind: u16,
    pub width: u8,
    pub height: u8,
    pub crater: bool,
    pub burn: bool,
}

impl FieldSmudge {
    fn cells(self) -> impl Iterator<Item = (i16, i16)> {
        (0..i16::from(self.height)).flat_map(move |dy| {
            (0..i16::from(self.width))
                .map(move |dx| (self.x.saturating_add(dx), self.y.saturating_add(dy)))
        })
    }
}

#[derive(Default)]
struct MarkCatalog {
    width: usize,
    allowed: Vec<bool>,
    rows: Vec<FieldSmudge>,
    candidates: Vec<FieldSmudge>,
}

impl MarkCatalog {
    fn accepts(&self, x: usize, y: usize) -> bool {
        x < self.width
            && self
                .allowed
                .get(y.saturating_mul(self.width).saturating_add(x))
                == Some(&true)
    }
}

/// Gas particle (BehavesLike=gas).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct GasParticle {
    id: u32,
    x_lep: i32,
    y_lep: i32,
    z_lep: i32,
    drift_x: i8,
    drift_y: i8,
    drift_z: i8,
    remaining: u16,
    damage_left: u16,
    damage_period: u16,
    damage: u16,
    state: u8,
    lifetime: u16,
    profile: Option<u16>,
}

/// Presentation pulse for gas (match / HUD).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GasParticleView {
    pub id: u32,
    pub x_lep: i32,
    pub y_lep: i32,
    pub z_lep: i32,
    pub frame: u8,
    pub expired: bool,
}

/// Timing for a finite death sequence. All offsets are in simulation ticks.
/// Only the interval between the authored loop boundaries is repeated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeathSequence {
    frames: u32,
    step: u32,
    start: u32,
    span: u32,
    extra: u32,
}

impl DeathSequence {
    pub fn new(frames: u32, step: u32, start: u32, end: u32, passes: u32) -> Self {
        let step = step.max(1);
        let start = start.min(frames);
        let span = end.min(frames).saturating_sub(start).saturating_mul(step);
        let extra = span.saturating_mul(passes.saturating_sub(1));
        Self {
            frames,
            step,
            start: start.saturating_mul(step),
            span,
            extra,
        }
    }

    pub fn duration(self) -> u32 {
        self.frames
            .saturating_mul(self.step)
            .saturating_add(self.extra)
    }

    pub fn image_age(self, elapsed: u32) -> u32 {
        if elapsed < self.start || self.extra == 0 {
            elapsed
        } else if elapsed - self.start < self.extra {
            self.start + (elapsed - self.start) % self.span
        } else {
            elapsed - self.extra
        }
    }
}

#[derive(Clone, Copy)]
struct GasPending {
    animation: u64,
    contact_age: u32,
    tick: u32,
    count: u16,
    profile: Option<u16>,
    mark: Option<GroundEffect>,
    x_lep: i32,
    y_lep: i32,
    z_lep: i32,
    damage: u16,
    period: u16,
    lifetime: u16,
}

/// Shared field globals placeholder (cross-card hooks).
#[derive(Clone, Copy, Debug, Default)]
pub struct FieldGlobals {
    pub ambient_change_rate_1000: u16,
    pub ambient_change_step_1000: u16,
}

/// Continuous field tables. Empty vecs allocate nothing on ordinary maps.
#[derive(Default)]
pub(super) struct Field {
    radiation: radiation::Radiation,
    rubble: rubble::Rubble,
    crates: crates::Crates,
    bridges: bridges::Bridges,
    // Keep insertion order for presentation, with sparse indices for map loading.
    overlays: Vec<FieldOverlay>,
    overlay_at: BTreeMap<(i16, i16), usize>,
    /// Authored segments keep their original artwork and opening house.
    map_walls: BTreeMap<(i16, i16), (u8, Option<u32>)>,
    /// Additional player-built segments, keyed by row for viewport queries.
    wall_owners: BTreeMap<(i16, i16), u8>,
    wall_types: Vec<WallMaterial>,
    overlay_land: Vec<Option<OverlayLand>>,
    live_walls: usize,
    smudge_at: BTreeMap<(i16, i16), usize>,
    smudges: Vec<FieldSmudge>,
    mark_catalog: MarkCatalog,
    gas: Vec<GasParticle>,
    gas_pending: Vec<GasPending>,
    gas_events: Vec<GasParticleView>,
    next_gas_id: u32,
    lighting: LightingState,
    target_ambient: Option<LightMilli>,
    target_red: Option<LightMilli>,
    target_green: Option<LightMilli>,
    target_blue: Option<LightMilli>,
    ambient_wait: Option<u16>,
    globals: FieldGlobals,
    gas_profiles: Vec<GasProfile>,
    gas_emitters: Vec<Option<GasEmitter>>,
    death_marks: Vec<Option<GroundEffect>>,
    death_sequences: Vec<DeathSequence>,
    /// Reused ground-occupant ids for one cell (radiation / gas / crates).
    pub(super) cell_scratch: Vec<u32>,
    /// Reused accumulator when walking a small cell radius.
    radius_scratch: Vec<u32>,
}

impl Field {
    pub(super) fn overlay_blocks_crate(&self, x: i32, y: i32) -> bool {
        let (Ok(x), Ok(y)) = (i16::try_from(x), i16::try_from(y)) else {
            return false;
        };
        self.overlay_at.contains_key(&(x, y))
            || self.bridges.piece_at(i32::from(x), i32::from(y)).is_some()
    }
}

impl Battle {
    /// Advance all field subsystems one tick. Empty tables are O(1).
    pub fn tick_field(&mut self) {
        self.tick_radiation(self.field.radiation.step.saturating_add(1));
        self.visit_live_gas();
        self.settle_field();
    }

    pub(super) fn settle_field(&mut self) {
        self.tick_rad_deployers();
        self.tick_crates();
        self.tick_bridges();
        self.tick_lighting();
        self.admit_field_gas();
    }

    /// Living ground-layer occupants at `(x, y)`, including the covered under-stack
    /// and every infantry sub-cell holder. Writes stable sorted unique ids into `out`
    /// (cleared first). No full-army walk.
    pub(crate) fn collect_ground_at_cell(&self, x: i32, y: i32, out: &mut Vec<u32>) {
        out.clear();
        self.visit_ground_marks(x, y, |i| out.push(self.units[i].id));
        out.sort_unstable();
        out.dedup();
    }

    /// Front to back, then infantry spots. A visible mark can also own
    /// a spot, so callers collecting a set must remove duplicates.
    pub(super) fn visit_ground_marks(&self, x: i32, y: i32, mut visit: impl FnMut(usize)) {
        let Some(ci) = self.cell_index(x, y) else {
            return;
        };
        let mut mark = |entry: u32| {
            if let Some(i) = entry.checked_sub(1).map(|n| n as usize)
                && self.units.get(i).is_some_and(|unit| unit.hp > 0)
            {
                visit(i);
            }
        };
        let top = self.layer_mark(ci, MOBILITY_LAND);
        mark(top);
        if let Some(&prev) = self.occ_covered.get(&ci) {
            mark(prev);
        }
        if let Some(column) = self.vehicle_columns.get(&ci) {
            for &entry in column.iter().rev().skip(2) {
                mark(entry);
            }
        }
        if let Some(slots) = self.occ_subs.sub_slots(x, y) {
            for &id in slots.slots().iter().chain(self.crowded_door(ci)) {
                if id != 0
                    && let Some(i) = self.index_of(id)
                    && i as u32 + 1 != top
                    && self.units[i].hp > 0
                {
                    visit(i);
                }
            }
        }
    }

    #[inline]
    pub(super) fn crowded_door(&self, cell: usize) -> &[u32] {
        if self.door_crowds.is_empty() {
            return &[];
        }
        self.door_crowds.get(&cell).map_or(&[], Vec::as_slice)
    }

    /// Take a stable snapshot before a crush changes this cell's occupancy.
    /// Two solid marks and five spots fit on the stack for ordinary traffic.
    pub(super) fn crush_targets<'a>(
        &self,
        cell: usize,
        upper: bool,
        marks: [Option<usize>; 2],
        except: u32,
        local: &'a mut [usize; 7],
    ) -> alloc::borrow::Cow<'a, [usize]> {
        let (x, y) = self.cell_xy(cell);
        let slots = if upper {
            self.deck_traffic.get(&cell).map(|d| &d.slots)
        } else {
            self.occ_subs.sub_slots(x, y)
        };
        let infantry = (0..5).map(|slot| slots?.get(slot).and_then(|id| self.index_of(id)));
        let mut count = 0;
        let eligible = |&i: &usize| {
            self.units
                .get(i)
                .is_some_and(|u| u.hp > 0 && u.id != except)
        };
        for i in marks.into_iter().chain(infantry).flatten().filter(eligible) {
            if !local[..count].contains(&i) {
                local[count] = i;
                count += 1;
            }
        }
        let local = &mut local[..count];
        let extra = self.crowded_door(cell);
        if !upper && !extra.is_empty() {
            let mut all = Vec::with_capacity(count + extra.len());
            all.extend_from_slice(local);
            all.extend(
                extra
                    .iter()
                    .filter_map(|&id| self.index_of(id))
                    .filter(eligible),
            );
            all.sort_unstable();
            all.dedup();
            return alloc::borrow::Cow::Owned(all);
        }
        local.sort_unstable();
        alloc::borrow::Cow::Borrowed(local)
    }

    /// Collect once per occupied unit even when a footprint spans many cells.
    fn collect_ground_square(&mut self, x: i32, y: i32, radius: u8, ids: &mut Vec<u32>) {
        let r = i32::from(radius);
        let mut cell_buf = core::mem::take(&mut self.field.cell_scratch);
        ids.clear();
        let left = x.saturating_sub(r).max(0);
        let right = x.saturating_add(r).min(self.width.saturating_sub(1));
        let top = y.saturating_sub(r).max(0);
        let bottom = y.saturating_add(r).min(self.height.saturating_sub(1));
        for cy in top..=bottom {
            for cx in left..=right {
                self.collect_ground_at_cell(cx, cy, &mut cell_buf);
                ids.extend_from_slice(&cell_buf);
            }
        }
        self.field.cell_scratch = cell_buf;
        ids.sort_unstable();
        ids.dedup();
    }

    /// Ground + covered + air occupants at `(x, y)` (detection / multi-layer targets).
    pub(crate) fn collect_layers_at_cell(&self, x: i32, y: i32, out: &mut Vec<u32>) {
        self.collect_ground_at_cell(x, y, out);
        let Some(ci) = self.cell_index(x, y) else {
            return;
        };
        let before = out.len();
        push_occ_mark(self, self.layer_mark(ci, MOBILITY_FLY), out);
        if let Some(stack) = self.air_transit.get(&ci) {
            for &mark in stack {
                push_occ_mark(self, mark, out);
            }
        }
        if out.len() != before {
            out.sort_unstable();
            out.dedup();
        }
    }

    /// Drop per-unit field rows when a unit leaves the battle.
    pub fn field_forget(&mut self, id: u32) {
        self.field.radiation.forget_unit(id);
        self.forget_burst_tail(id);
        self.airfield.forget(id);
    }

    /// Replace ambient-change globals (rate/step in milliscale).
    pub fn field_set_globals(&mut self, globals: FieldGlobals) {
        self.field.globals = globals;
    }

    pub fn field_globals(&self) -> FieldGlobals {
        self.field.globals
    }

    // --- Lighting -----------------------------------------------------------

    /// Snap current channels like MapLightingTrait.setLighting.
    /// Pending ambient / RGB targets and the shared wait counter stay intact so a
    /// scripted fade can continue after an ion-storm profile snap.
    pub fn field_set_lighting(&mut self, lighting: LightingState) {
        self.field.lighting = lighting;
    }

    pub fn field_lighting(&self) -> LightingState {
        self.field.lighting
    }

    /// True while any ambient / RGB channel still has a pending target.
    pub fn field_lighting_pending(&self) -> bool {
        self.field.target_ambient.is_some()
            || self.field.target_red.is_some()
            || self.field.target_green.is_some()
            || self.field.target_blue.is_some()
    }

    /// Begin a stepped ambient transition (mission SetAmbient*).
    pub fn field_set_target_ambient(&mut self, ambient: LightMilli) {
        self.field.target_ambient = Some(ambient);
    }

    pub fn field_set_target_red(&mut self, red: LightMilli) {
        self.field.target_red = Some(red);
    }

    pub fn field_set_target_green(&mut self, green: LightMilli) {
        self.field.target_green = Some(green);
    }

    pub fn field_set_target_blue(&mut self, blue: LightMilli) {
        self.field.target_blue = Some(blue);
    }

    fn tick_lighting(&mut self) {
        if self.field.target_ambient.is_none()
            && self.field.target_red.is_none()
            && self.field.target_green.is_none()
            && self.field.target_blue.is_none()
        {
            return;
        }
        let rate = self.field.globals.ambient_change_rate_1000;
        let step = self.field.globals.ambient_change_step_1000.max(1);
        if self.field.ambient_wait.is_none() {
            // 60 * BASE_TICKS * rate_1000 / 1000
            let wait = (60 * TICKS_PER_SECOND * u32::from(rate)) / 1000;
            self.field.ambient_wait = Some(wait.min(u32::from(u16::MAX)) as u16);
        }
        if let Some(w) = self.field.ambient_wait
            && w > 0
        {
            self.field.ambient_wait = Some(w - 1);
            return;
        }
        self.field.ambient_wait = None;
        step_channel(
            &mut self.field.lighting.ambient,
            &mut self.field.target_ambient,
            step,
        );
        step_channel(
            &mut self.field.lighting.red,
            &mut self.field.target_red,
            step,
        );
        step_channel(
            &mut self.field.lighting.green,
            &mut self.field.target_green,
            step,
        );
        step_channel(
            &mut self.field.lighting.blue,
            &mut self.field.target_blue,
            step,
        );
    }

    // --- Overlays -----------------------------------------------------------

    pub fn field_overlay_at(&self, x: i32, y: i32) -> Option<&FieldOverlay> {
        let key = (i16::try_from(x).ok()?, i16::try_from(y).ok()?);
        self.field.overlays.get(*self.field.overlay_at.get(&key)?)
    }

    pub fn bind_overlay_land(&mut self, land: &[Option<OverlayLand>]) {
        self.field.overlay_land.clear();
        self.field.overlay_land.extend_from_slice(land);
    }

    fn overlay_land(&self, id: u16) -> Option<OverlayLand> {
        self.field
            .overlay_land
            .get(usize::from(id))
            .copied()
            .flatten()
    }

    fn apply_overlay_land(&mut self, x: i16, y: i16, land: Option<OverlayLand>) {
        if let Some(mut grid) = self.terrain_grid_mut()
            && let Some(mut cell) = grid.get_mut(i32::from(x), i32::from(y))
        {
            let next = match land {
                Some(OverlayLand::Replace(kind)) => kind,
                _ => LandKind::from_terrain_byte(cell.terrain),
            };
            cell.travel_land = match land {
                Some(OverlayLand::Travel(kind)) => Some(kind),
                _ => None,
            };
            if next == cell.land {
                return;
            }
            cell.land = next;
        } else {
            return;
        }
        self.invalidate_construction();
    }

    /// Upsert a non-bridge overlay cell.
    pub fn field_add_overlay(&mut self, overlay: FieldOverlay) -> bool {
        self.field_add_overlay_with_crushability(overlay, false)
    }

    /// Apply the authored wall material in the same edit as its health.
    pub fn field_add_overlay_with_crushability(
        &mut self,
        overlay: FieldOverlay,
        crushable: bool,
    ) -> bool {
        if !self.in_bounds(i32::from(overlay.x), i32::from(overlay.y)) {
            return false;
        }
        let key = (overlay.x, overlay.y);
        let (previous_hp, old_land) = if let Some(&i) = self.field.overlay_at.get(&key) {
            let old = core::mem::replace(&mut self.field.overlays[i], overlay);
            if overlay.overlay_id != old.overlay_id {
                self.forget_rubble(old);
                self.note_rubble(overlay.overlay_id);
            }
            if old.wall_hp > 0 {
                self.field.detach_wall(old);
            }
            (old.wall_hp, self.overlay_land(old.overlay_id))
        } else {
            self.field.overlay_at.insert(key, self.field.overlays.len());
            self.field.overlays.push(overlay);
            self.note_rubble(overlay.overlay_id);
            (0, None)
        };
        if overlay.wall_hp > 0 || previous_hp > 0 {
            self.field.live_walls += usize::from(overlay.wall_hp > 0);
            self.field.live_walls -= usize::from(previous_hp > 0);
            let _ = self.set_terrain_wall_with_crushability(
                i32::from(overlay.x),
                i32::from(overlay.y),
                overlay.wall_hp,
                crushable,
            );
        }
        let land = self.overlay_land(overlay.overlay_id);
        if overlay.wall_hp == 0 && old_land != land {
            self.apply_overlay_land(overlay.x, overlay.y, land);
        }
        true
    }

    pub fn field_overlays(&self) -> &[FieldOverlay] {
        &self.field.overlays
    }

    /// Remove overlay at cell (also clears wall when present).
    pub fn field_clear_overlay(&mut self, x: i32, y: i32) -> bool {
        let (Ok(sx), Ok(sy)) = (i16::try_from(x), i16::try_from(y)) else {
            return false;
        };
        let Some(wall) = self.remove_overlay_record(sx, sy, false) else {
            return false;
        };
        if wall {
            let _ = self.set_terrain_wall(x, y, 0);
        }
        true
    }

    /// The terrain was already removed. Do not bump its generation twice
    /// or discard another overlay at the same map coordinate.
    pub(super) fn remove_destroyed_wall(&mut self, x: i32, y: i32) {
        if let (Ok(x), Ok(y)) = (i16::try_from(x), i16::try_from(y)) {
            self.remove_overlay_record(x, y, true);
        }
    }

    fn remove_overlay_record(&mut self, x: i16, y: i16, wall_only: bool) -> Option<bool> {
        let entry = self.field.overlay_at.entry((x, y));
        let alloc::collections::btree_map::Entry::Occupied(entry) = entry else {
            return None;
        };
        let wall = self.field.overlays[*entry.get()].wall_hp > 0;
        if wall_only && !wall {
            return None;
        }
        let i = entry.remove();
        let old = self.field.overlays.swap_remove(i);
        self.forget_rubble(old);
        if self.overlay_land(old.overlay_id).is_some() {
            self.apply_overlay_land(x, y, None);
        }
        // The moved tail can be one of the neighbors about to be retiled.
        // Publish its new index before any lookup, even for mixed overlays.
        if let Some(moved) = self.field.overlays.get(i) {
            self.field.overlay_at.insert((moved.x, moved.y), i);
        }
        if wall {
            self.field.live_walls -= 1;
            self.field.detach_wall(old);
        }
        Some(wall)
    }

    // --- Smudges ------------------------------------------------------------

    /// Install the scenario's terrain mask and ordered mark types without
    /// disturbing marks already placed by the map or restored from a save.
    pub fn field_configure_marks(
        &mut self,
        width: usize,
        allowed: Vec<bool>,
        rows: Vec<FieldSmudge>,
    ) {
        self.field.mark_catalog = MarkCatalog {
            width,
            allowed,
            candidates: Vec::with_capacity(rows.len()),
            rows,
        };
    }

    /// Resolve a mark when its source reaches the ground. A large mark can
    /// lie under a structure. A wide impact accepts all sizes. In either
    /// case, size is a preference among legal footprints of the same family.
    pub fn field_resolve_mark(
        &mut self,
        x: i32,
        y: i32,
        burn: bool,
        large: bool,
        wide: bool,
    ) -> bool {
        let (Ok(x), Ok(y)) = (i16::try_from(x), i16::try_from(y)) else {
            return false;
        };
        if !self.field.mark_catalog.accepts(x as usize, y as usize) {
            return false;
        }
        let mut candidates = core::mem::take(&mut self.field.mark_catalog.candidates);
        candidates.clear();
        let mut preferred = false;
        let mut previous = None;
        for index in 0..self.field.mark_catalog.rows.len() {
            let row = self.field.mark_catalog.rows[index];
            if !(if burn { row.burn } else { row.crater }) {
                continue;
            }
            let fits = if large {
                row.width > 1 && row.height > 1
            } else {
                wide || (row.width == 1 && row.height == 1)
            };
            if preferred && !fits {
                continue;
            }
            let mark = FieldSmudge { x, y, ..row };
            // Adjacent variants normally share a footprint. Check it once
            // while preserving catalog order, including custom mixed sizes.
            let size = (row.width, row.height);
            let clear = match previous {
                Some((last, clear)) if last == size => clear,
                _ => self.mark_footprint_clear(mark, large),
            };
            previous = Some((size, clear));
            if !clear {
                continue;
            }
            if fits && !preferred {
                preferred = true;
                candidates.clear();
            }
            candidates.push(mark);
        }
        let pick = self.field_choose_mark(&candidates);
        self.field.mark_catalog.candidates = candidates;
        pick.is_some_and(|mark| self.field_add_smudge(mark))
    }

    /// Resolve a mixed scorch/crater animation once, before looking at the
    /// ground or at the number of usable art variants.
    pub fn field_mark_is_burn(&mut self, scorch: bool, crater: bool) -> bool {
        const HIGHEST: u32 = i32::MAX as u32 - 1;
        scorch && (!crater || self.scenario_rng.range(0..=HIGHEST) <= HIGHEST / 2)
    }

    pub fn field_apply_ground_effect(&mut self, x: i32, y: i32, effect: GroundEffect) -> bool {
        if !effect.scorch && !effect.crater {
            return false;
        }
        let burn = self.field_mark_is_burn(effect.scorch, effect.crater);
        self.field_resolve_mark(x, y, burn, !burn && effect.big, effect.wide)
    }

    /// Only the filtered, placeable list participates in the scenario draw.
    /// Empty and single-entry lists leave the next combat roll untouched.
    pub fn field_choose_mark(&mut self, candidates: &[FieldSmudge]) -> Option<FieldSmudge> {
        let last = u32::try_from(candidates.len().checked_sub(1)?).ok()?;
        Some(candidates[self.scenario_rng.range(0..=last) as usize])
    }

    // Only newly laid foundations clear the terrain. A partial overlap
    // consumes the whole mark, including cells outside the footprint.
    pub(super) fn clear_foundation_marks(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let field = &mut self.field;
        if field.smudges.is_empty() {
            return;
        }
        for row in y..y + h {
            for col in x..x + w {
                let (Ok(cx), Ok(cy)) = (i16::try_from(col), i16::try_from(row)) else {
                    continue;
                };
                let Some(&index) = field.smudge_at.get(&(cx, cy)) else {
                    continue;
                };
                let removed = field.smudges.swap_remove(index);
                for cell in removed.cells() {
                    field.smudge_at.remove(&cell);
                }
                if let Some(moved) = field.smudges.get(index) {
                    for cell in moved.cells() {
                        *field.smudge_at.get_mut(&cell).expect("indexed smudge") = index;
                    }
                }
            }
        }
    }

    pub fn field_add_smudge(&mut self, smudge: FieldSmudge) -> bool {
        if smudge.width == 0
            || smudge.height == 0
            || !self.in_bounds(i32::from(smudge.x), i32::from(smudge.y))
            || !self.in_bounds(
                i32::from(smudge.x) + i32::from(smudge.width) - 1,
                i32::from(smudge.y) + i32::from(smudge.height) - 1,
            )
        {
            return false;
        }
        let key = (smudge.x, smudge.y);
        let existing = self.field.smudge_at.get(&key).copied();
        if smudge.cells().any(|cell| {
            self.field
                .smudge_at
                .get(&cell)
                .is_some_and(|&i| Some(i) != existing)
        }) {
            return false;
        }
        let i = if let Some(i) = existing {
            let old = self.field.smudges[i];
            if (old.x, old.y) != key {
                return false;
            }
            for cell in old.cells() {
                self.field.smudge_at.remove(&cell);
            }
            self.field.smudges[i] = smudge;
            i
        } else {
            self.field.smudges.push(smudge);
            self.field.smudges.len() - 1
        };
        for cell in smudge.cells() {
            self.field.smudge_at.insert(cell, i);
        }
        true
    }

    /// A contact may add a mark only to bare ground. An existing mark and
    /// any multi-cell extension have equal priority over a later explosion.
    pub fn field_can_place_mark(&mut self, mark: FieldSmudge) -> bool {
        self.mark_footprint_clear(mark, false)
    }

    fn mark_footprint_clear(&mut self, mark: FieldSmudge, under_structure: bool) -> bool {
        if !(mark.crater || mark.burn) || mark.width == 0 || mark.height == 0 {
            return false;
        }
        if !under_structure {
            self.ensure_occupancy();
        }
        for dy in 0..mark.height {
            for dx in 0..mark.width {
                let x = i32::from(mark.x) + i32::from(dx);
                let y = i32::from(mark.y) + i32::from(dy);
                if !self.in_bounds(x, y)
                    || (self.field.mark_catalog.width != 0
                        && !self.field.mark_catalog.accepts(x as usize, y as usize))
                    || self.field.overlay_blocks_crate(x, y)
                    || self.field.smudge_at.contains_key(&(x as i16, y as i16))
                {
                    return false;
                }
                if under_structure {
                    continue;
                }
                let mut ids = core::mem::take(&mut self.field.cell_scratch);
                self.collect_ground_at_cell(x, y, &mut ids);
                let blocked = ids.iter().any(|&id| {
                    self.index_of(id).is_some_and(|i| {
                        self.units[i].kind == super::KIND_BASE && self.units[i].hp > 0
                    })
                });
                self.field.cell_scratch = ids;
                if blocked {
                    return false;
                }
            }
        }
        true
    }

    pub fn field_place_mark(&mut self, mark: FieldSmudge) -> bool {
        self.field_can_place_mark(mark) && self.field_add_smudge(mark)
    }

    pub fn field_smudges(&self) -> &[FieldSmudge] {
        &self.field.smudges
    }

    /// Mission ClearAllSmudges.
    pub fn field_clear_smudges(&mut self) {
        self.field.smudges.clear();
        self.field.smudge_at.clear();
    }

    // --- Gas clouds ---------------------------------------------------------

    /// Release a cloud of gas at the centre of a cell in this step.
    pub fn field_spawn_gas(
        &mut self,
        x: i32,
        y: i32,
        count: u8,
        damage: u16,
        damage_period: u16,
        lifetime: u16,
    ) -> bool {
        if !self.in_bounds(x, y) || count == 0 {
            return false;
        }
        self.field.gas_pending.push(GasPending {
            animation: 0,
            contact_age: 0,
            tick: self.tick,
            count: u16::from(count),
            mark: None,
            damage,
            period: damage_period.max(1),
            lifetime: lifetime.max(1),
            profile: None,
            x_lep: x.saturating_mul(LEPTONS) + LEPTONS / 2,
            y_lep: y.saturating_mul(LEPTONS) + LEPTONS / 2,
            z_lep: 8,
        });
        true
    }

    fn push_gas_event(&mut self, p: &GasParticle, expired: bool) {
        self.field.gas_events.push(GasParticleView {
            id: p.id,
            x_lep: p.x_lep,
            y_lep: p.y_lep,
            z_lep: p.z_lep,
            frame: p.state,
            expired,
        });
    }

    /// Drain gas presentation pulses since last drain.
    pub fn field_drain_gas_events(&mut self, out: &mut Vec<GasParticleView>) {
        out.append(&mut self.field.gas_events);
    }
}

fn push_occ_mark(battle: &Battle, mark: u32, out: &mut Vec<u32>) {
    if mark == 0 {
        return;
    }
    let ui = mark.saturating_sub(1) as usize;
    if ui < battle.units.len() && battle.units[ui].hp > 0 {
        let id = battle.units[ui].id;
        if !out.contains(&id) {
            out.push(id);
        }
    }
}

fn step_channel(cur: &mut LightMilli, target: &mut Option<LightMilli>, step: u16) {
    let Some(t) = *target else {
        return;
    };
    let diff = t - *cur;
    if diff == 0 {
        *target = None;
        return;
    }
    let step = i32::from(step);
    let delta = if diff > 0 {
        diff.min(step)
    } else {
        diff.max(-step)
    };
    *cur += delta;
    if *cur == t {
        *target = None;
    }
}

#[cfg(test)]
mod tests;
