//! Deterministic map terrain: land kinds, bridge decks, walls, elevation edges,
//! and infantry occupation bits. Continuous row-major storage; no hot-path alloc
//! beyond caller-owned buffers.
//!
//! Call chain mirrored from baseline `Terrain` / `TileOccupation` / `TerrainRules`
//! (passable speed, bridge vs ground nodes, elevation links, wall crush, sub-cells).

mod connected;
mod objects;
pub use objects::TerrainObject;

use alloc::vec;
use alloc::vec::Vec;

use super::occupancy::OccupationBits;

/// Surface kind for path / placement (matches baseline land enum order).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum LandKind {
    Clear = 0,
    Road = 1,
    Rock = 2,
    Beach = 3,
    Rough = 4,
    Railroad = 5,
    Weeds = 6,
    Water = 7,
    Wall = 8,
    Tiberium = 9,
    Cliff = 10,
}

impl LandKind {
    /// Map a theater terrain byte to a land kind (unknown → Clear).
    #[inline]
    pub fn from_terrain_byte(terrain: u8) -> Self {
        match terrain {
            0 | 1 => Self::Clear,
            5 => Self::Cliff, // tunnel
            6 => Self::Railroad,
            7 | 8 => Self::Rock,
            9 => Self::Water,
            10 => Self::Beach, // shore
            11 | 12 => Self::Road,
            14 => Self::Rough,
            15 => Self::Cliff,
            _ => Self::Clear,
        }
    }
}

/// Coarse desktop surface class → theater terrain byte for [`Grid::bind_surface`].
///
/// `0` void / clear, `1` land clear, `2` water, `3` blocked rock — matches
/// desktop `SURFACE_*`. Finer TMP types stay on the authored terrain plane when
/// provided directly.
#[inline]
pub fn terrain_byte_from_surface(surface: u8) -> u8 {
    match surface {
        2 => 9, // water
        3 => 7, // rock / cliff / tunnel
        0 => 0, // void → clear (playable mask seals)
        _ => 1, // land
    }
}

/// Locomotion class for land speed tables.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum SpeedClass {
    #[default]
    Foot = 0,
    Track = 1,
    Wheel = 2,
    Hover = 3,
    Float = 4,
    FloatBeach = 5,
    Amphibious = 6,
    Winged = 7,
}

/// Wall materials this mover may cross. The ground under a wall must still
/// admit the mover's terrain class.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum WallPass {
    #[default]
    Blocked,
    Crushable,
    All,
}

impl WallPass {
    #[inline]
    pub(crate) fn permits(self, cell: &Cell) -> bool {
        self == Self::All || (self == Self::Crushable && cell.wall_crushable)
    }
}

// Preserve the original all-or-nothing override for callers without a unit.
impl From<bool> for WallPass {
    fn from(all: bool) -> Self {
        if all { Self::All } else { Self::Blocked }
    }
}

/// Bridge deck on a cell (overlay). High decks sit above ground traffic.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum BridgeDeck {
    #[default]
    None = 0,
    Low = 1,
    High = 2,
}

/// A surface used just for travel, or a replacement for the tile itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverlayLand {
    Travel(LandKind),
    Replace(LandKind),
}

