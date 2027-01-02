//! Explored-cell shroud for one battle session (FogOfWar=no: explored stays lit).
//! Encodes base64 only when a DTO is requested after a revision change.
//!
//! Multi-faction fog: [`VisionBank`] owns one [`VisionState`] per combatant side.
//! Explored cells use a contiguous LSB-first bit plane. Disk reveal paints
//! per-row bit spans (already-lit spans are mask checks only). Shared-vision
//! merge runs only on alliance form — never a per-frame full copy.
//!
//! Powered shroud fields share a site list across all viewers.
//!
//! # Upstream registration
//!
//! - Keep `mod vision;` in `battle.rs` (already present).
//! - Snapshot / attack gates use [`detection::visible_at`].
//! - After tick: [`detection::collect_bridge_repairs`] and field refresh before live sight.
//! - On alliance form: [`VisionBank::sync_shared`] or [`VisionState::merge_explored_from`].
//! - On AllyReveal (diplomacy / birth / capture): [`VisionState::reveal_building`] /
//!   [`VisionBank::reveal_building_for`] gated by [`ally_reveal_applies`].

mod broadcast;
pub(super) use broadcast::Broadcasts;
mod detection;
pub(super) use detection::visible_at;

pub use detection::{BridgeRepairCue, SensorCue, ally_reveal_applies, collect_bridge_repairs};

use base64::Engine;
use serde::Serialize;
use std::sync::{Arc, OnceLock};

use crate::mission::SightEffect;

const SIDE_PLAYER: u8 = 0;
const SIDE_ALLY: u8 = 2;
const DEFAULT_SIGHT: u16 = 1;

/// Wire DTO attached to every shroud-enabled battle response.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct VisionDto {
    pub width: i32,
    pub height: i32,
    pub revision: u32,
    pub bits: VisionBits,
}

/// Immutable plate shared by all local consumers of one revision. The wire
/// representation is materialized only for a text or serialization request.
#[derive(Debug, Clone)]
pub struct VisionBits(Arc<PlaneSnapshot>);

#[derive(Debug)]
struct PlaneSnapshot {
    bytes: Box<[u8]>,
    encoded: OnceLock<String>,
}

impl VisionBits {
    pub fn packed(&self) -> &[u8] {
        &self.0.bytes
    }

    pub fn as_str(&self) -> &str {
        self.0
            .encoded
            .get_or_init(|| encode_explored_bytes(self.packed()))
    }
}

impl std::ops::Deref for VisionBits {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq for VisionBits {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.packed() == other.packed()
    }
}

impl Eq for VisionBits {}

impl Serialize for VisionBits {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// One living friendly (player / vision-sharing ally) that can uncover cells.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SightSource {
    pub x: i32,
    pub y: i32,
    pub radius: i32,
    pub footprint_w: i32,
    pub footprint_h: i32,
}

impl SightSource {
    /// A building's foundation affects occupancy, not the number of observers.
    pub(super) fn observer(x: i32, y: i32, radius: i32) -> Self {
        Self {
            x,
            y,
            radius,
            footprint_w: 1,
            footprint_h: 1,
        }
    }
}

/// Contiguous explored bit plane (row-major, LSB-first within each byte).
/// Layout matches the wire encoding so DTO encode is a straight base64.
#[derive(Clone, Debug)]
struct ExploredPlane {
    width: i32,
    height: i32,
    bytes: Vec<u8>,
    /// Once a disk reveals the whole map, further reveals are free until a clear.
    known_full: bool,
}

impl ExploredPlane {
    fn new(width: i32, height: i32) -> Self {
        let cells = cells_len(width, height);
        Self {
            width,
            height,
            bytes: vec![0u8; cells.div_ceil(8)],
            known_full: false,
        }
    }

    fn cells(&self) -> usize {
        cells_len(self.width, self.height)
    }

    fn get(&self, index: usize) -> bool {
        let Some(byte) = self.bytes.get(index / 8) else {
            return false;
        };
        (byte >> (index % 8)) & 1 != 0
    }

    /// Returns whether the stored bit changed.
    fn set(&mut self, index: usize, value: bool) -> bool {
        let Some(byte) = self.bytes.get_mut(index / 8) else {
            return false;
        };
        let mask = 1u8 << (index % 8);
        let was = (*byte & mask) != 0;
        if value {
            *byte |= mask;
        } else {
            *byte &= !mask;
            self.known_full = false;
        }
        was != value
    }