/// One cell of pathable terrain state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cell {
    /// Tile height (z).
    pub z: u8,
    /// Ground land (may be Wall overlay).
    pub land: LandKind,
    /// Overlay rate applied while driving, independent of route costs.
    pub travel_land: Option<LandKind>,
    /// Theater terrain byte used when walls clear.
    pub terrain: u8,
    /// TMP slope shape, independent of the land type.
    pub ramp: u8,
    /// Bridge deck kind.
    pub bridge: BridgeDeck,
    /// Extra elevation contributed by the bridge piece.
    pub bridge_elev: u8,
    /// Land type while on the bridge deck (`None` = no deck land).
    pub bridge_land: Option<LandKind>,
    /// Axis of an authored span. A manually bound cell may have no axis.
    pub bridge_along_x: Option<bool>,
    /// Overlay / building wall flag (crushable when speed allows).
    pub wall: bool,
    /// A live wall admitting ordinary crushers (e.g. sandbags).
    pub wall_crushable: bool,
    /// Wall / rubble hit points; `0` = no living wall.
    pub wall_hp: u16,
    /// Terrain-object occupation bits for infantry sub-cells (`OccupationBits::ALL` = full).
    pub occupy_bits: u8,
    /// Even an object that leaves all infantry slots open stops a vehicle.
    pub terrain_object: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            z: 0,
            land: LandKind::Clear,
            travel_land: None,
            terrain: 0,
            ramp: 0,
            bridge: BridgeDeck::None,
            bridge_elev: 0,
            bridge_land: None,
            bridge_along_x: None,
            wall: false,
            wall_crushable: false,
            wall_hp: 0,
            occupy_bits: 0,
            terrain_object: false,
        }
    }
}

/// Height of a TMP slope above its base level in leptons. Positions are
/// relative to the centre of the cell, with each axis in -128..128.
pub fn ramp_rise(ramp: u8, dx: i32, dy: i32) -> i32 {
    if ramp == 0 {
        return 0;
    }
    let x = dx.clamp(-128, 127) + 128;
    let y = dy.clamp(-128, 127) + 128;
    let rise = match ramp {
        1 => x,
        2 => y,
        3 => 256 - x,
        4 => 256 - y,
        5..=16 => {
            let incline = match (ramp - 5) % 4 {
                0 => x + y,
                1 => 256 - x + y,
                2 => 512 - x - y,
                _ => 256 + x - y,
            };
            match ramp {
                5..=8 => (incline - 256).max(0),
                9..=12 => incline.min(256),
                _ => incline,
            }
        }
        17..=20 => 128,
        _ => 0,
    };
    rise * 104 / 256
}

impl Cell {
    #[inline]
    pub fn object_blocks(&self, infantry: bool) -> bool {
        self.terrain_object && (!infantry || self.occupy_bits == OccupationBits::ALL)
    }

    pub fn surface_z(&self, deck: bool, dx: i32, dy: i32) -> i32 {
        104 * i32::from(self.height(deck)) + ramp_rise(self.ramp, dx, dy)
    }

    #[inline]
    pub fn height(&self, on_bridge: bool) -> u16 {
        let z = u16::from(self.z);
        if on_bridge {
            z.saturating_add(u16::from(self.bridge_elev))
        } else {
            z
        }
    }

    #[inline]
    pub fn has_bridge(&self) -> bool {
        self.bridge != BridgeDeck::None
    }

    #[inline]
    pub fn is_high_bridge(&self) -> bool {
        self.bridge == BridgeDeck::High
    }

    /// Land consulted for a path node.
    #[inline]
    pub fn land_for(&self, on_bridge: bool) -> Option<LandKind> {
        if on_bridge {
            self.bridge_land
        } else {
            Some(self.land)
        }
    }
}

/// Movement rates in thousandths. A zero surface rate closes the land to
/// the class. Grade factors affect travel time only, after path admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LandSpeeds {
    surfaces: [[u16; SpeedClass::Winged as usize + 1]; LandKind::Cliff as usize + 1],
    pub tracked_uphill: u16,
    pub tracked_downhill: u16,
    pub wheeled_uphill: u16,
    pub wheeled_downhill: u16,
}

impl Default for LandSpeeds {
    fn default() -> Self {
        use LandKind::*;
        use SpeedClass::*;
        let classes = [
            Foot, Track, Wheel, Hover, Float, FloatBeach, Amphibious, Winged,
        ];
        Self {
            surfaces: [
                Clear, Road, Rock, Beach, Rough, Railroad, Weeds, Water, Wall, Tiberium, Cliff,
            ]
            .map(|land| classes.map(|class| land_speed(land, class))),
            tracked_uphill: 1000,
            tracked_downhill: 1200,
            wheeled_uphill: 1000,
            wheeled_downhill: 1200,
        }
    }
}