    fn clear_padding(&mut self) {
        let cells = self.cells();
        let rem = cells % 8;
        if rem == 0 {
            return;
        }
        if let Some(last) = self.bytes.last_mut() {
            let keep = (1u8 << rem) - 1;
            *last &= keep;
        }
    }

    fn fill_all(&mut self, value: bool) -> bool {
        if self.bytes.is_empty() {
            return false;
        }
        if value {
            if self.known_full {
                return false;
            }
            self.known_full = true;
            if self.all_eq(true) {
                return false;
            }
            self.bytes.fill(0xFF);
            self.clear_padding();
            true
        } else if self.bytes.iter().any(|&b| b != 0) {
            self.bytes.fill(0);
            self.known_full = false;
            true
        } else {
            false
        }
    }

    fn or_from(&mut self, other: &ExploredPlane) -> bool {
        if self.width != other.width || self.height != other.height {
            return false;
        }
        let mut changed = false;
        for (dst, &src) in self.bytes.iter_mut().zip(other.bytes.iter()) {
            let next = *dst | src;
            if next != *dst {
                *dst = next;
                changed = true;
            }
        }
        changed
    }

    fn all_eq(&self, value: bool) -> bool {
        let cells = self.cells();
        for i in 0..cells {
            if self.get(i) != value {
                return false;
            }
        }
        true
    }

    /// OR bits in inclusive index range `[start, end]`. Already-set spans are a
    /// cheap mask check (no write) — the stationary-sight hot path.
    fn or_span(&mut self, start: usize, end: usize) -> bool {
        self.apply_span(start, end, true)
    }

    /// Clear bits in inclusive index range `[start, end]`.
    fn clear_span(&mut self, start: usize, end: usize) -> bool {
        self.apply_span(start, end, false)
    }

    fn apply_span(&mut self, start: usize, end: usize, value: bool) -> bool {
        let cells = self.cells();
        if self.bytes.is_empty() || start >= cells {
            return false;
        }
        let end = end.min(cells - 1);
        if end < start {
            return false;
        }
        if !value {
            self.known_full = false;
        }
        let mut changed = false;
        let mut i = start;
        while i <= end {
            let byte_i = i / 8;
            let bit = i % 8;
            let Some(byte) = self.bytes.get_mut(byte_i) else {
                break;
            };
            let n = (8 - bit).min(end - i + 1);
            let mask = if n == 8 {
                0xFFu8
            } else {
                ((1u8 << n) - 1) << bit
            };
            if value {
                if (*byte & mask) != mask {
                    *byte |= mask;
                    changed = true;
                }
            } else if (*byte & mask) != 0 {
                *byte &= !mask;
                changed = true;
            }
            i += n;
        }
        changed
    }
}

/// Session-local explored map. Does not touch sim state.
#[derive(Clone)]
pub struct VisionState {
    width: i32,
    height: i32,
    explored: ExploredPlane,
    /// Sparse contacts since the last map sweep. Permanent discovery and
    /// shared exploration must never inherit these short-lived bits.
    exposed: std::collections::BTreeSet<usize>,
    revision: u32,
    painted: Vec<SightSource>,
    snapshot: OnceLock<VisionBits>,
}

mod satellite;
pub(super) use satellite::SatelliteSight;
mod screen;
pub(super) use screen::ScreenSight;

/// Per-combatant fog layers (MapShroudTrait.shroudByPlayer).
/// Sorted by side; refresh mutates one layer in place — no per-frame clone.
#[derive(Clone)]
pub struct VisionBank {
    width: i32,
    height: i32,
    /// `(side, state)` sorted by side ascending.
    layers: Vec<(u8, VisionState)>,
    /// Reused byte buffer for shared-vision OR / copy.
    merge_scratch: Vec<u8>,
    /// Powered sites in unit id order, independent of the selected house.
    gap_sites: Vec<satellite::Gap>,
}

impl VisionBank {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            layers: Vec::new(),
            merge_scratch: Vec::new(),
            gap_sites: Vec::new(),
        }
    }

    /// Ensure a fog layer exists for `side` (combatant init).
    pub fn ensure(&mut self, side: u8) -> &mut VisionState {
        match self.layers.binary_search_by_key(&side, |e| e.0) {
            Ok(i) => &mut self.layers[i].1,
            Err(i) => {
                self.layers
                    .insert(i, (side, VisionState::new(self.width, self.height)));
                &mut self.layers[i].1
            }
        }
    }

    pub fn get(&self, side: u8) -> Option<&VisionState> {
        self.layers
            .binary_search_by_key(&side, |e| e.0)
            .ok()
            .map(|i| &self.layers[i].1)
    }

    pub fn get_mut(&mut self, side: u8) -> Option<&mut VisionState> {
        match self.layers.binary_search_by_key(&side, |e| e.0) {
            Ok(i) => Some(&mut self.layers[i].1),
            Err(_) => None,
        }
    }

    /// Refresh one side from live sight sources (in place).
    pub fn refresh_side(&mut self, side: u8, sources: &[SightSource]) {
        if let Some(v) = self.get_mut(side) {
            v.refresh_from(sources);
        }
    }

    /// Shared-vision merge for `viewer` with peers that currently share sight.
    /// Unions peer explored into viewer, then copies the union back to peers
    /// (MapShroudTrait.syncSharedVisionShrouds). Only call on alliance change.
    pub fn sync_shared(&mut self, viewer: u8, peers: &[u8]) -> bool {
        self.ensure(viewer);
        for &p in peers {
            if p != viewer {
                self.ensure(p);
            }
        }
        let viewer_i = match self.layers.binary_search_by_key(&viewer, |e| e.0) {
            Ok(i) => i,
            Err(_) => return false,
        };
        // Scratch holds the union bit plane — no full VisionState clone.
        self.merge_scratch.clear();
        self.merge_scratch
            .extend_from_slice(&self.layers[viewer_i].1.explored.bytes);
        for &p in peers {
            if p == viewer {
                continue;
            }
            let Ok(pi) = self.layers.binary_search_by_key(&p, |e| e.0) else {
                continue;
            };
            let src = &self.layers[pi].1.explored.bytes;
            if src.len() != self.merge_scratch.len() {
                continue;
            }
            for (d, &s) in self.merge_scratch.iter_mut().zip(src.iter()) {
                *d |= s;
            }
        }
        let mut changed = false;
        // Disjoint-field writes: layers vs merge_scratch.
        if self.layers[viewer_i].1.explored.bytes != self.merge_scratch {
            self.layers[viewer_i]
                .1
                .explored
                .bytes
                .copy_from_slice(&self.merge_scratch);
            self.layers[viewer_i].1.bump();
            changed = true;
        }
        // Copy the same union bit plane to every peer.
        for &p in peers {
            if p == viewer {
                continue;
            }
            let Ok(pi) = self.layers.binary_search_by_key(&p, |e| e.0) else {
                continue;
            };
            if self.layers[pi].1.explored.bytes.len() != self.merge_scratch.len() {
                continue;
            }
            if self.layers[pi].1.explored.bytes != self.merge_scratch {
                self.layers[pi]
                    .1
                    .explored
                    .bytes
                    .copy_from_slice(&self.merge_scratch);
                self.layers[pi].1.bump();
                changed = true;
            }
        }
        changed
    }

    /// AllyReveal / birth / occupation: paint one building onto `viewer`'s layer.
    pub fn reveal_building_for(
        &mut self,
        viewer: u8,
        x: i32,
        y: i32,
        footprint_w: i32,
        footprint_h: i32,
        radius: i32,
    ) -> bool {
        let layer = self.ensure(viewer);
        let before = layer.revision();
        layer.reveal_building(x, y, footprint_w, footprint_h, radius);
        layer.revision() != before
    }
}