impl LandSpeeds {
    pub fn set(&mut self, land: LandKind, class: SpeedClass, value: u16) {
        self.surfaces[land as usize][class as usize] = value;
    }

    pub fn get(&self, land: LandKind, class: SpeedClass) -> u16 {
        self.surfaces[land as usize][class as usize]
    }
}

/// Row-major terrain grid. Empty until [`Grid::resize`].
#[derive(Clone, Debug, Default)]
pub struct Grid {
    width: u16,
    height: u16,
    cells: Vec<Cell>,
    objects: objects::Objects,
    speeds: LandSpeeds,
    /// Skip the additional connectivity profile on maps without soft walls.
    crushable_walls: usize,
    /// Generation bumped on wall / bridge / land edits (path caches).
    generation: u32,
}

/// Cache key for dual-deck island ids (one slot per mover class).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IslandKey<C = bool> {
    pub speed: SpeedClass,
    pub infantry: bool,
    pub crush_walls: C,
}

/// One cached island id plane (`2 × cells`); reused across queries with the same key.
#[derive(Clone, Debug, Default)]
struct IslandSlot {
    key: IslandKey<WallPass>,
    /// [`Grid::generation`] observed when `ids` were last rebuilt.
    generation: u32,
    ids: Vec<u16>,
    ready: bool,
}

/// Per-speed-class island bank so Foot / Track / Amphibious do not thrash one shared plane.
///
/// Baseline keeps a `passabilityGraphs` map keyed by speed+infantry+crush; this is the
/// continuous-storage equivalent. Shared `stack` avoids hot-path alloc on rebuild.
#[derive(Clone, Debug, Default)]
pub struct IslandBank {
    slots: Vec<IslandSlot>,
    stack: Vec<usize>,
    /// Last [`Self::ensure`] slot (for [`Self::active`] without a second key search).
    active: usize,
}

impl IslandBank {
    /// Drop readiness so the next lookup rebuilds against the current grid generation.
    /// Keeps id buffers for reuse (no free/realloc thrash).
    pub fn invalidate(&mut self) {
        for slot in &mut self.slots {
            slot.ready = false;
        }
        self.active = 0;
    }

    /// Clear every slot (map resize / bind).
    pub fn clear(&mut self) {
        self.slots.clear();
        self.stack.clear();
        self.active = 0;
    }

    /// Ensure `key` is warm, then remember it as [`Self::active`].
    pub fn ensure(&mut self, grid: &Grid, key: IslandKey) {
        let _ = self.islands(grid, key);
    }

    /// Island ids for the last [`Self::ensure`] / [`Self::islands`] call.
    #[inline]
    pub fn active(&self) -> &[u16] {
        self.slots
            .get(self.active)
            .map(|s| s.ids.as_slice())
            .unwrap_or(&[])
    }

    /// Borrow island ids for `key`, rebuilding only that slot when stale.
    ///
    /// Cache key = mover class ([`IslandKey`]) + map version ([`Grid::generation`]).
    pub fn islands(&mut self, grid: &Grid, key: IslandKey) -> &[u16] {
        self.islands_for(
            grid,
            IslandKey {
                speed: key.speed,
                infantry: key.infantry,
                crush_walls: key.crush_walls.into(),
            },
        )
    }

    /// Borrow a plane for a read-only query over a live roster. A terrain
    /// change must never expose stale labels, even within one logic step.
    pub(crate) fn ready_plane(&self, grid: &Grid, key: IslandKey<WallPass>) -> Option<&[u16]> {
        self.slots
            .iter()
            .find(|s| s.ready && s.key == key && s.generation == grid.generation())
            .map(|s| s.ids.as_slice())
    }