impl VisionState {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            explored: ExploredPlane::new(width, height),
            exposed: Default::default(),
            painted: Vec::new(),
            snapshot: OnceLock::new(),
            revision: 0,
        }
    }

    pub(super) fn explored_bytes(&self) -> &[u8] {
        if self.exposed.is_empty() {
            &self.explored.bytes
        } else {
            self.published().packed()
        }
    }

    fn published(&self) -> &VisionBits {
        self.snapshot.get_or_init(|| {
            let mut bytes: Box<[u8]> = self.explored.bytes.as_slice().into();
            for &cell in &self.exposed {
                bytes[cell / 8] |= 1 << (cell % 8);
            }
            VisionBits(Arc::new(PlaneSnapshot {
                bytes,
                encoded: OnceLock::new(),
            }))
        })
    }

    fn expose(&mut self, cell: usize) -> bool {
        !self.explored.get(cell) && self.exposed.insert(cell)
    }

    fn expire_fire(&mut self) {
        if !self.exposed.is_empty() {
            let changed = self.exposed.iter().any(|&i| !self.explored.get(i));
            self.exposed.clear();
            if changed {
                self.invalidate_snapshot();
            }
        }
    }

    fn invalidate_snapshot(&mut self) {
        self.snapshot.take();
        self.revision = self.revision.saturating_add(1);
    }

    pub fn revision(&self) -> u32 {
        self.revision
    }

    pub fn is_explored(&self, x: i32, y: i32) -> bool {
        match self.index(x, y) {
            Some(i) => self.explored.get(i) || self.exposed.contains(&i),
            None => false,
        }
    }

    /// Publish one immutable plane per changed revision, only on demand.
    pub fn dto(&self) -> VisionDto {
        VisionDto {
            width: self.width,
            height: self.height,
            revision: self.revision,
            bits: self.published().clone(),
        }
    }

    /// Merge a campaign / script sight effect. Bumps revision only on change.
    pub fn apply_effect(&mut self, effect: SightEffect) {
        let changed = match effect {
            SightEffect::Waypoint { x, y, radius } => {
                radius > 0 && self.paint_observer(SightSource::observer(x, y, radius), None)
            }
            // A single plane has no terrain. The battle expands a zone
            // across both planes before delivering any discovery events.
            SightEffect::Zone { .. } => return,
            SightEffect::RevealAll => self.set_all(true),
            SightEffect::Reset => self.set_all(false),
            SightEffect::Reveal { x, y, radius } => self.paint_disk(x, y, radius, true),
            SightEffect::Hide { x, y, radius } => {
                self.hide_disk(x, y, radius);
                return;
            }
        };
        if changed {
            self.bump();
        }
    }

    /// A script hide also clears transient reveals in the selected disk.
    pub fn hide_disk(&mut self, cx: i32, cy: i32, radius: i32) -> bool {
        let changed = self.paint_disk(cx, cy, radius, false);
        if changed {
            self.bump();
        }
        changed
    }

    /// Shared-vision merge: union another ally's explored bits into this map.
    /// Bumps revision only when new cells light up (MapShroudTrait.merge).
    pub fn merge_explored_from(&mut self, other: &VisionState) -> bool {
        let changed = self.explored.or_from(&other.explored);
        if changed {
            self.bump();
        }
        changed
    }

    /// Refresh live sight from side-0 and vision-sharing allies (footprint + radius).
    pub fn refresh_from(&mut self, sources: &[SightSource]) {
        // The explored plane is cumulative. A source with the same geometry
        // in the same slot cannot add anything until a hide or reset.
        // Slot changes are harmless misses, including death and reinsertion.
        let mut changed = false;
        let mut different = self.painted.len() != sources.len();
        for (i, source) in sources.iter().enumerate() {
            if self.painted.get(i) != Some(source) {
                different = true;
                changed |= self.paint_source(source);
            }
        }
        if changed {
            self.bump();
        }
        if different {
            self.painted.clear();
            self.painted.extend_from_slice(sources);
        }
    }

    /// AllyReveal / spawn / capture: uncover one building footprint + sight disk.
    /// Bumps revision only when new cells light up.
    pub fn reveal_building(
        &mut self,
        x: i32,
        y: i32,
        footprint_w: i32,
        footprint_h: i32,
        radius: i32,
    ) {
        let source = SightSource {
            x,
            y,
            radius: radius.max(0),
            footprint_w: footprint_w.max(1),
            footprint_h: footprint_h.max(1),
        };
        if self.paint_source(&source) {
            self.bump();
        }
    }

    fn paint_source(&mut self, source: &SightSource) -> bool {
        if source.footprint_w == 1 && source.footprint_h == 1 {
            return self.paint_observer(*source, None);
        }
        self.paint_footprint(*source, true)
    }

    /// A live observer projects a single sight pattern from its location.
    /// Explicit area effects and foundation reveals keep their own geometry.
    fn paint_observer(
        &mut self,
        source: SightSource,
        mut overlap: Option<&mut ExploredPlane>,
    ) -> bool {
        if self.explored.known_full && overlap.is_none() {
            return false;
        }
        let radius = source.radius.max(0);
        let mut changed = false;
        let first = source.y.saturating_sub(radius).max(0);
        let last = source.y.saturating_add(radius).min(self.height - 1);
        for y in first..=last {
            let extent = screen::row_extent(radius, (y - source.y).abs());
            let left = source.x.saturating_sub(extent).max(0);
            let right = source.x.saturating_add(extent).min(self.width - 1);
            if left > right {
                continue;
            }
            let base = y as usize * self.width as usize;
            let start = base + left as usize;
            let end = base + right as usize;
            changed |= if let Some(shared) = overlap.as_deref_mut() {
                self.reveal_counted(start, end, shared)
            } else {
                self.explored.or_span(start, end)
            };
        }
        changed
    }

    fn bump(&mut self) {
        // External changes may have cleared a previously covered cell.
        self.painted.clear();
        self.invalidate_snapshot();
    }

    fn set_all(&mut self, value: bool) -> bool {
        let had_fire = !self.exposed.is_empty();
        self.exposed.clear();
        self.explored.fill_all(value) || had_fire
    }

    fn paint_disk(&mut self, cx: i32, cy: i32, radius: i32, value: bool) -> bool {
        self.paint_footprint(
            SightSource {
                x: cx,
                y: cy,
                radius,
                footprint_w: 1,
                footprint_h: 1,
            },
            value,
        )
    }

    /// The union of equal disks on a rectangular footprint is one span per row.
    /// Use the closest footprint row and expand its endpoints, clipped to the map.
    fn paint_footprint(&mut self, source: SightSource, value: bool) -> bool {
        if value && self.explored.known_full {
            return false;
        }
        let SightSource {
            x: cx,
            y: cy,
            radius,
            footprint_w,
            footprint_h,
        } = source;
        let right = cx.saturating_add(footprint_w.max(1) - 1);
        let bottom = cy.saturating_add(footprint_h.max(1) - 1);
        let radius = radius.max(0);
        let min_x = cx.saturating_sub(radius).max(0);
        let max_x = right
            .saturating_add(radius)
            .min(self.width.saturating_sub(1));
        let min_y = cy.saturating_sub(radius).max(0);
        let max_y = bottom
            .saturating_add(radius)
            .min(self.height.saturating_sub(1));
        if min_x > max_x || min_y > max_y {
            return false;
        }
        // dx²+dy² <= r²+1 (r=1 keeps the 8-neighbourhood). u64 avoids overflow on huge r.
        let r = u64::from(u32::try_from(radius).unwrap_or(0));
        let limit = r.saturating_mul(r).saturating_add(1);
        if min_x == 0 && min_y == 0 && max_x == self.width - 1 && max_y == self.height - 1 {
            // The farthest map corner is at the larger uncovered gap on each axis.
            let dx = cx.max(max_x.saturating_sub(right)).max(0) as u64;
            let dy = cy.max(max_y.saturating_sub(bottom)).max(0) as u64;
            if dx * dx + dy * dy <= limit {
                return self.set_all(value);
            }
        }
        let width = self.width as usize;
        let mut changed = false;
        for y in min_y..=max_y {
            let dy = u64::from(y.abs_diff(y.clamp(cy, bottom)));
            let dy2 = dy.saturating_mul(dy);
            if dy2 > limit {
                continue;
            }
            let remain = limit - dy2;
            let dx_max = i32::try_from(remain.isqrt()).unwrap_or(i32::MAX);
            let lo = cx.saturating_sub(dx_max).max(min_x);
            let hi = right.saturating_add(dx_max).min(max_x);
            if lo > hi {
                continue;
            }
            let row = (y as usize).saturating_mul(width);
            let start = row.saturating_add(lo as usize);
            let end = row.saturating_add(hi as usize);
            changed |= if value {
                self.explored.or_span(start, end)
            } else {
                if !self.exposed.is_empty() {
                    while let Some(&cell) = self.exposed.range(start..=end).next() {
                        self.exposed.remove(&cell);
                        changed = true;
                    }
                }
                self.explored.clear_span(start, end)
            };
        }
        changed
    }

    /// Reference per-cell disk paint (tests only). Same geometry as [`Self::paint_disk`].
    #[cfg(test)]
    fn paint_disk_cellwise(&mut self, cx: i32, cy: i32, radius: i32, value: bool) -> bool {
        let radius = radius.max(0);
        let mut changed = false;
        let min_x = cx.saturating_sub(radius).max(0);
        let max_x = cx.saturating_add(radius).min(self.width.saturating_sub(1));
        let min_y = cy.saturating_sub(radius).max(0);
        let max_y = cy.saturating_add(radius).min(self.height.saturating_sub(1));
        if min_x > max_x || min_y > max_y {
            return false;
        }
        let r = u64::from(u32::try_from(radius).unwrap_or(0));
        let limit = r.saturating_mul(r).saturating_add(1);
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let dx = u64::from(x.abs_diff(cx));
                let dy = u64::from(y.abs_diff(cy));
                let dist_sq = dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy));
                if dist_sq > limit {
                    continue;
                }
                if let Some(i) = self.index(x, y)
                    && self.explored.set(i, value)
                {
                    changed = true;
                }
            }
        }
        changed
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return None;
        }
        let width = self.width as usize;
        let x = x as usize;
        let y = y as usize;
        y.checked_mul(width).and_then(|row| row.checked_add(x))
    }
}