    pub(crate) fn islands_for(&mut self, grid: &Grid, key: IslandKey<WallPass>) -> &[u16] {
        let generation = grid.generation();
        if let Some(i) = self
            .slots
            .iter()
            .position(|s| s.ready && s.key == key && s.generation == generation)
        {
            self.active = i;
            return &self.slots[i].ids;
        }
        let slot_i = if let Some(i) = self.slots.iter().position(|s| s.key == key) {
            i
        } else {
            self.slots.push(IslandSlot {
                key,
                generation: 0,
                ids: Vec::new(),
                ready: false,
            });
            self.slots.len() - 1
        };
        let mut ids = core::mem::take(&mut self.slots[slot_i].ids);
        let mut stack = core::mem::take(&mut self.stack);
        grid.rebuild_islands(
            key.speed,
            key.infantry,
            key.crush_walls,
            &mut ids,
            &mut stack,
        );
        self.stack = stack;
        self.slots[slot_i].ids = ids;
        self.slots[slot_i].generation = generation;
        self.slots[slot_i].ready = true;
        self.slots[slot_i].key = key;
        self.active = slot_i;
        &self.slots[slot_i].ids
    }
}

impl Grid {
    /// Lower bounds based on full-speed terrain require that no land
    /// modifier in this movement class grants a speed bonus.
    pub(crate) fn has_speed_bonus(&self, speed: SpeedClass) -> bool {
        self.speeds
            .surfaces
            .iter()
            .any(|row| row[speed as usize] > 1000)
    }

    pub(crate) fn drive_grade(&self, class: SpeedClass, from: i32, to: i32) -> u16 {
        use core::cmp::Ordering::{Greater, Less};
        match (class, to.cmp(&from)) {
            (SpeedClass::Track, Greater) => self.speeds.tracked_uphill,
            (SpeedClass::Track, Less) => self.speeds.tracked_downhill,
            (SpeedClass::Wheel, Greater) => self.speeds.wheeled_uphill,
            (SpeedClass::Wheel, Less) => self.speeds.wheeled_downhill,
            _ => 1000,
        }
    }

    pub(crate) fn surface_speed(&self, land: LandKind, class: SpeedClass) -> u16 {
        self.speeds.get(land, class)
    }