/// Whether this living unit contributes live sight under FogOfWar=no sharing rules.
pub fn shares_live_sight(side: u8) -> bool {
    side == SIDE_PLAYER || side == SIDE_ALLY
}

pub(super) struct MapObserver {
    pub(super) house: u32,
    pub(super) source: SightSource,
    pub(super) height: i32,
    pub(super) shared: bool,
    pub(super) visit: u64,
}

impl super::BattleSession {
    pub(super) fn bind_map_observers(&mut self, sites: &[super::HiddenSite]) {
        self.map_observers.clear();
        let (Some(mission), Some(rules), Some(battle), Some(world)) =
            (&self.mission, &self.rules, &self.battle, &self.vision)
        else {
            return;
        };
        for site in sites {
            let [x, y] = site.origin;
            if !(0..world.width).contains(&x) || !(0..world.height).contains(&y) {
                continue;
            }
            let Some(house) = mission.house_slot(&site.owner) else {
                continue;
            };
            if battle.passive_house(house) {
                continue;
            }
            let Some(kind) = rules.get(&site.type_id).filter(|t| t.sight > 0) else {
                continue;
            };
            let height = super::observer_floor(battle, x, y);
            let radius = self
                .observer_rings
                .ring(self.observer_rings.elevated(kind.sight, height));
            self.map_observers.push(MapObserver {
                house,
                source: SightSource::observer(x, y, radius),
                height,
                shared: kind.reveal_to_all,
                visit: site.visit,
            });
        }
    }
}