    pub fn set_land_speeds(&mut self, speeds: LandSpeeds) {
        if self.speeds != speeds {
            self.speeds = speeds;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Allocate / replace with `width × height` clear cells.
    pub fn resize(&mut self, width: u16, height: u16) {
        let n = usize::from(width).saturating_mul(usize::from(height));
        self.width = width;
        self.height = height;
        self.cells = vec![Cell::default(); n];
        self.objects = objects::Objects::default();
        self.crushable_walls = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    #[inline]
    pub fn width(&self) -> u16 {
        self.width
    }

    #[inline]
    pub fn height(&self) -> u16 {
        self.height
    }

    #[inline]
    pub fn generation(&self) -> u32 {
        self.generation
    }

    #[inline]
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    #[inline]
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    #[inline]
    pub fn cells_mut(&mut self) -> &mut [Cell] {
        &mut self.cells
    }

    #[inline]
    pub fn index(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= i32::from(self.width) || y >= i32::from(self.height) {
            return None;
        }
        Some((y as usize) * usize::from(self.width) + (x as usize))
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32) -> Option<&Cell> {
        self.index(x, y).map(|i| &self.cells[i])
    }

    #[inline]
    pub fn get_mut(&mut self, x: i32, y: i32) -> Option<&mut Cell> {
        let i = self.index(x, y)?;
        Some(&mut self.cells[i])
    }

    /// Commit an edit and return whether path caches need invalidating.
    /// Driving reads overlay rates live. Rates alone never change a route.
    pub(crate) fn replace_cell(&mut self, index: usize, cell: Cell) -> bool {
        let mut old = core::mem::replace(&mut self.cells[index], cell);
        old.travel_land = cell.travel_land;
        if old == cell {
            return false;
        }
        if old.wall_crushable != cell.wall_crushable {
            if cell.wall_crushable {
                self.crushable_walls += 1;
            } else {
                self.crushable_walls = self.crushable_walls.saturating_sub(1);
            }
        }
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Bind theater terrain bytes + heights (row-major). Length must match.
    ///
    /// Initial surface only: does not clear bridge decks or walls already stamped
    /// on the grid (overlay / bridge seed runs after this). Height is the ground
    /// layer; bridge elev stays on [`Self::set_bridge`].
    pub fn bind_surface(&mut self, terrain: &[u8], levels: &[u8]) -> bool {
        if terrain.len() != self.cells.len() || levels.len() != self.cells.len() {
            return false;
        }
        for (i, cell) in self.cells.iter_mut().enumerate() {
            cell.terrain = terrain[i];
            cell.z = levels[i];
            if !cell.wall {
                cell.land = LandKind::from_terrain_byte(terrain[i]);
            }
        }
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Allocate and bind an initial ground plane from imported row-major packs.
    pub fn from_surface(width: u16, height: u16, terrain: &[u8], levels: &[u8]) -> Option<Self> {
        let n = usize::from(width).saturating_mul(usize::from(height));
        if n == 0 || terrain.len() != n || levels.len() != n {
            return None;
        }
        let mut grid = Self::default();
        grid.resize(width, height);
        if !grid.bind_surface(terrain, levels) {
            return None;
        }
        Some(grid)
    }

    /// Place or refresh a wall overlay. `hp == 0` clears.
    pub fn set_wall(&mut self, x: i32, y: i32, hp: u16) -> bool {
        self.set_wall_with_crushability(x, y, hp, false)
    }

    #[inline]
    pub(crate) fn has_crushable_walls(&self) -> bool {
        self.crushable_walls != 0
    }

    pub fn set_wall_with_crushability(&mut self, x: i32, y: i32, hp: u16, crushable: bool) -> bool {
        let Some(cell) = self.get_mut(x, y) else {
            return false;
        };
        if hp != 0 {
            cell.travel_land = None;
        }
        let was_crushable = cell.wall_crushable;
        let crushable = hp > 0 && crushable;
        cell.wall_crushable = crushable;
        if hp == 0 {
            cell.wall = false;
            cell.wall_hp = 0;
            cell.land = LandKind::from_terrain_byte(cell.terrain);
        } else {
            cell.wall = true;
            cell.wall_hp = hp;
            cell.land = LandKind::Wall;
        }
        self.crushable_walls += usize::from(crushable);
        self.crushable_walls -= usize::from(was_crushable);
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Apply damage to a wall cell. Returns `true` when the wall is destroyed.
    pub fn damage_wall(&mut self, x: i32, y: i32, damage: u16) -> bool {
        let Some(cell) = self.get_mut(x, y) else {
            return false;
        };
        if !cell.wall || cell.wall_hp == 0 {
            return false;
        }
        if damage >= cell.wall_hp {
            return self.set_wall(x, y, 0);
        }
        cell.wall_hp = cell.wall_hp.saturating_sub(damage);
        self.generation = self.generation.wrapping_add(1);
        false
    }

    /// Bind a bridge deck. `BridgeDeck::None` clears.
    pub fn set_bridge(
        &mut self,
        x: i32,
        y: i32,
        deck: BridgeDeck,
        elev: u8,
        land: Option<LandKind>,
    ) -> bool {
        let Some(cell) = self.get_mut(x, y) else {
            return false;
        };
        cell.bridge = deck;
        cell.bridge_along_x = None;
        if deck == BridgeDeck::None {
            cell.bridge_elev = 0;
            cell.bridge_land = None;
        } else {
            cell.bridge_elev = elev;
            cell.bridge_land = land.or(Some(LandKind::Clear));
        }
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Destroy bridge deck (collapse). Ground land unchanged.
    pub fn destroy_bridge(&mut self, x: i32, y: i32) -> bool {
        let Some(cell) = self.get_mut(x, y) else {
            return false;
        };
        if cell.bridge == BridgeDeck::None {
            return false;
        }
        cell.bridge = BridgeDeck::None;
        cell.bridge_along_x = None;
        cell.bridge_elev = 0;
        cell.bridge_land = None;
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Set terrain-object occupation bits (infantry sub-cell mask).
    pub fn set_occupy_bits(&mut self, x: i32, y: i32, bits: u8) -> bool {
        let Some(cell) = self.get_mut(x, y) else {
            return false;
        };
        cell.occupy_bits = OccupationBits::normalize(bits);
        cell.terrain_object = true;
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Passable speed in milliscale (`0` = blocked, `1000` = full).
    ///
    /// A wall breaker traverses the ground below the overlay.
    /// `on_bridge`: consult bridge land; missing bridge land → blocked.
    #[inline]
    pub fn passable_speed(
        &self,
        x: i32,
        y: i32,
        speed: SpeedClass,
        infantry: bool,
        on_bridge: bool,
        crush_walls: impl Into<WallPass>,
    ) -> u16 {
        let Some(cell) = self.get(x, y) else {
            return 0;
        };
        self.cell_speed(cell, speed, infantry, on_bridge, crush_walls)
    }

    #[inline]
    fn cell_speed(
        &self,
        cell: &Cell,
        speed: SpeedClass,
        infantry: bool,
        on_bridge: bool,
        crush_walls: impl Into<WallPass>,
    ) -> u16 {
        if (cell.bridge == BridgeDeck::Low && !on_bridge)
            || (on_bridge && matches!(speed, SpeedClass::Float | SpeedClass::FloatBeach))
        {
            return 0;
        }
        let Some(mut land) = cell.land_for(on_bridge) else {
            return 0;
        };
        if land == LandKind::Wall && crush_walls.into().permits(cell) {
            land = LandKind::from_terrain_byte(cell.terrain);
        }
        if !on_bridge && speed != SpeedClass::Winged && cell.object_blocks(infantry) {
            return 0;
        }
        self.speeds.get(land, speed)
    }

    /// Whether an infantry sub-cell is free of terrain occupation bits.
    #[inline]
    pub fn sub_cell_free_of_terrain(&self, x: i32, y: i32, sub: u8) -> bool {
        let Some(cell) = self.get(x, y) else {
            return false;
        };
        sub <= 4 && (!cell.terrain_object || !OccupationBits::test(sub, cell.occupy_bits))
    }

    /// Elevation / bridge edge rule between two in-grid cells.
    ///
    /// Matches baseline `connectTiles` for a **specific** deck pair: bridge
    /// links require equal height; ground-only allows height delta ≤ 1.
    ///
    /// When the requested deck heights disagree, returns [`EdgeLink::Blocked`].
    /// Baseline may rewrite the same walk onto ground nodes separately —
    /// callers must re-query with `from_bridge`/`to_bridge` cleared rather than
    /// treating a bridge request as an implicit ground fallback (otherwise
    /// unequal decks look open and units take the ordinary ground shortcut).
    #[inline]
    pub fn edge_ok(
        &self,
        from: (i32, i32),
        from_bridge: bool,
        to: (i32, i32),
        to_bridge: bool,
    ) -> EdgeLink {
        let Some(a) = self.get(from.0, from.1) else {
            return EdgeLink::Blocked;
        };
        let Some(b) = self.get(to.0, to.1) else {
            return EdgeLink::Blocked;
        };
        Self::cell_edge(a, from, from_bridge, b, to, to_bridge)
    }

    #[inline]
    fn cell_edge(
        a: &Cell,
        from: (i32, i32),
        from_bridge: bool,
        b: &Cell,
        to: (i32, i32),
        to_bridge: bool,
    ) -> EdgeLink {
        // Most edges join two floor cells. A high span can be crossed
        // underneath, whereas a low span replaces the floor entirely.
        if !from_bridge && !to_bridge {
            if a.bridge == BridgeDeck::Low || b.bridge == BridgeDeck::Low || a.z.abs_diff(b.z) > 1 {
                return EdgeLink::Blocked;
            }
            return EdgeLink::Open {
                from_bridge,
                to_bridge,
            };
        }
        Self::deck_edge(a, from, from_bridge, b, to, to_bridge)
    }

    fn deck_edge(
        a: &Cell,
        from: (i32, i32),
        from_bridge: bool,
        b: &Cell,
        to: (i32, i32),
        to_bridge: bool,
    ) -> EdgeLink {
        // Honour the requested deck: asking for a bridge that is not there is blocked.
        if (from_bridge && a.bridge_land.is_none())
            || (to_bridge && b.bridge_land.is_none())
            || (!from_bridge && a.bridge == BridgeDeck::Low)
            || (!to_bridge && b.bridge == BridgeDeck::Low)
        {
            return EdgeLink::Blocked;
        }
        if from_bridge != to_bridge {
            let deck = if from_bridge { a } else { b };
            // High spans meet the ground at their abutments. Lateral
            // movement between lanes stays on the same upper layer.
            if deck.is_high_bridge()
                && deck.bridge_along_x.is_some_and(|x_axis| {
                    if x_axis {
                        from.0 == to.0
                    } else {
                        from.1 == to.1
                    }
                })
            {
                return EdgeLink::Blocked;
            }
        }
        if a.height(from_bridge) != b.height(to_bridge) {
            return EdgeLink::Blocked;
        }
        EdgeLink::Open {
            from_bridge,
            to_bridge,
        }
    }

    /// Copy per-cell ground z into `out` (row-major). Truncates / pads with 0.
    pub fn copy_levels(&self, out: &mut Vec<u8>) {
        out.clear();
        out.reserve(self.cells.len());
        for cell in &self.cells {
            out.push(cell.z);
        }
    }

    /// Rebuild dual-deck island ids into `ids` (length `2 * cell_count`).
    ///
    /// Even index = ground deck, odd = bridge deck. `0` = impassable.
    /// Label both layers in scan order. The reusable buffer stores only
    /// provisional component parents, not the whole traversal frontier.
    pub fn rebuild_islands(
        &self,
        speed: SpeedClass,
        infantry: bool,
        crush_walls: impl Into<WallPass>,
        ids: &mut Vec<u16>,
        stack: &mut Vec<usize>,
    ) {
        let crush_walls = crush_walls.into();
        ids.resize(self.cells.len() * 2, 0);
        stack.clear();
        let key = IslandKey {
            speed,
            infantry,
            crush_walls,
        };
        if !self.label_islands(key, ids, stack) {
            // A fragmented map can exhaust provisional labels even when
            // the final components fit. Keep the original wrap semantics.
            ids.fill(0);
            self.flood_islands(key, ids, stack);
        }
        stack.clear();
    }

    fn flood_islands(&self, key: IslandKey<WallPass>, ids: &mut [u16], stack: &mut Vec<usize>) {
        let IslandKey {
            speed,
            infantry,
            crush_walls,
        } = key;
        let cells = self.cells.len();
        let w = i32::from(self.width);
        let h = i32::from(self.height);
        let mut next_id: u16 = 1;
        for cell in 0..cells {
            let x = (cell as i32) % w;
            let y = (cell as i32) / w;
            for on_bridge in [false, true] {
                let node = pack_deck(cell, on_bridge);
                if ids[node] != 0 {
                    continue;
                }
                if on_bridge && !self.cells[cell].has_bridge() {
                    continue;
                }
                if self.passable_speed(x, y, speed, infantry, on_bridge, crush_walls) == 0 {
                    continue;
                }
                if next_id == 0 {
                    // Wrapped; treat as single island (degenerate huge map).
                    next_id = 1;
                }
                let island = next_id;
                next_id = next_id.wrapping_add(1);
                ids[node] = island;
                stack.clear();
                stack.push(node);
                while let Some(cur) = stack.pop() {
                    let (ci, c_bridge) = unpack_deck(cur);
                    let cx = (ci as i32) % w;
                    let cy = (ci as i32) / w;
                    for &(ox, oy) in &ISLAND_NEIGH8 {
                        let nx = cx + ox;
                        let ny = cy + oy;
                        if nx < 0 || ny < 0 || nx >= w || ny >= h {
                            continue;
                        }
                        let ni = (ny as usize) * (w as usize) + (nx as usize);
                        for n_bridge in [false, true] {
                            if n_bridge && !self.cells[ni].has_bridge() {
                                continue;
                            }
                            let nn = pack_deck(ni, n_bridge);
                            if ids[nn] != 0 {
                                continue;
                            }
                            if self.passable_speed(nx, ny, speed, infantry, n_bridge, crush_walls)
                                == 0
                            {
                                continue;
                            }
                            match self.edge_ok((cx, cy), c_bridge, (nx, ny), n_bridge) {
                                EdgeLink::Blocked => continue,
                                EdgeLink::Open { to_bridge, .. } => {
                                    if to_bridge != n_bridge {
                                        continue;
                                    }
                                }
                            }
                            ids[nn] = island;
                            stack.push(nn);
                        }
                    }
                }
            }
        }
    }

    /// Island id at `(x,y)` / deck after a successful [`Self::rebuild_islands`].
    #[inline]
    pub fn island_at(ids: &[u16], width: u16, x: i32, y: i32, on_bridge: bool) -> Option<u16> {
        if x < 0 || y < 0 || x >= i32::from(width) {
            return None;
        }
        let w = usize::from(width);
        if w == 0 {
            return None;
        }
        let cell = (y as usize).checked_mul(w)?.checked_add(x as usize)?;
        let node = pack_deck(cell, on_bridge);
        let id = *ids.get(node)?;
        if id == 0 { None } else { Some(id) }
    }
}

/// 8-neighbour offsets shared with ground path (N,E,S,W,diags).
const ISLAND_NEIGH8: [(i32, i32); 8] = [
    (0, -1),
    (1, 0),
    (0, 1),
    (-1, 0),
    (1, -1),
    (1, 1),
    (-1, 1),
    (-1, -1),
];

/// One level of a cell: its ground, or the bridge deck above the ground.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CellLevel {
    pub x: i32,
    pub y: i32,
    pub bridge: bool,
}

impl CellLevel {
    pub fn ground(x: i32, y: i32) -> Self {
        Self {
            x,
            y,
            bridge: false,
        }
    }
}

#[inline]
pub fn pack_deck(cell: usize, on_bridge: bool) -> usize {
    (cell << 1) | usize::from(on_bridge)
}

#[inline]
pub fn unpack_deck(node: usize) -> (usize, bool) {
    (node >> 1, node & 1 != 0)
}

/// Result of an elevation / bridge edge query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EdgeLink {
    Blocked,
    Open { from_bridge: bool, to_bridge: bool },
}

/// Default terrain modifiers for missing rule entries and unbound maps.
fn land_speed(land: LandKind, speed: SpeedClass) -> u16 {
    match land {
        LandKind::Clear | LandKind::Road | LandKind::Railroad | LandKind::Tiberium => 1000,
        LandKind::Beach => match speed {
            SpeedClass::Float
            | SpeedClass::FloatBeach
            | SpeedClass::Amphibious
            | SpeedClass::Hover => 1000,
            SpeedClass::Foot | SpeedClass::Wheel | SpeedClass::Track => 800,
            SpeedClass::Winged => 1000,
        },
        LandKind::Rough | LandKind::Weeds => match speed {
            SpeedClass::Foot => 700,
            SpeedClass::Track | SpeedClass::Hover => 1000,
            SpeedClass::Wheel => 500,
            _ => 1000,
        },
        LandKind::Water => match speed {
            SpeedClass::Float
            | SpeedClass::FloatBeach
            | SpeedClass::Amphibious
            | SpeedClass::Hover => 1000,
            SpeedClass::Winged => 1000,
            _ => 0,
        },
        LandKind::Rock | LandKind::Cliff => match speed {
            SpeedClass::Winged => 1000,
            _ => 0,
        },
        LandKind::Wall => 0,
    }
}

#[cfg(test)]
mod tests;