/// Direct sight selects a ring after applying experience. This affects neither
/// the authored unit statistic nor script reveals, detectors or gap fields.
#[derive(Clone, Copy, Default)]
pub(super) struct ObserverRings {
    last_ring: Option<u16>,
    height_step: u32,
}

impl ObserverRings {
    pub(super) fn for_profile(id: &str, height_step: u32) -> Self {
        use rera21_profiles::classic::{RA2, YURI};

        // Both built-in observation tables end at ring 10 (309 cells).
        Self {
            height_step,
            last_ring: (id == RA2.id || id == YURI.id).then_some(10),
        }
    }

    pub(super) fn elevated(self, base: u16, z: i32) -> u16 {
        if self.height_step == 0 || z <= 0 || (z as u32) < self.height_step {
            return base;
        }
        let levels = z as u32 / self.height_step;
        let cells = u64::from(base) * (10 + u64::from(levels)) / 10;
        cells.min(u64::from(u16::MAX)) as u16
    }

    pub(super) fn radius(self, battle: &super::Battle, id: u32, sight: Option<u16>, z: i32) -> i32 {
        let cells =
            battle.effective_sight_cells(id, self.elevated(sight.unwrap_or(DEFAULT_SIGHT), z));
        self.ring(cells)
    }

    pub(super) fn ring(self, cells: u16) -> i32 {
        i32::from(self.last_ring.map_or(cells, |last| cells.min(last)))
    }
}

/// STANDARD base64 of an already-packed LSB-first explored plane.
fn encode_explored_bytes(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn cells_len(width: i32, height: i32) -> usize {
    let w = usize::try_from(width.max(0)).unwrap_or(0);
    let h = usize::try_from(height.max(0)).unwrap_or(0);
    w.saturating_mul(h)
}

#[cfg(test)]
mod tests;
