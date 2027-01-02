//! Deterministic 8-neighbour ground path first-step for scaled movers.
//! Every step pays the destination terrain cost plus a small compass bias.
//! The estimate uses the remaining Euclidean distance. Straight / pure-diagonal runs
//! short-circuit before A* when every step is full-speed — including when a
//! detailed terrain grid is bound (no cardinal-only gate).
//!
//! On medium+ maps (≥4096 cells), a reverse sealed-goal probe (budget 64)
//! proves tiny unreachable pockets before A*; Move best-effort then takes one
//! improving neighbour instead of flooding the origin component. Per-search
//! [`MoverFacts`] caches speed / infantry / sub-cell so neighbour expand does
//! not re-resolve unit id on every edge. Neighbour standability and route cost
//! share a stamp-gated fact table on [`Scratch`] (filled once per cell/deck
//! within a `ground_step`); dynamic occupancy and map edits never reuse facts
//! across searches. Ordinary vehicles may reuse up to 32 cells of a costly
//! completed detour. Each requested stride is checked against live occupancy.
//!
//! Optional [`crate::map::terrain::Grid`] (bound on [`Scratch`]) adds bridge
//! upper/lower decks, wall crush, terrain-weighted edge costs (land speed
//! and wall ownership), island connectivity (水陆), and infantry sub-cell soft
//! occupancy. Without a grid, behaviour matches the legacy ground_levels +
//! layer marks.
//!
//! # Upper-layer bind points
//!
//! | Call | Role |
//! |---|---|
//! | [`Battle::bind_terrain`] / [`Battle::clear_terrain`] | Attach / drop detailed grid |
//! | [`Battle::set_terrain_bridge`] / [`Battle::destroy_terrain_bridge`] | Deck sync + cache invalidate |
//! | [`Battle::set_terrain_wall`] / [`Battle::damage_terrain_wall`] | Wall crush path |
//! | [`Battle::island_id`] / [`Battle::same_island`] | Reachability / AI shore checks |
//! | [`Battle::invalidate_path_caches`] | Explicit flow + island rebuild |
//! | [`Battle::set_unit_on_bridge`] / [`Battle::last_path_on_bridge`] | Deck state |
//! | [`Battle::field_add_bridge`] / [`Battle::field_damage_bridge_cell`] / [`Battle::field_destroy_bridge_at`] / [`Battle::field_repair_bridge`] | Piece chain + collapse → lower layer |

mod corridor;
mod detour;
mod direct;
mod edit;
pub use edit::{CellEdit, TerrainEdit};
mod floor;
mod idle;
mod pairs;
mod reach;
mod sea;
use reach::Contact;
pub(super) use reach::{GoalSearch, Way};
mod regions;
mod smoothing;
mod spans;
use super::Order;
use super::vehicle_column::Probe;
use super::{
    Battle, KIND_INFANTRY, MOBILITY_AMPHIBIOUS, MOBILITY_FLY, MOBILITY_LAND, MOBILITY_WATER,
};
use crate::map::occupancy::TileMap;
use crate::map::terrain::{
    BridgeDeck, CellLevel, EdgeLink, Grid as TerrainGrid, IslandBank, IslandKey, LandKind,
    SpeedClass, WallPass, pack_deck, unpack_deck,
};
use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::vec::Vec;
use core::cmp::Reverse;

/// One full-speed cell, in thousandths. Travel duration is computed separately.
const CELL_COST: u32 = 1000;
/// Medium+ maps: reverse sealed probe before a full A* flood.
const SEALED_MAP_CELLS: usize = 4096;
/// Max walkable nodes in a reverse sealed probe (exhaust → proven sealed).
const SEALED_PROBE_BUDGET: u32 = 64;

/// Per-search mover facts so neighbour expand never re-resolves id → unit/mode.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct MoverFacts {
    id: u32,
    mode: u8,
    pub(super) speed: SpeedClass,
    pub(super) infantry: bool,
    pub(super) crush_walls: WallPass,
    zone_walls: WallPass,
    sub: Option<u8>,
    walker: Option<(u8, Option<u32>)>,
    /// One-based occupancy mark, valid only for the current entry search.
    facility: u32,
    /// Require the upper node at the destination only, never on intermediate edges.
    pub(super) deck_goal: bool,
    /// The destination must be connected. An order already names a cell that
    /// the unit can reach, unless structures of its allies close the way.
    strict_goal: bool,
    /// One-based index of a unit that may cross hostile structures.
    breach: u32,
    /// One-based index of the only structure that it may cross, or any.
    through: u32,
    /// Plan as if no unit stood on the way. Traffic moves on.
    lone: bool,
    /// Highest cost of a route.
    limit: u32,
}

/// N,E,S,W then NE,SE,SW,NW. The one-based rank is the direction bias.
pub(super) const NEIGH8: [(i32, i32); 8] = [
    (0, -1),
    (1, 0),
    (0, 1),
    (-1, 0),
    (1, -1),
    (1, 1),
    (-1, 1),
    (-1, -1),
];

/// Reusable A* open set and g-scores (validity via [`Battle`] BFS stamp).
///
/// Also owns optional detailed terrain / sub-cell occupancy so bridge decks,
/// walls, and infantry slots can bind without a Battle field change.
/// Dual-deck searches keep their own seen/parent tables (2× cells) so Battle
/// BFS buffers stay single-layer for legacy callers.
#[derive(Default)]
pub(super) struct Scratch {
    heap: BinaryHeap<Open>,
    g: Vec<u32>,
    /// Dual-deck stamp / parent when a terrain grid is bound.
    seen: Vec<u32>,
    parent: Vec<i32>,
    stamp: u32,
    /// Detailed terrain (bridges, walls, land). Empty until [`Battle::bind_terrain`].
    pub(super) terrain: Option<TerrainGrid>,
    /// Dynamic ground/air marks + infantry sub-cell slots (optional).
    tiles: TileMap,
    /// Per-unit preferred infantry sub-cell (id → 0..=4). Sparse parallel vecs.
    sub_ids: Vec<u32>,
    sub_vals: Vec<u8>,
    /// Explicit map-wide override. Per-unit abilities never write this flag.
    crush_walls: bool,
    /// Per-speed-class island planes (Foot / Amphibious / … share no single buffer).
    islands: IslandBank,
    regions: regions::SurfaceRegions,
    /// Structure that the latest search wants to cross with its next step.
    pub(super) obstacle: Option<usize>,
    /// Last node and cost of the latest complete route. A clear line has the
    /// least possible cost and no nodes.
    route: Option<(usize, u32)>,
    /// Deck flag of the last successful [`Battle::ground_step`] arrival.
    last_arrive_bridge: bool,
    /// Second cell of a legal ground bend from the latest search, if any.
    following: Option<(i32, i32)>,
    /// The second route cell on the lower surface, including straight legs.
    pub(super) next_floor: Option<(i32, i32)>,
    /// Only movers with a retained path pay for a cell queue.
    routes: BTreeMap<u32, corridor::RetainedRoute>,
    /// Bounded prefixes of complete detours, marches and elevated crossings.
    detours: BTreeMap<u32, detour::Plan>,
    sectors: corridor::SectorChain,
    floors: floor::Sectors,
    batch: pairs::Batch,
    crossings: spans::Crossings,
    /// Per-search cell/deck fact generation (standable + route cost).
    fact_gen: u32,
    /// Stamp parallel to [`Self::fact_ok`] / [`Self::fact_cost`] (dual = 2× cells).
    fact_stamp: Vec<u32>,
    /// Standable for the mover at this cell/deck (valid when stamp == fact_gen).
    fact_ok: Vec<u8>,
    /// Route cost at this cell/deck, including friendly wall ownership.
    fact_cost: Vec<u32>,
}

impl Scratch {
    pub(super) fn discard_route(&mut self, id: u32) {
        self.routes.remove(&id);
        self.detours.remove(&id);
    }

    pub(super) fn discard_detour(&mut self, id: u32) {
        self.detours.remove(&id);
    }

    fn invalidate_caches(&mut self, wall: Option<(i32, i32)>, opened: bool) {
        self.batch.invalidate();
        self.following = None;
        self.next_floor = None;
        self.routes.clear();
        if let (Some((x, y)), Some(grid)) = (wall, &self.terrain) {
            self.detours
                .retain(|_, plan| plan.keep_after_wall_edit(x, y, opened));
            self.islands.wall_changed(grid, x, y);
        } else {
            self.detours.clear();
            self.islands.invalidate();
            // Wall edits leave elevation, ramps and bridge geometry unchanged.
            self.floors.clear();
        }
        self.regions.clear();
        self.crossings.invalidate();
        // Drop fact generation so a later search cannot read pre-edit standability.
        self.fact_gen = self.fact_gen.wrapping_add(1);
        if self.fact_gen == 0 {
            self.fact_stamp.fill(0);
            self.fact_gen = 1;
        }
    }

    fn begin_deck_search(&mut self, cells: usize) {
        self.ensure_deck(cells);
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.seen.fill(0);
            self.stamp = 1;
        }
    }

    fn ensure_deck(&mut self, cells: usize) {
        let nodes = cells.saturating_mul(2);
        if self.g.len() < nodes {
            self.g.resize(nodes, 0);
        }
        if self.seen.len() < nodes {
            self.seen.resize(nodes, 0);
        }
        if self.parent.len() < nodes {
            self.parent.resize(nodes, -1);
        }
        self.ensure_facts(nodes);
    }

    fn ensure(&mut self, cells: usize) {
        if self.g.len() < cells {
            self.g.resize(cells, 0);
        }
        self.ensure_facts(cells);
    }

    fn ensure_facts(&mut self, nodes: usize) {
        if self.fact_stamp.len() < nodes {
            self.fact_stamp.resize(nodes, 0);
            self.fact_ok.resize(nodes, 0);
            self.fact_cost.resize(nodes, 0);
        }
    }

    fn begin_facts(&mut self, cells: usize, dual: bool) {
        let nodes = if dual { cells.saturating_mul(2) } else { cells };
        self.ensure_facts(nodes);
        self.fact_gen = self.fact_gen.wrapping_add(1);
        if self.fact_gen == 0 {
            self.fact_stamp.fill(0);
            self.fact_gen = 1;
        }
    }
}

/// Lexicographic min-(f, g, cell). A single unsigned comparison keeps heap
/// sifts cheap in a crowd. Keep all 32 bits of each field, including deck.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct Open(Reverse<u128>);

impl Open {
    fn new(f: u32, g: u32, cell: u32) -> Self {
        Self(Reverse(
            (u128::from(f) << 64) | (u128::from(g) << 32) | u128::from(cell),
        ))
    }

    /// Least cost of a route through this node.
    fn total(self) -> u32 {
        (self.0.0 >> 64) as u32
    }

    fn cost_and_node(self) -> (u32, usize) {
        let Self(Reverse(key)) = self;
        ((key >> 32) as u32, key as u32 as usize)
    }
}

impl Battle {
    /// Bind a detailed terrain grid (bridges / walls / land). Size must match
    /// the battle cell count. Invalidates the reusable flow field and islands.
    pub fn bind_terrain(&mut self, grid: TerrainGrid) -> bool {
        if grid.cell_count() != self.cell_count() {
            return false;
        }
        if self.ground_path.tiles.width() == 0 {
            self.ground_path.tiles.resize(grid.width(), grid.height());
        }
        // Keep `ground_levels` aligned for callers that only read z.
        let mut levels = Vec::new();
        grid.copy_levels(&mut levels);
        self.ground_levels = levels;
        self.ground_path.terrain = Some(grid);
        self.invalidate_path_caches();
        true
    }

    /// Clear detailed terrain (bridge / wall helpers fall back to legacy).
    pub fn clear_terrain(&mut self) {
        self.ground_path.terrain = None;
        self.ground_path.tiles.clear_dynamic();
        self.ground_path.sub_ids.clear();
        self.ground_path.sub_vals.clear();
        self.deck_traffic.clear();
        for a in &mut self.agents {
            a.motion.flags &= !super::FLAG_ON_BRIDGE;
        }
        self.occ_dirty = true;
        self.ground_path.islands.clear();
        self.invalidate_path_caches();
    }

    /// Drop flow + island caches after map edits (bridge collapse, walls, surfaces).
    pub fn invalidate_path_caches(&mut self) {
        self.flow.invalidate();
        self.ground_path.invalidate_caches(None, false);
    }

    /// Island id for `(x,y)` / deck under the mover's speed class.
    ///
    /// Rebuilds connectivity when the terrain generation or query key changes.
    /// Different speed classes keep separate planes (no whole-map thrash).
    /// `None` when the cell/deck is impassable for that mover.
    pub fn island_id(&mut self, x: i32, y: i32, on_bridge: bool, id: u32) -> Option<u16> {
        let facts = self.ground_mover_facts(id, self.mobility_of(id));
        self.ensure_islands(&facts)?;
        let width = self.ground_path.terrain.as_ref()?.width();
        TerrainGrid::island_at(self.ground_path.islands.active(), width, x, y, on_bridge)
    }

    /// Visit the connected ground region of a map waypoint, in row order.
    /// Use the live topology cache, without consulting any moving unit or
    /// rebuilding a separate component map for each mission action.
    pub fn visit_ground_zone(&mut self, x: i32, y: i32, mut visit: impl FnMut(&Self, i32, i32)) {
        let Some(grid) = self.ground_path.terrain.as_ref() else {
            return;
        };
        let width = grid.width();
        let key = IslandKey {
            speed: SpeedClass::Track,
            infantry: false,
            crush_walls: WallPass::Crushable,
        };
        self.ground_path.islands.islands_for(grid, key);
        let ids = self.ground_path.islands.active();
        let Some(zone) = TerrainGrid::island_at(ids, width, x, y, false) else {
            return;
        };
        for (y, row) in ids.chunks_exact(usize::from(width) * 2).enumerate() {
            let (cells, _) = row.as_chunks::<2>();
            for (x, &[ground, _]) in cells.iter().enumerate() {
                if ground == zone {
                    visit(self, x as i32, y as i32);
                }
            }
        }
    }

    /// Island of the ground below an object, in the plane that the last
    /// [`Self::island_id`] call selected.
    pub(super) fn selected_island(&self, i: usize) -> Option<u16> {
        let width = self.ground_path.terrain.as_ref()?.width();
        let [x, y, _] = self.object_center_256(i);
        TerrainGrid::island_at(
            self.ground_path.islands.active(),
            width,
            (x + 128).div_euclid(256),
            (y + 128).div_euclid(256),
            self.agents[i].motion.flags & super::FLAG_ON_BRIDGE != 0,
        )
    }

    /// Compare the ground regions of two house centres before a team exists.
    /// A missing centre belongs to the unassigned region, as do cells that
    /// the group cannot enter. This is an equality test, not a route request.
    pub fn same_base_region(
        &mut self,
        home: Option<(i32, i32)>,
        enemy: Option<(i32, i32)>,
        key: IslandKey<WallPass>,
    ) -> bool {
        if home == enemy {
            return true;
        }
        let Some(grid) = self.ground_path.terrain.as_ref() else {
            return home.is_some() == enemy.is_some();
        };
        let width = grid.width();
        let ids = self.ground_path.islands.islands_for(grid, key);
        let region = |(x, y)| TerrainGrid::island_at(ids, width, x, y, false);
        home.and_then(region) == enemy.and_then(region)
    }

    /// Whether two deck nodes share a passability island for `id`'s speed class.
    pub fn same_island(&mut self, a: CellLevel, b: CellLevel, id: u32) -> bool {
        match (
            self.island_id(a.x, a.y, a.bridge, id),
            self.island_id(b.x, b.y, b.bridge, id),
        ) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    /// Deck flag produced by the last successful [`Self::ground_step`].
    #[inline]
    pub fn last_path_on_bridge(&self) -> bool {
        self.ground_path.last_arrive_bridge
    }

    /// Read immediately after a successful ground step. Only an admitted
    /// two-edge turn has a continuation; straight lines need no reservation.
    pub(super) fn following_ground_step(&self) -> Option<(i32, i32)> {
        self.ground_path.following
    }

    /// A new destination on the first edge invalidates the old exit.
    pub(super) fn drop_ground_lookahead(&mut self, id: u32) {
        self.ground_path.following = None;
        self.ground_path.next_floor = None;
        self.ground_path.discard_route(id);
        self.ground_path.discard_detour(id);
    }

    /// Test one admitted ground edge. Two sloped cells can share a floor
    /// even when their base levels differ. A low span replaces that floor.
    fn drive_floor_joins(&self, from: usize, to: usize, (dx, dy): (i32, i32)) -> bool {
        let Some(grid) = self.terrain_grid() else {
            return self.ground_levels.get(from) == self.ground_levels.get(to);
        };
        let a = &grid.cells()[from];
        let b = &grid.cells()[to];
        if a.bridge == BridgeDeck::Low || b.bridge == BridgeDeck::Low {
            return false;
        }
        if a.ramp == 0 && b.ramp == 0 {
            return a.z == b.z;
        }
        // Adjacent TMP floors meet at one corner for a diagonal step or
        // along an edge for an axial one. The positive boundary clamps to
        // +127, so integer samples on opposite sides can differ by one.
        let (x, y) = (128 * dx, 128 * dy);
        let joins = |u, v| {
            a.surface_z(false, x + u, y + v)
                .abs_diff(b.surface_z(false, -x + u, -y + v))
                <= 1
        };
        joins(0, 0) && ((dx != 0 && dy != 0) || (joins(-y, x) && joins(y, -x)))
    }

    /// Recheck the committed exit against live occupancy and terrain,
    /// bypassing the previous search's per-cell facts.
    pub(super) fn ground_drive_edge_open(&self, ui: usize, to: (i32, i32)) -> bool {
        let Some(u) = self.units.get(ui) else {
            return false;
        };
        if u.hp <= 0
            || !(self.is_ground_drive(ui) || self.is_ship_drive(ui))
            || self.unit_on_bridge(u.id)
            || u.x.abs_diff(to.0).max(u.y.abs_diff(to.1)) != 1
        {
            return false;
        }
        let (Some(from), Some(dest)) = (self.cell_index(u.x, u.y), self.cell_index(to.0, to.1))
        else {
            return false;
        };
        let a = &self.agents[ui];
        let outside = a.path_outside
            && matches!(a.order, Order::Move { .. })
            && !self.naval_waypoint_inside(ui);
        if !outside && !self.cell_playable(to.0, to.1) {
            return false;
        }
        self.drive_floor_joins(from, dest, (to.0 - u.x, to.1 - u.y))
            && self.ground_edge_arrive(
                from,
                dest,
                false,
                &self.ground_mover_facts(u.id, a.mobility),
            ) == Some(false)
    }

    /// Borrow the bound terrain grid, if any.
    pub fn terrain_grid(&self) -> Option<&TerrainGrid> {
        self.ground_path.terrain.as_ref()
    }

    /// Edit bound terrain without exposing untracked writes to the backing slice.
    pub fn terrain_grid_mut(&mut self) -> Option<TerrainEdit<'_>> {
        self.ground_path.terrain.as_ref()?;
        Some(TerrainEdit(self))
    }

    /// Place / refresh a wall cell via the bound terrain grid.
    pub fn set_terrain_wall(&mut self, x: i32, y: i32, hp: u16) -> bool {
        self.set_terrain_wall_with_crushability(x, y, hp, false)
    }

    pub(in crate::battle) fn set_terrain_wall_with_crushability(
        &mut self,
        x: i32,
        y: i32,
        hp: u16,
        crushable: bool,
    ) -> bool {
        let Some(grid) = self.ground_path.terrain.as_mut() else {
            return false;
        };
        if !grid.set_wall_with_crushability(x, y, hp, crushable) {
            return false;
        }
        self.flow.invalidate();
        // hp == 0 clears the overlay and may open a shortcut off-route.
        self.ground_path.invalidate_caches(Some((x, y)), hp == 0);
        true
    }

    /// Damage a wall; destroys at 0 hp and opens the cell.
    pub fn damage_terrain_wall(&mut self, x: i32, y: i32, damage: u16) -> bool {
        let Some(grid) = self.ground_path.terrain.as_mut() else {
            return false;
        };
        let before = grid.generation();
        let destroyed = grid.damage_wall(x, y, damage);
        if destroyed {
            self.flow.invalidate();
            self.ground_path.invalidate_caches(Some((x, y)), true);
            self.remove_destroyed_wall(x, y);
        } else if grid.generation() != before {
            self.ground_path.islands.wall_changed(grid, x, y);
        }
        destroyed
    }

    /// Bind / clear a bridge deck on the terrain grid.
    pub fn set_terrain_bridge(
        &mut self,
        x: i32,
        y: i32,
        deck: BridgeDeck,
        elev: u8,
        land: Option<LandKind>,
    ) -> bool {
        let Some(grid) = self.ground_path.terrain.as_mut() else {
            return false;
        };
        if !grid.set_bridge(x, y, deck, elev, land) {
            return false;
        }
        self.invalidate_path_caches();
        true
    }

    /// Collapse a bridge deck (upper → lower layer for pathing / islands).
    pub fn destroy_terrain_bridge(&mut self, x: i32, y: i32) -> bool {
        let Some(grid) = self.ground_path.terrain.as_mut() else {
            return false;
        };
        if !grid.destroy_bridge(x, y) {
            return false;
        }
        self.invalidate_path_caches();
        true
    }

    /// Set whether subsequent ground pathing may crush walls.
    pub fn set_crush_walls(&mut self, crush: bool) {
        self.ground_path.crush_walls = crush;
    }

    /// Whether wall land is treated as crushable for pathing.
    #[inline]
    pub fn crush_walls(&self) -> bool {
        self.ground_path.crush_walls
    }

    #[inline]
    fn wall_power(&self, ui: usize) -> WallPass {
        let profile = self.unit_crush_profile(ui);
        if !profile.crusher && !profile.omni_crusher {
            WallPass::Blocked
        } else if profile.crush_walls {
            WallPass::All
        } else {
            WallPass::Crushable
        }
    }

    /// MovementZone determines which destinations can receive an order.
    /// Crusher determines which walls can be crossed on the way there.
    pub fn set_wall_zone(&mut self, id: u32, walls: WallPass) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        self.abilities.ensure_len(self.units.len());
        self.abilities.rows[i].wall_zone = Some(walls);
        true
    }

    fn friendly_wall(&self, at: (i32, i32), mover: &MoverFacts) -> bool {
        let Some((side, house)) = self.wall_house(at.0, at.1) else {
            return false;
        };
        self.index_of(mover.id).is_some_and(|ui| {
            self.considers_friendly(self.units[ui].side, self.controlling_house(ui), side, house)
        })
    }

    /// Ordinary crushers share the blocked profile until a soft wall exists.
    #[inline]
    pub(in crate::battle) fn path_wall_pass(&self, ui: Option<usize>) -> WallPass {
        if self.crush_walls() {
            return WallPass::All;
        }
        let Some(i) = ui else {
            return WallPass::Blocked;
        };
        if self.agents[i].motion.flags & super::FLAG_CRUSH_WALLS == 0
            && !self
                .terrain_grid()
                .is_some_and(TerrainGrid::has_crushable_walls)
        {
            return WallPass::Blocked;
        }
        self.wall_power(i)
    }

    /// Contact checks use the vehicle's actual ability. The path override
    /// never grants a destructive action. The caller resolves the deck.
    #[inline]
    pub(in crate::battle) fn can_crush_wall_at(&self, ui: usize, x: i32, y: i32) -> bool {
        self.terrain_grid()
            .and_then(|grid| grid.get(x, y))
            .is_some_and(|cell| cell.wall && cell.wall_hp != 0 && self.wall_power(ui).permits(cell))
    }

    /// Prepare connectivity for this unit's speed and wall-breaking capability.
    /// Other units retain their own traversal rules regardless of query order.
    pub fn sync_crush_path(&mut self, id: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let facts = self.ground_mover_at(id, self.agents[i].mobility, Some(i));
        let _ = self.ensure_islands(&facts);
        true
    }

    /// Change a stationary unit's layer and occupancy together.
    pub fn set_unit_on_bridge(&mut self, id: u32, on_bridge: bool) -> bool {
        self.place_on_bridge(id, on_bridge)
    }

    /// Bind an infantry sub-cell preference (0..=4).
    pub fn set_unit_sub_cell(&mut self, id: u32, sub: u8) -> bool {
        if self.index_of(id).is_none() || sub > 4 {
            return false;
        }
        match self.ground_path.sub_ids.binary_search(&id) {
            Ok(i) => self.ground_path.sub_vals[i] = sub,
            Err(i) => {
                self.ground_path.sub_ids.insert(i, id);
                self.ground_path.sub_vals.insert(i, sub);
            }
        }
        true
    }

    /// Occupy an infantry sub-cell on the dynamic tile map.
    pub fn occupy_sub_cell(&mut self, x: i32, y: i32, sub: u8, id: u32) -> bool {
        if self
            .terrain_grid()
            .is_some_and(|g| !g.sub_cell_free_of_terrain(x, y, sub))
        {
            return false;
        }
        if self.ground_path.tiles.width() == 0 {
            let (w, h) = (self.width.max(0) as u16, self.height.max(0) as u16);
            self.ground_path.tiles.resize(w, h);
        }
        self.ground_path
            .tiles
            .sub_slots_mut(x, y)
            .is_some_and(|s| s.occupy(sub, id))
    }

    /// Release an infantry sub-cell.
    pub fn release_sub_cell(&mut self, x: i32, y: i32, sub: u8, id: u32) -> bool {
        self.ground_path
            .tiles
            .sub_slots_mut(x, y)
            .is_some_and(|s| s.release(sub, id))
    }

    /// First step of a ground (non-fly) path from `start` toward `goal`.
    ///
    /// Clear axis-aligned or pure-diagonal corridors return the first cell
    /// without A*. Mixed headings and blocked corridors use stamped 8-neighbour
    /// A*. Ordinary [`Order::Move`] uses best-effort: after the open set is
    /// exhausted, backtrack from the closest reached cell when that cell is
    /// strictly nearer than `start`; other orders stay strict (`None`).
    ///
    /// On medium+ maps, a reverse sealed probe proves tiny unreachable goal
    /// pockets before a full A* flood; Move best-effort then takes one improving
    /// neighbour (reachable retry) instead of expanding the whole component.
    pub(super) fn ground_step(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        id: u32,
    ) -> Option<(i32, i32)> {
        self.ground_route_step(start, goal, id, 0)
    }

    /// The perimeter is a staging point, not the navigation destination.
    /// Plan the full walk towards the entrance so sector crossings and turns
    /// agree with the final approach. Actual entry still requires a separate
    /// visit at the edge. Huts keep their deck-specific approach.
    pub(super) fn service_approach_step(&mut self, ui: usize, target: u32) -> Option<(i32, i32)> {
        let ti = self.index_of(target)?;
        if !self.is_walking_infantry(ui)
            || self.is_bridge_hut(ti)
            || self.adjacent_to_capture_target(ui, ti)
            || !self.engineer_visit_valid(ui, target)
        {
            return None;
        }
        let unit = self.units[ui];
        self.ground_route_step(
            (unit.x, unit.y),
            self.entry_goal(ti),
            unit.id,
            ti as u32 + 1,
        )
    }

    pub(super) fn facility_step(
        &mut self,
        ui: usize,
        target: u32,
        immediate_walk: &mut bool,
    ) -> (Option<(i32, i32)>, bool) {
        let Some(ti) = self.reserved_ingress(ui, target) else {
            return (None, false);
        };
        let u = self.units[ui];
        // Landing on the foundation ends an approach. A recruit starting
        // in its own doorway has not landed yet and can step inward.
        if self.on_shelter_footprint(ui, ti) {
            if !self.leaving_producer(u.id) {
                return (None, false);
            }
            // The mission reserved entry during placement. The first object
            // visit spends a real walking stride, not a second admission.
            *immediate_walk = true;
        }
        let step = self.ground_route_step((u.x, u.y), self.entry_goal(ti), u.id, ti as u32 + 1);
        let entering = step.is_some_and(|(x, y)| self.cell_on_shelter(ti, x, y));
        (step, entering)
    }

    fn ground_route_step(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        id: u32,
        facility: u32,
    ) -> Option<(i32, i32)> {
        self.ground_path.obstacle = None;
        let ui = self.index_of(id);
        let breaker = ui.filter(|&ui| facility == 0 && self.may_breach(ui));
        if let Some(ui) = breaker
            && self.pursuing_order(ui)
            && self.agents[ui].way.goal != Some(goal)
        {
            // A moving target or a new firing position invalidates the route.
            self.renew_way(ui);
            self.agents[ui].way.goal = Some(goal);
        }
        if let Some(ui) = breaker
            && let Some(contact) = self.known_obstacle(ui)
            && let Some(step) = self.queue_step(ui, contact, start, goal)
        {
            return step;
        }
        self.ground_path.route = None;
        let mover = match ui {
            Some(ui) => self.ground_mover_at(id, self.agents[ui].mobility, Some(ui)),
            None => self.ground_mover_at(id, MOBILITY_LAND, None),
        };
        let step = self.ground_route_search(start, goal, MoverFacts { facility, ..mover });
        if let Some(ui) = breaker
            && !self.goes_around(ui, start, goal)
            && let Some(contact) = self.find_obstacle(ui, start, goal, step.is_some())
        {
            return self.queue_step(ui, contact, start, goal).flatten();
        }
        step
    }

    /// The next step towards a structure that the unit has to destroy. The
    /// structure itself is no step.
    fn breach_step(
        &mut self,
        ui: usize,
        contact: Contact,
        start: (i32, i32),
    ) -> Option<(i32, i32)> {
        let mover = MoverFacts {
            through: self.index_of(contact.id)? as u32 + 1,
            limit: contact.limit(),
            ..self.route_mover(ui)
        };
        self.ground_path.route = None;
        let step = self.ground_route_search(start, contact.cell, mover)?;
        if let Some((_, cost)) = self.ground_path.route {
            self.approach_contact(ui, cost);
        }
        if !self.last_path_on_bridge() {
            let cell = self.cell_index(step.0, step.1)?;
            self.ground_path.obstacle = self.obstacle_at(cell, &mover);
        }
        self.ground_path.obstacle.is_none().then_some(step)
    }

    /// Facts for the route of an order, which may lead through structures.
    fn route_mover(&self, ui: usize) -> MoverFacts {
        let mover = self.ground_mover_at(self.units[ui].id, self.agents[ui].mobility, Some(ui));
        let breach = if self.may_breach(ui) {
            ui as u32 + 1
        } else {
            0
        };
        MoverFacts { breach, ..mover }
    }

    /// Only the destination is constrained. Underpasses remain valid transit edges.
    pub(super) fn needs_deck(&self, ui: usize, goal: (i32, i32)) -> bool {
        (self.is_hovercraft(ui) || (self.agents[ui].way.road && self.follows_order(ui)))
            && !self.agents[ui].path_outside
            && self
                .cell_index(goal.0, goal.1)
                .is_some_and(|cell| self.high_deck_at(cell))
    }

    fn ground_route_search(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        mut mover: MoverFacts,
    ) -> Option<(i32, i32)> {
        let (id, facility) = (mover.id, mover.facility);
        self.ground_path.following = None;
        self.ground_path.next_floor = None;
        let ui = self.index_of(id);
        if start == goal && !ui.is_some_and(|i| self.below_road_goal(i)) {
            return None;
        }
        if !self.in_bounds(start.0, start.1) || !self.in_bounds(goal.0, goal.1) {
            return None;
        }
        let mode = ui.map_or(MOBILITY_LAND, |i| self.agents[i].mobility);
        if mode == MOBILITY_FLY {
            // Fly keeps the legacy 4-neighbour branch; this helper is ground-only.
            return None;
        }
        let dual = self.ground_path.terrain.is_some();
        // One fact generation per ground_step: neighbour standability / route cost
        // fill once per cell/deck; never carried into the next search.
        self.ground_path.begin_facts(self.cell_count(), dual);
        // A service order still owns a validated outer cell. If a complete
        // route to the interior is unavailable, let it approach that cell.
        let service = facility != 0 && ui.is_some_and(|i| self.agents[i].engineer_target.is_some());
        let best_effort =
            !service && ui.is_some_and(|i| matches!(self.agents[i].order, Order::Move { .. }));
        mover.deck_goal = best_effort && ui.is_some_and(|i| self.needs_deck(i, goal));
        let retain = ui.is_some_and(|i| {
            // A new pass supersedes the approach retained by a throttle
            // drive. Follow its own revalidated detour until it expires.
            let drive = self.is_ground_drive(i)
                && self.is_ship_drive(i)
                && !self.probing_pass()
                && !self.has_passing_detour(id);
            let foot = self.is_walking_infantry(i)
                && (self.agents[i].maneuver == super::maneuvers::Maneuver::WalkMove
                    || self.resumes_sabotage(i));
            (drive || foot || facility != 0)
                && (self.units[i].x, self.units[i].y) == start
                && matches!(self.agents[i].order, Order::Move { x, y } if service || (x, y) == goal)
        });
        if mover.infantry && !self.ground_path.detours.is_empty() && !self.has_march(id) {
            if facility == 0
                && !mover.deck_goal
                && let Some(step) = self.walk_plan_step(start, goal, &mover)
            {
                return Some(step);
            }
            self.ground_path.discard_detour(id);
        }
        if (retain || (self.has_traffic_route(id) && self.probing_ground_traffic()))
            && let Some(step) = self.retained_ground_step(start, goal, &mover)
        {
            return Some(step);
        }
        if facility == 0
            && !retain
            && best_effort
            && !self.ground_path.detours.is_empty()
            && let Some(i) = ui
            && self.detour_move(i, start, goal)
            && let Some(step) = self.detour_step(start, goal, &mover)
        {
            return Some(step);
        }
        // Island gate: sealed opposite shore → no step (strict); Move best-effort
        // improves locally without flooding the origin island for a foreign goal.
        let mut island_sealed = false;
        if dual {
            let from_bridge = self.unit_on_bridge(id);
            let goal_bridge = self
                .move_surface_at(goal.0, goal.1, mode, ui.map(|i| (i, mover)))
                .is_some_and(|(_, deck)| deck);
            if mover.deck_goal && !goal_bridge {
                return None;
            }
            let _ = self.ensure_islands(&mover);
            let width = self
                .ground_path
                .terrain
                .as_ref()
                .map(|g| g.width())
                .unwrap_or(0);
            let ids = self.ground_path.islands.active();
            let a = TerrainGrid::island_at(ids, width, start.0, start.1, from_bridge);
            let b = TerrainGrid::island_at(ids, width, goal.0, goal.1, goal_bridge);
            if let (Some(a), Some(b)) = (a, b) {
                // A destination cell with a high span can belong to two islands.
                if a != b
                    && (mover.deck_goal
                        || TerrainGrid::island_at(ids, width, goal.0, goal.1, !goal_bridge)
                            != Some(a))
                {
                    if mover.deck_goal || !best_effort {
                        return None;
                    }
                    island_sealed = true;
                }
            }
            mover.strict_goal |= !island_sealed && ui.is_some_and(|ui| self.follows_order(ui));
        }
        if !self.probing_overtake()
            && let Some((step, on_bridge)) = self.ground_clear_line(start, goal, &mover)
        {
            self.ground_path.last_arrive_bridge = on_bridge;
            self.ground_path.route = Some((0, 0));
            return Some(step);
        }
        if island_sealed {
            let (step, on_bridge) = self.ground_improve_step(start, goal, &mover)?;
            self.ground_path.last_arrive_bridge = on_bridge;
            return Some(step);
        }
        if mode == MOBILITY_WATER
            && ui.and_then(|i| self.sentry_ship_goal(i)) == Some(goal)
            && let Some(step) = self.clear_sentry_course(start, goal, &mover)
        {
            self.ground_path.last_arrive_bridge = false;
            return Some(step);
        }
        // A vehicle may park across the original lane while we wait. Keep
        // the new route past it, including the turn back into our lane.
        let holding = best_effort
            && !mover.deck_goal
            && self.probing_ground_traffic()
            && ui.is_some_and(|ui| {
                let dx = (goal.0 - start.0).signum();
                let dy = (goal.1 - start.1).signum();
                (self.agents[ui].way.traffic_until.is_some()
                    || self.agents[ui].motion.track.handoff_tick == self.tick)
                    && self
                        .cell_index(start.0 + dx, start.1 + dy)
                        .and_then(|cell| self.occ[cell].checked_sub(1))
                        .is_some_and(|mark| {
                            self.same_owner(ui, mark as usize)
                                && self.is_ground_drive(mark as usize)
                                && !self.column_traffic(ui, mark as usize)
                        })
            });
        let corridor = if (holding || retain || self.probing_pass()) && !self.unit_on_bridge(id) {
            self.flat_corridor(start, goal, &mover)
        } else {
            None
        };
        self.ground_astar_step(
            start,
            goal,
            &mover,
            best_effort && !mover.deck_goal,
            corridor,
        )
    }

    #[inline]
    fn ground_mover_facts(&self, id: u32, mode: u8) -> MoverFacts {
        self.ground_mover_at(id, mode, self.index_of(id))
    }

    pub(super) fn ground_mover_at(&self, id: u32, mode: u8, ui: Option<usize>) -> MoverFacts {
        let infantry = ui.is_some_and(|i| self.units[i].kind == KIND_INFANTRY);
        let speed = if let Some(i) = ui
            && (self.agents[i].speed_class.is_some() || self.is_ground_drive(i))
        {
            self.loco_speed_class(i)
        } else {
            match mode {
                MOBILITY_WATER => SpeedClass::Float,
                MOBILITY_AMPHIBIOUS => SpeedClass::Amphibious,
                _ if infantry => SpeedClass::Foot,
                _ => SpeedClass::Wheel,
            }
        };
        let sub = match self.ground_path.sub_ids.binary_search(&id) {
            Ok(i) => Some(self.ground_path.sub_vals[i]),
            Err(_) => None,
        };
        let crush_walls = self.path_wall_pass(ui);
        let zone_walls = ui
            .and_then(|i| self.abilities.rows.get(i)?.wall_zone)
            .filter(|_| !self.crush_walls())
            .unwrap_or(crush_walls);
        MoverFacts {
            id,
            mode,
            speed,
            infantry,
            crush_walls,
            zone_walls,
            sub,
            facility: 0,
            deck_goal: false,
            breach: 0,
            through: 0,
            lone: false,
            limit: u32::MAX,
            strict_goal: mode == MOBILITY_WATER
                && ui.is_some_and(|i| {
                    !self.agents[i].path_outside
                        && matches!(self.agents[i].order, Order::Move { .. })
                }),
            walker: ui
                .filter(|&i| infantry && self.is_walking_infantry(i))
                .map(|i| {
                    (
                        self.units[i].side,
                        if self.campaign {
                            self.controlling_house(i)
                        } else {
                            None
                        },
                    )
                }),
        }
    }

    /// A walker that is still in training. It crosses no walls, shares a
    /// cell with allied infantry, and owns no occupancy or preferred spot.
    pub(super) fn recruit_facts(
        &self,
        mode: u8,
        speed: Option<SpeedClass>,
        side: u8,
    ) -> MoverFacts {
        let mut mover = self.ground_mover_at(0, mode, None);
        mover.infantry = true;
        mover.walker = Some((side, None));
        mover.speed = speed.unwrap_or(match mode {
            MOBILITY_AMPHIBIOUS => SpeedClass::Amphibious,
            _ => SpeedClass::Foot,
        });
        mover
    }

    /// Cargo is absent from the active roster. Preserve its movement class
    /// and owner during exit checks, including space shared with earlier riders.
    pub(super) fn exiting_walker(&self, unit: super::Unit, agent: &super::Agent) -> MoverFacts {
        let mut mover = self.recruit_facts(agent.mobility, agent.speed_class, unit.side);
        mover.id = unit.id;
        mover.walker = Some((unit.side, self.owner_slot(unit.side, agent.house)));
        mover
    }

    /// An open-water firing approach spends the excess rows before the
    /// diagonal and excess columns after it. Validate both legs before
    /// admitting the turn. Uneven or obstructed routes still use A*.
    fn clear_sentry_course(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        mover: &MoverFacts,
    ) -> Option<(i32, i32)> {
        let dx = goal.0 - start.0;
        let dy = goal.1 - start.1;
        if dx == 0 || dy == 0 || dx.abs() == dy.abs() || self.unit_on_bridge(mover.id) {
            return None;
        }
        let corner = if dy.abs() > dx.abs() {
            (start.0, goal.1 - dy.signum() * dx.abs())
        } else {
            (start.0 + dx.signum() * dy.abs(), goal.1)
        };
        let (first, false) = self.ground_clear_line(start, corner, mover)? else {
            return None;
        };
        let (exit, false) = self.ground_clear_line(corner, goal, mover)? else {
            return None;
        };
        if first == corner {
            self.ground_lookahead(
                self.cell_index(start.0, start.1)?,
                self.cell_index(first.0, first.1)?,
                self.cell_index(exit.0, exit.1)?,
            );
        }
        Some(first)
    }

    /// Full-run clear cardinal or pure-diagonal corridor → first step + deck.
    fn ground_clear_line(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        mover: &MoverFacts,
    ) -> Option<((i32, i32), bool)> {
        let dx = goal.0 - start.0;
        let dy = goal.1 - start.1;
        if dx != 0 && dy != 0 && dx.abs() != dy.abs() {
            return None;
        }
        let sx = dx.signum();
        let sy = dy.signum();
        if sx == 0 && sy == 0 {
            return None;
        }
        let mut x = start.0;
        let mut y = start.1;
        let mut from_bridge = self.unit_on_bridge(mover.id);
        let mut first: Option<((i32, i32), bool)> = None;
        let mut prev_i = self.cell_index(x, y)?;
        loop {
            let nx = x + sx;
            let ny = y + sy;
            let ni = self.cell_index(nx, ny)?;
            let (arrive, cost) =
                self.ground_edge_with_cost(prev_i, ni, (nx, ny), from_bridge, mover)?;
            // Leave slower ground and costly wall crossings to A*.
            if cost != CELL_COST {
                return None;
            }
            if first.is_none() {
                first = Some(((nx, ny), arrive));
            }
            x = nx;
            y = ny;
            prev_i = ni;
            from_bridge = arrive;
            if x == goal.0 && y == goal.1 {
                return first.filter(|_| !mover.deck_goal || arrive);
            }
        }
    }

    /// One improving 8-neighbour step toward `goal` (Move best-effort when sealed).
    fn ground_improve_step(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        mover: &MoverFacts,
    ) -> Option<((i32, i32), bool)> {
        let start_i = self.cell_index(start.0, start.1)?;
        if mover.strict_goal {
            self.label_surface(start_i, mover);
            if self.no_surface_progress(start_i, self.cell_index(goal.0, goal.1)?, mover, false) {
                return None;
            }
        }
        let from_bridge = self.unit_on_bridge(mover.id);
        let h0 = remaining_cost(start, goal);
        let mut best: Option<((i32, i32), bool, u32)> = None;
        for &(ox, oy) in &NEIGH8 {
            let nx = start.0 + ox;
            let ny = start.1 + oy;
            let Some(ni) = self.cell_index(nx, ny) else {
                continue;
            };
            let Some((arrive, _)) =
                self.ground_edge_with_cost(start_i, ni, (nx, ny), from_bridge, mover)
            else {
                continue;
            };
            let h = remaining_cost((nx, ny), goal);
            if h >= h0 || self.obstacle_at(ni, mover).is_some() {
                continue;
            }
            let better = match best {
                None => true,
                Some((_, _, bh)) => h < bh,
            };
            if better {
                best = Some(((nx, ny), arrive, h));
            }
        }
        best.map(|(xy, bridge, _)| (xy, bridge))
    }

    /// Whether the goal cell is standable on at least one deck for this mover.
    fn ground_goal_standable(&mut self, goal_i: usize, mover: &MoverFacts) -> bool {
        if !mover.deck_goal && self.ground_fact_standable(goal_i, false, mover) {
            return true;
        }
        let (gx, gy) = self.cell_xy(goal_i);
        self.ground_path
            .terrain
            .as_ref()
            .is_some_and(|g| g.get(gx, gy).is_some_and(|c| c.has_bridge()))
            && self.ground_fact_standable(goal_i, true, mover)
    }

    /// Reverse 8-neighbour probe from `goal` toward `start`.
    ///
    /// Returns `true` only when the goal component is fully exhausted within
    /// [`SEALED_PROBE_BUDGET`] without meeting `start` — proven sealed. Budget
    /// hit, meeting `start`, or skipping an optional probe return `false`
    /// so ordinary A* keeps shortest-path semantics (no false sealed / truncation).
    fn ground_goal_sealed(
        &mut self,
        start_i: usize,
        start_bridge: bool,
        goal_i: usize,
        mover: &MoverFacts,
        dual: bool,
    ) -> bool {
        // Even when a full flood is cheap, distinguish a destination
        // without an entry edge. A vehicle can stop on the near side
        // instead of picking a closer slot across the whole formation.
        let entry_only = self.cell_count() < SEALED_MAP_CELLS;
        if entry_only && !mover.strict_goal {
            return false;
        }
        let cells = self.cell_count();
        if dual {
            self.ground_path.begin_deck_search(cells);
        } else {
            self.bfs_stamp = self.bfs_stamp.wrapping_add(1);
            if self.bfs_stamp == 0 {
                self.bfs_seen.fill(0);
                self.bfs_stamp = 1;
            }
        }
        let stamp = if dual {
            self.ground_path.stamp
        } else {
            self.bfs_stamp
        };
        self.bfs_queue.clear();
        let mut visited: u32 = 0;
        let start_node = if dual {
            pack_deck(start_i, start_bridge)
        } else {
            start_i
        };

        // Seed every standable goal deck (dual) / the single cell (legacy).
        if dual {
            if !mover.deck_goal && self.ground_fact_standable(goal_i, false, mover) {
                let node = pack_deck(goal_i, false);
                self.ground_path.seen[node] = stamp;
                self.bfs_queue.push_back(node as i32);
                visited += 1;
            }
            let (gx, gy) = self.cell_xy(goal_i);
            let has = self
                .ground_path
                .terrain
                .as_ref()
                .is_some_and(|g| g.get(gx, gy).is_some_and(|c| c.has_bridge()));
            if has && self.ground_fact_standable(goal_i, true, mover) {
                let node = pack_deck(goal_i, true);
                if self.ground_path.seen[node] != stamp {
                    self.ground_path.seen[node] = stamp;
                    self.bfs_queue.push_back(node as i32);
                    visited += 1;
                }
            }
        } else if self.ground_fact_standable(goal_i, false, mover) {
            self.bfs_seen[goal_i] = stamp;
            self.bfs_queue.push_back(goal_i as i32);
            visited += 1;
        }
        if visited == 0 {
            // Goal not standable — treated as sealed for the caller.
            return true;
        }

        // Only connectivity and component size matter to this probe. Following
        // the frontier first usually reaches the budget with fewer edge tests.
        while let Some(cur) = self.bfs_queue.pop_back() {
            let cur_u = cur as usize;
            if cur_u == start_node {
                return false;
            }
            let (cur_cell, cur_bridge) = if dual {
                unpack_deck(cur_u)
            } else {
                (cur_u, false)
            };
            let (cx, cy) = self.cell_xy(cur_cell);
            let level = dual && !cur_bridge && self.level_neighbours(cx, cy);
            for &(ox, oy) in &NEIGH8 {
                let nx = cx + ox;
                let ny = cy + oy;
                let Some(ni) = self.cell_index(nx, ny) else {
                    continue;
                };
                // Reverse edge: can `ni` step onto `cur`? Only standable
                // predecessors count (formation walls seal); matches forward
                // A* reachability without false sealed on one-way ramps.
                if dual {
                    let has_bridge = !level
                        && self
                            .ground_path
                            .terrain
                            .as_ref()
                            .is_some_and(|g| g.get(nx, ny).is_some_and(|c| c.has_bridge()));
                    for from_bridge in [false, true] {
                        if from_bridge && !has_bridge {
                            continue;
                        }
                        let pred = pack_deck(ni, from_bridge);
                        if self.ground_path.seen[pred] == stamp {
                            continue;
                        }
                        // Every queued destination already passed the standability
                        // test for this mover. Only the incoming edge is new.
                        let grid = self.ground_path.terrain.as_ref().unwrap();
                        if (!level
                            && !matches!(
                                grid.edge_ok((nx, ny), from_bridge, (cx, cy), cur_bridge),
                                EdgeLink::Open { .. }
                            ))
                            || !self.ground_fact_get_at(ni, (nx, ny), from_bridge, mover).0
                        {
                            continue;
                        }
                        if entry_only || visited >= SEALED_PROBE_BUDGET {
                            return false;
                        }
                        self.ground_path.seen[pred] = stamp;
                        self.bfs_queue.push_back(pred as i32);
                        visited += 1;
                    }
                } else {
                    if self.bfs_seen[ni] == stamp
                        || !self.ground_fact_get_at(ni, (nx, ny), false, mover).0
                    {
                        continue;
                    }
                    if !self.ground_levels.is_empty()
                        && self.ground_levels[ni].abs_diff(self.ground_levels[cur_cell]) > 1
                    {
                        continue;
                    }
                    if entry_only || visited >= SEALED_PROBE_BUDGET {
                        return false;
                    }
                    self.bfs_seen[ni] = stamp;
                    self.bfs_queue.push_back(ni as i32);
                    visited += 1;
                }
            }
        }
        true
    }

    /// After ordinary navigation fails, a free retreat need not lead
    /// into the destination. Search with stationary allies as movable
    /// obstacles. Only the first step may request clearance, never entry.
    pub(super) fn request_drive_clearance(&mut self, ui: usize, goal: (i32, i32)) -> bool {
        let u = self.units[ui];
        // A timed-out queue is already searching for a clear detour.
        // Do not send idle neighbours aside to extend that same queue.
        if self.unit_on_bridge(u.id) || !self.may_wait_for_leader(ui) {
            return false;
        }
        let mut obstructed = false;
        let mut can_yield = false;
        for (dx, dy) in NEIGH8 {
            let Some(to) = self.cell_index(u.x + dx, u.y + dy) else {
                continue;
            };
            if let Some(mark) = self.occ[to].checked_sub(1)
                && self.friendly_roadblock(ui, mark as usize)
            {
                obstructed = true;
                if self.guard_can_displace(mark as usize) {
                    can_yield = true;
                    break;
                }
            }
        }
        if !can_yield {
            return obstructed;
        }
        let mover = self.ground_mover_at(u.id, self.agents[ui].mobility, Some(ui));
        self.column_probe = Some(Probe::Clearance(ui));
        self.ground_path
            .begin_facts(self.cell_count(), self.terrain_grid().is_some());
        let step = self.ground_astar_step((u.x, u.y), goal, &mover, false, None);
        self.column_probe = None;
        let Some(cell) = step.and_then(|(x, y)| self.cell_index(x, y)) else {
            return false;
        };
        if self.ground_path.last_arrive_bridge {
            return false;
        }
        let Some(mark) = self.occ[cell].checked_sub(1) else {
            return false;
        };
        if !self.friendly_roadblock(ui, mark as usize) {
            return false;
        }
        // Only an accepted request starts a moving-traffic wait. A
        // stationary guard may resume duty at any later visit.
        if self.displace_guard_vehicle(mark as usize) {
            self.wait_for_leader(ui);
        }
        true
    }

    pub(super) fn friendly_roadblock(&self, ui: usize, oi: usize) -> bool {
        oi != ui
            && self.units.get(oi).is_some_and(|other| {
                other.hp > 0
                    && self.is_ground_drive(oi)
                    && !self.unit_on_bridge(other.id)
                    && self.allied(self.units[ui].side, other.side)
                    && self.agents[oi].move_cooldown == 0
                    && !self.agents[oi].ground_handoff
                    && !self.agents[oi].body.is_some_and(|body| body.turning)
                    && !matches!(self.agents[oi].order, Order::Move { .. })
            })
    }

    fn ground_astar_step(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        mover: &MoverFacts,
        best_effort: bool,
        corridor: Option<corridor::Corridor>,
    ) -> Option<(i32, i32)> {
        let start_i = self.cell_index(start.0, start.1)?;
        let goal_i = self.cell_index(goal.0, goal.1)?;
        let start_bridge = self.unit_on_bridge(mover.id);
        let dual = self.ground_path.terrain.is_some();

        // Blocked / unstandable goal: skip the flood (matches legacy non-dual gate;
        // dual previously expanded the whole map when the goal deck was occupied).
        if !self.ground_goal_standable(goal_i, mover) {
            return None;
        }

        if self.no_surface_progress(start_i, goal_i, mover, best_effort) {
            return None;
        }

        let span = if corridor.is_none() {
            self.span_corridor(start_i, goal_i, mover, start_bridge)
        } else {
            None
        };
        if dual
            && best_effort
            && !start_bridge
            && corridor.is_none()
            && span.is_none()
            && let Some((first, second)) = self.direct_drive(start, goal, mover)
        {
            self.ground_path.route = Some((0, 0));
            self.ground_path.last_arrive_bridge = false;
            self.ground_path.next_floor = Some(second);
            return Some(first);
        }

        if best_effort
            && !start_bridge
            && let Some(lane) = corridor
            && let Some(step) = self.direct_walk(start, goal, mover, lane)
        {
            return Some(step);
        }

        // Tiny sealed pockets: prove unreachable before A* on medium+ maps.
        if self.ground_goal_sealed(start_i, start_bridge, goal_i, mover, dual) {
            if !best_effort {
                return None;
            }
            let (step, on_bridge) = self.ground_improve_step(start, goal, mover)?;
            self.ground_path.last_arrive_bridge = on_bridge;
            return Some(step);
        }

        // A march is a bounded continuation, never evidence that its goal
        // is still reachable. Keep the usual island, goal and pocket tests.
        if mover.infantry && !mover.lone && self.has_march(mover.id) {
            if best_effort
                && !start_bridge
                && let Some(step) = self.walk_plan_step(start, goal, mover)
            {
                return Some(step);
            }
            self.ground_path.discard_detour(mover.id);
        }
        self.expand_ground_route(start, goal, mover, best_effort, corridor, span)
    }

    fn expand_ground_route(
        &mut self,
        start: (i32, i32),
        goal: (i32, i32),
        mover: &MoverFacts,
        best_effort: bool,
        corridor: Option<corridor::Corridor>,
        span: Option<usize>,
    ) -> Option<(i32, i32)> {
        let start_i = self.cell_index(start.0, start.1)?;
        let goal_i = self.cell_index(goal.0, goal.1)?;
        let start_bridge = self.unit_on_bridge(mover.id);
        let dual = self.ground_path.terrain.is_some();
        let cells = self.cell_count();
        if dual {
            self.ground_path.begin_deck_search(cells);
        } else {
            self.bfs_stamp = self.bfs_stamp.wrapping_add(1);
            if self.bfs_stamp == 0 {
                self.bfs_seen.fill(0);
                self.bfs_stamp = 1;
            }
            self.ground_path.ensure(cells);
        }
        self.ground_path.heap.clear();

        let start_node = if dual {
            pack_deck(start_i, start_bridge)
        } else {
            start_i
        };
        let stamp = if dual {
            self.ground_path.stamp
        } else {
            self.bfs_stamp
        };

        if dual {
            self.ground_path.seen[start_node] = stamp;
            self.ground_path.parent[start_node] = -1;
            self.ground_path.g[start_node] = 0;
        } else {
            self.bfs_seen[start_i] = stamp;
            self.bfs_parent[start_i] = -1;
            self.ground_path.g[start_i] = 0;
        }

        let h0 = remaining_cost(start, goal);
        self.ground_path
            .heap
            .push(Open::new(h0, 0, start_node as u32));

        // A flat corridor certifies every admitted floor cell, including
        // extensions around obstacles. An unrestricted search still needs
        // to validate the incoming edge and both bridge layers.
        let flat_floor = corridor.is_some()
            && !start_bridge
            && self.terrain_grid().is_some_and(|grid| {
                i32::from(grid.width()) == self.width && i32::from(grid.height()) == self.height
            });
        // Entry, firing and driving still check live traffic in the cell
        // probe. Passing changes the heuristic, not the edge cost. Only the
        // two probes that add traffic penalties need the weighted expansion.
        let terrain_cost_only = match self.column_probe {
            None | Some(Probe::Entry(_) | Probe::Firing(_) | Probe::Move(_) | Probe::Passing) => {
                true
            }
            Some(Probe::Clearance(_) | Probe::Overtake { .. }) => false,
        };
        let ordinary_floor = dual && corridor.is_none() && span.is_none() && terrain_cost_only;
        let mut best_node = start_node;
        let mut best_h = h0;
        let mut found = false;
        let mut found_node = start_node;
        let mut expanded = 0usize;
        if ordinary_floor
            && best_effort
            && !start_bridge
            && mover.infantry
            && let Some(steps) = self.accept_march(start, goal, mover)
        {
            // The same backtrack, admission thresholds and storage apply.
            found = true;
            found_node = pack_deck(goal_i, false);
            expanded = steps;
            self.ground_path.heap.clear();
        }

        while let Some(open) = self.ground_path.heap.pop() {
            if open.total() > mover.limit {
                break;
            }
            let (g, cur) = open.cost_and_node();
            if g != self.ground_path.g[cur] {
                continue;
            }
            let (cur_cell, cur_bridge) = if dual { unpack_deck(cur) } else { (cur, false) };
            if dual {
                if cur_cell == goal_i && (!mover.deck_goal || cur_bridge) {
                    found = true;
                    found_node = cur;
                    break;
                }
            } else if cur == goal_i {
                found = true;
                found_node = cur;
                break;
            }
            expanded += 1;
            let (cx, cy) = self.cell_xy(cur_cell);
            let level = dual && !flat_floor && !cur_bridge && self.level_neighbours(cx, cy);
            // The sector and its border have no other deck or height edge.
            // Keep directional bias, occupancy, and improved costs identical
            // to the general search, without testing both layers per edge.
            if level && ordinary_floor {
                pairs::expand_level(
                    self,
                    mover,
                    goal,
                    (cx, cy),
                    cur,
                    g,
                    &mut best_h,
                    &mut best_node,
                );
                if expanded == pairs::PAIR_AT && best_effort && !start_bridge && mover.infantry {
                    expanded += self.pair_march(start, goal, mover, &mut best_h, &mut best_node);
                }
                continue;
            }
            for (direction, &(ox, oy)) in NEIGH8.iter().enumerate() {
                let nx = cx + ox;
                let ny = cy + oy;
                let Some(ni) = self.cell_index(nx, ny) else {
                    continue;
                };
                let bias = direction as u32 + 1;
                if let Some(lane) = corridor {
                    // Corridor membership and occupancy are fixed within
                    // this search. Rejected cells may be approached from
                    // several directions, but only need one neighbourhood
                    // probe. The fallback search takes a new visit stamp.
                    let node = pack_deck(ni, false);
                    let visited = if dual {
                        self.ground_path.seen[node] == stamp
                    } else {
                        self.bfs_seen[ni] == stamp
                    };
                    if visited {
                        continue;
                    }
                    if !self.in_corridor(lane, (nx, ny), ni, mover) {
                        if flat_floor {
                            self.ground_path.seen[node] = stamp;
                        }
                        continue;
                    }
                    if flat_floor {
                        debug_assert!(
                            !cur_bridge
                                && matches!(
                                    self.terrain_grid().unwrap().edge_ok(
                                        (cx, cy),
                                        false,
                                        (nx, ny),
                                        false
                                    ),
                                    EdgeLink::Open { .. }
                                )
                        );
                        let (open, cost) = self.ground_fact_get_at(ni, (nx, ny), false, mover);
                        if !open {
                            self.ground_path.seen[node] = stamp;
                            continue;
                        }
                        let cost = self.traffic_cost(ni, (nx, ny), false, cost);
                        if let Some(ng) = g.checked_add(cost + bias) {
                            self.ground_astar_push(
                                cur,
                                node,
                                ng,
                                stamp,
                                true,
                                (nx, ny),
                                goal,
                                &mut best_h,
                                &mut best_node,
                            );
                        }
                        continue;
                    }
                }
                if dual {
                    let has_bridge = !level
                        && self
                            .ground_path
                            .terrain
                            .as_ref()
                            .is_some_and(|g| g.get(nx, ny).is_some_and(|c| c.has_bridge()));
                    for want_bridge in [false, true] {
                        if want_bridge && !has_bridge {
                            continue;
                        }
                        let node = pack_deck(ni, want_bridge);
                        if span.is_some() && self.ground_path.seen[node] == stamp {
                            continue;
                        }
                        // A positive score always has a valid cost fact.
                        // The start and rejected cells have zero score, so
                        // neither can be improved by an incoming edge.
                        let improved = if self.ground_path.seen[node] == stamp {
                            let old = self.ground_path.g[node];
                            if old <= g {
                                continue;
                            }
                            let step = self.traffic_cost(
                                ni,
                                (nx, ny),
                                want_bridge,
                                self.ground_path.fact_cost[node],
                            ) + bias;
                            let ng = g.saturating_add(step);
                            if ng >= old {
                                continue;
                            }
                            Some(ng)
                        } else {
                            None
                        };
                        // The destination may be known, but the incoming edge
                        // still needs its own elevation and deck check.
                        let grid = self.ground_path.terrain.as_ref().unwrap();
                        if !level
                            && !matches!(
                                grid.edge_ok((cx, cy), cur_bridge, (nx, ny), want_bridge),
                                EdgeLink::Open { .. }
                            )
                        {
                            continue;
                        }
                        // The deck can extend well beyond the marked banks.
                        // Occupancy is fixed during one search, so rejected
                        // floor cells need only one neighbourhood check.
                        if let Some(slot) = span
                            && !want_bridge
                            && !self.ground_path.crossings.marked(slot, ni)
                            && !self.near_corridor_object((nx, ny), mover)
                        {
                            self.ground_path.seen[node] = stamp;
                            continue;
                        }
                        let ng = if let Some(ng) = improved {
                            ng
                        } else {
                            let (standable, cost) =
                                self.ground_fact_get_at(ni, (nx, ny), want_bridge, mover);
                            if !standable {
                                // Only a node rejection is independent of direction.
                                // Never close a cell for a blocked incoming edge.
                                self.ground_path.seen[node] = stamp;
                                self.ground_path.g[node] = 0;
                                continue;
                            }
                            let Some(ng) = g.checked_add(
                                self.traffic_cost(ni, (nx, ny), want_bridge, cost) + bias,
                            ) else {
                                continue;
                            };
                            ng
                        };
                        self.ground_astar_push(
                            cur,
                            node,
                            ng,
                            stamp,
                            true,
                            (nx, ny),
                            goal,
                            &mut best_h,
                            &mut best_node,
                        );
                    }
                } else {
                    // The floor is uniform, but a projected vehicle lane still
                    // costs more to traverse than a free neighbouring cell.
                    let cost = self.traffic_cost(ni, (nx, ny), false, CELL_COST);
                    let Some(ng) = g.checked_add(cost + bias) else {
                        continue;
                    };
                    if self.bfs_seen[ni] == stamp && self.ground_path.g[ni] <= ng {
                        continue;
                    }
                    if self
                        .ground_edge_with_cost(cur_cell, ni, (nx, ny), cur_bridge, mover)
                        .is_none()
                    {
                        continue;
                    }
                    self.ground_astar_push(
                        cur,
                        ni,
                        ng,
                        stamp,
                        false,
                        (nx, ny),
                        goal,
                        &mut best_h,
                        &mut best_node,
                    );
                }
            }
        }
        let reached_bank = !found
            && best_effort
            && best_node != start_node
            && span.is_some_and(|slot| {
                let (cell, upper) = unpack_deck(best_node);
                !upper && self.reached_destination_region(slot, cell, goal_i)
            });
        if (corridor.is_some() && (!found || !self.probing_pass()))
            || (span.is_some() && !found && !reached_bank)
        {
            if found {
                return self.retain_ground_route(start_node, found_node, dual, mover);
            }
            // The optional refinement already has a validated straight
            // route to use if its restricted search runs out of openings.
            if corridor.is_some() && self.probing_ground_traffic() && !best_effort {
                return None;
            }
            // Live blockers can seal the entire corridor. Search the full
            // terrain graph before considering a best-effort destination.
            return self.expand_ground_route(start, goal, mover, best_effort, None, None);
        }
        if found {
            // The approach remains valid when the obstacle disappears.
            // Revalidate each stride, but do not cut across the cleared
            // foundation midway through an existing withdrawal.
            if mover.infantry
                && best_effort
                && !start_bridge
                && self
                    .index_of(mover.id)
                    .is_some_and(|i| self.resumes_sabotage(i))
                && let Some(step) = self.retain_ground_route(start_node, found_node, dual, mover)
            {
                return Some(step);
            }
            self.ground_path.route = Some((found_node, self.ground_path.g[found_node]));
        } else {
            self.label_surface(start_i, mover);
            if mover.strict_goal && self.no_surface_progress(start_i, goal_i, mover, false) {
                return None;
            }
        }
        let end_node = if found {
            found_node
        } else if best_effort && best_node != start_node {
            self.end_before_obstacle(best_node, dual, mover)
        } else {
            return None;
        };
        if end_node == start_node {
            return None;
        }
        // Skip cheap, direct, partial and multi-deck routes. Both thresholds
        // are admission policy only: they never truncate a running search.
        if found
            && best_effort
            && !start_bridge
            && mover.facility == 0
            && !mover.lone
            && !mover.infantry
            && (self.probing_pass()
                || (dual
                    && expanded >= detour::MIN_EXPANDED
                    && self.ground_path.g[end_node] > h0.saturating_add(detour::MIN_EXTRA_COST)))
            && let Some(i) = self.index_of(mover.id)
            && self.detour_move(i, start, goal)
        {
            self.remember_detour(start_node, end_node, mover, detour::Kind::Drive);
        } else if span.is_some()
            && found
            && mover.infantry
            && !mover.lone
            && let Some(i) = self.index_of(mover.id)
            && (self.units[i].x, self.units[i].y) == start
            && self.is_walking_infantry(i)
            && (self.follows_order(i) || self.pursuing_order(i))
        {
            self.remember_detour(start_node, end_node, mover, detour::Kind::Crossing);
        } else if ordinary_floor
            && found
            && best_effort
            && !start_bridge
            && expanded >= detour::MIN_MARCH_EXPANDED
            && self.march_order(start, goal, mover)
        {
            self.remember_detour(start_node, end_node, mover, detour::Kind::March);
        }
        // Keep the child of the first step as we backtrack. No additional
        // search or path allocation is needed to look ahead one turn.
        let mut second = None;
        let mut cur = end_node as i32;
        let mut prev = if dual {
            self.ground_path.parent[end_node]
        } else {
            self.bfs_parent[end_node]
        };
        while prev >= 0 && prev != start_node as i32 {
            second = Some(cur as usize);
            cur = prev;
            prev = if dual {
                self.ground_path.parent[cur as usize]
            } else {
                self.bfs_parent[cur as usize]
            };
        }
        if prev != start_node as i32 {
            return None;
        }
        let (step_cell, step_bridge) = if dual {
            unpack_deck(cur as usize)
        } else {
            (cur as usize, false)
        };
        self.ground_path.last_arrive_bridge = step_bridge;
        let first = self.cell_xy(step_cell);
        if !start_bridge
            && !step_bridge
            && !mover.infantry
            && matches!(mover.mode, MOBILITY_LAND | MOBILITY_WATER)
            && let Some(node) = second
        {
            let (exit, bridge) = if dual {
                unpack_deck(node)
            } else {
                (node, false)
            };
            if !bridge {
                self.ground_lookahead(start_i, step_cell, exit);
            }
        }
        Some(first)
    }

    /// A route that does not lead to its goal is no reason to cross a
    /// structure. Cut it at the last cell before the first one.
    fn end_before_obstacle(&self, mut end: usize, dual: bool, mover: &MoverFacts) -> usize {
        if mover.breach == 0 {
            return end;
        }
        let parents = if dual {
            &self.ground_path.parent
        } else {
            &self.bfs_parent
        };
        let mut node = end as i32;
        while node >= 0 && parents[node as usize] >= 0 {
            let at = node as usize;
            let (cell, deck) = if dual { unpack_deck(at) } else { (at, false) };
            if !deck && self.obstacle_at(cell, mover).is_some() {
                end = parents[at] as usize;
            }
            node = parents[at];
        }
        end
    }

    /// The same wall and bend rules apply to searched and retained edges.
    fn ground_lookahead(&mut self, from: usize, step: usize, exit: usize) {
        let start = self.cell_xy(from);
        let first = self.cell_xy(step);
        let next = self.cell_xy(exit);
        self.ground_path.next_floor = Some(next);
        let a = (first.0 - start.0, first.1 - start.1);
        let b = (next.0 - first.0, next.1 - first.1);
        // Preserve the two admitted edges. A straight shortcut from start
        // to exit can cut across the rock beside a ramp.
        if a != b
            && a.0 * b.0 + a.1 * b.1 >= 0
            && self.drive_floor_joins(from, step, a)
            && self.drive_floor_joins(step, exit, b)
        {
            self.ground_path.following = Some(next);
        }
    }

    /// Admission for the selected cell uses the actual vehicle's speed class.
    /// No move out of that cell, or route to a resource, is required to appear.
    pub fn free_vehicle_cell_open(&mut self, (x, y): (i32, i32), speed: SpeedClass) -> bool {
        let Some(cell) = self.cell_index(x, y) else {
            return false;
        };
        if !self.cell_playable(x, y)
            || !self.spawn_cell_open(x, y, MOBILITY_LAND)
            || self.apron_cells.contains_key(&cell)
        {
            return false;
        }
        let mut mover = self.ground_mover_at(0, MOBILITY_LAND, None);
        mover.speed = speed;
        self.ground_cell_ok_at(cell, false, &mover)
    }

    /// Search from the building anchor, using its underlying terrain zone.
    /// Wheel admission belongs to the search, independent of final placement.
    pub fn nearby_free_vehicle_cell(
        &mut self,
        anchor: (i32, i32),
        walls: WallPass,
        reject_overlays: bool,
    ) -> Option<(i32, i32)> {
        self.ensure_occupancy();
        let wheel = self.ground_mover_at(0, MOBILITY_LAND, None);
        let mut zone = wheel;
        if walls == WallPass::All
            || (walls == WallPass::Crushable
                && self
                    .terrain_grid()
                    .is_some_and(TerrainGrid::has_crushable_walls))
        {
            zone.crush_walls = walls;
        }
        let origin = self.ensure_islands(&zone).and_then(|()| {
            let width = self.terrain_grid()?.width();
            TerrainGrid::island_at(
                self.ground_path.islands.active(),
                width,
                anchor.0,
                anchor.1,
                false,
            )
        });
        let frame = self.tick.saturating_sub(1);
        let level = self.ground_level(anchor.0, anchor.1);
        self.nearby_ground_for(anchor, &wheel, level, 1, frame, |cell, x, y| {
            // A drive-through bib is still part of a building at placement.
            if self.apron_cells.contains_key(&cell) {
                return None;
            }
            if let Some(grid) = self.terrain_grid() {
                if grid.cells()[cell].has_bridge() {
                    return None;
                }
                if let Some(id) = origin {
                    let plane = self.ground_path.islands.active();
                    if TerrainGrid::island_at(plane, grid.width(), x, y, false) != Some(id) {
                        return None;
                    }
                }
            }
            if reject_overlays
                && (self.mineral_present_at(cell)
                    || self.field.overlay_blocks_crate(x, y)
                    || self.field_has_live_crate(x, y))
            {
                return None;
            }
            Some(false)
        })
    }

    /// Legacy single-deck edge probe (tests / callers without deck state).
    #[inline]
    pub(super) fn ground_edge_ok(&self, from: usize, to: usize, mode: u8, id: u32) -> bool {
        let mover = self.ground_mover_facts(id, mode);
        self.ground_edge_arrive(from, to, self.unit_on_bridge(id), &mover)
            .is_some()
    }

    /// Walk the two-level graph in stride order for building ingress.
    /// A footprint cell is excluded even if a friendly lane crosses it.
    pub(super) fn ground_approach(
        &mut self,
        ui: usize,
        inside: impl Fn(i32, i32) -> bool,
        accepts: impl Fn(&Self, i32, i32, bool) -> bool,
    ) -> Option<(i32, i32)> {
        let u = self.units[ui];
        let mover = self.ground_mover_at(u.id, self.agents[ui].mobility, Some(ui));
        let start = pack_deck(self.cell_index(u.x, u.y)?, self.unit_on_bridge(u.id));
        self.ground_path.begin_deck_search(self.cell_count());
        let stamp = self.ground_path.stamp;
        self.ground_path.seen[start] = stamp;
        self.bfs_queue.clear();
        self.bfs_queue.push_back(start as i32);
        while let Some(node) = self.bfs_queue.pop_front() {
            let (from, upper) = unpack_deck(node as usize);
            let (x, y) = self.cell_xy(from);
            if accepts(self, x, y, upper) {
                return Some((x, y));
            }
            for (dx, dy) in NEIGH8 {
                let (nx, ny) = (x + dx, y + dy);
                let Some(to) = self.cell_index(nx, ny) else {
                    continue;
                };
                if inside(nx, ny) {
                    continue;
                }
                let decks = self.terrain_grid()?.cells()[to].has_bridge();
                for deck in [false, true] {
                    let next = pack_deck(to, deck);
                    if (deck && !decks) || self.ground_path.seen[next] == stamp {
                        continue;
                    }
                    if self
                        .ground_edge_arrive_deck(from, to, upper, deck, &mover)
                        .is_some()
                    {
                        self.ground_path.seen[next] = stamp;
                        self.bfs_queue.push_back(next as i32);
                    }
                }
            }
        }
        None
    }

    /// Resolve whether `from → to` is legal and which deck we arrive on.
    pub(super) fn ground_edge_arrive(
        &self,
        from: usize,
        to: usize,
        from_bridge: bool,
        mover: &MoverFacts,
    ) -> Option<bool> {
        if self.ground_path.terrain.is_some() {
            let (tx, ty) = self.cell_xy(to);
            let has_to = self
                .ground_path
                .terrain
                .as_ref()
                .is_some_and(|g| g.get(tx, ty).is_some_and(|c| c.has_bridge()));
            // Prefer staying on / entering a deck when possible.
            for want in [true, false] {
                if want && !has_to {
                    continue;
                }
                if let Some(arrive) =
                    self.ground_edge_arrive_deck(from, to, from_bridge, want, mover)
                {
                    return Some(arrive);
                }
            }
            return None;
        }
        if !self.ground_cell_ok_at(to, false, mover) {
            return None;
        }
        if !self.ground_levels.is_empty() {
            let a = self.ground_levels[from];
            let b = self.ground_levels[to];
            if a.abs_diff(b) > 1 {
                return None;
            }
        }
        Some(false)
    }

    /// Return both facts from one probe so a straight run does not look up
    /// every destination again to check its travel cost.
    fn ground_edge_with_cost(
        &mut self,
        from: usize,
        to: usize,
        xy: (i32, i32),
        from_bridge: bool,
        mover: &MoverFacts,
    ) -> Option<(bool, u32)> {
        if let Some(grid) = self.ground_path.terrain.as_ref() {
            let origin = self.cell_xy(from);
            let has_to = grid.get(xy.0, xy.1).is_some_and(|c| c.has_bridge());
            for want in [true, false] {
                if want && !has_to {
                    continue;
                }
                let grid = self.ground_path.terrain.as_ref()?;
                let EdgeLink::Open { to_bridge, .. } = grid.edge_ok(origin, from_bridge, xy, want)
                else {
                    continue;
                };
                let (ok, cost) = self.ground_fact_get_at(to, xy, to_bridge, mover);
                if ok {
                    return Some((to_bridge, cost));
                }
            }
            return None;
        }
        let (ok, cost) = self.ground_fact_get_at(to, xy, false, mover);
        if !ok {
            return None;
        }
        if !self.ground_levels.is_empty() {
            let a = self.ground_levels[from];
            let b = self.ground_levels[to];
            if a.abs_diff(b) > 1 {
                return None;
            }
        }
        Some((false, cost))
    }

    fn ground_edge_arrive_deck(
        &self,
        from: usize,
        to: usize,
        from_bridge: bool,
        want_to: bool,
        mover: &MoverFacts,
    ) -> Option<bool> {
        let arrive = self.ground_edge_link_deck(from, to, from_bridge, want_to)?;
        if !self.ground_cell_ok_at(to, arrive, mover) {
            return None;
        }
        Some(arrive)
    }

    /// Elevation / bridge geometry only (no standability).
    #[inline]
    fn ground_edge_link_deck(
        &self,
        from: usize,
        to: usize,
        from_bridge: bool,
        want_to: bool,
    ) -> Option<bool> {
        let grid = self.ground_path.terrain.as_ref()?;
        let (fx, fy) = self.cell_xy(from);
        let (tx, ty) = self.cell_xy(to);
        match grid.edge_ok((fx, fy), from_bridge, (tx, ty), want_to) {
            EdgeLink::Blocked => None,
            EdgeLink::Open { to_bridge, .. } => Some(to_bridge),
        }
    }

    /// Record an admitted edge with a strictly better cost. Keep stale heap
    /// entries until pop so the (f, g, cell) ordering is unchanged.
    #[allow(clippy::too_many_arguments)]
    fn ground_astar_push(
        &mut self,
        cur: usize,
        next_node: usize,
        ng: u32,
        stamp: u32,
        dual: bool,
        nxy: (i32, i32),
        goal: (i32, i32),
        best_h: &mut u32,
        best_node: &mut usize,
    ) {
        if dual {
            self.ground_path.seen[next_node] = stamp;
            self.ground_path.parent[next_node] = cur as i32;
        } else {
            self.bfs_seen[next_node] = stamp;
            self.bfs_parent[next_node] = cur as i32;
        }
        self.ground_path.g[next_node] = ng;
        // A passing lane may rejoin with one diagonal at the far end.
        // Bounding by the actual minimum stride count keeps equally short
        // routes from cutting straight back in front of moving traffic.
        let h = if self.probing_pass() && !self.probing_overtake() {
            nxy.0
                .abs_diff(goal.0)
                .max(nxy.1.abs_diff(goal.1))
                .saturating_mul(CELL_COST)
        } else {
            remaining_cost(nxy, goal)
        };
        if h < *best_h {
            *best_h = h;
            *best_node = next_node;
        }
        let f = ng.saturating_add(h);
        self.ground_path
            .heap
            .push(Open::new(f, ng, next_node as u32));
    }

    #[inline]
    fn fact_idx(&self, cell: usize, on_bridge: bool) -> usize {
        if self.ground_path.terrain.is_some() {
            pack_deck(cell, on_bridge)
        } else {
            cell
        }
    }

    /// Stamp-gated standability; fills the cost for later edges.
    #[inline]
    fn ground_fact_standable(&mut self, cell: usize, on_bridge: bool, mover: &MoverFacts) -> bool {
        self.ground_fact_get(cell, on_bridge, mover).0
    }

    #[inline]
    fn ground_fact_get(&mut self, cell: usize, on_bridge: bool, mover: &MoverFacts) -> (bool, u32) {
        self.ground_fact_get_at(cell, self.cell_xy(cell), on_bridge, mover)
    }

    /// Neighbour loops already have the coordinates that produced this index.
    #[inline]
    fn ground_fact_get_at(
        &mut self,
        cell: usize,
        xy: (i32, i32),
        on_bridge: bool,
        mover: &MoverFacts,
    ) -> (bool, u32) {
        let idx = self.fact_idx(cell, on_bridge);
        if idx < self.ground_path.fact_stamp.len()
            && self.ground_path.fact_stamp[idx] == self.ground_path.fact_gen
        {
            return (
                self.ground_path.fact_ok[idx] != 0,
                self.ground_path.fact_cost[idx],
            );
        }
        let (ok, cost) = self.ground_cell_probe(cell, xy, on_bridge, mover);
        if idx < self.ground_path.fact_stamp.len() {
            self.ground_path.fact_stamp[idx] = self.ground_path.fact_gen;
            self.ground_path.fact_ok[idx] = u8::from(ok);
            self.ground_path.fact_cost[idx] = cost;
        }
        (ok, cost)
    }

    #[inline]
    pub(super) fn ground_cell_ok_at(
        &self,
        cell: usize,
        on_bridge: bool,
        mover: &MoverFacts,
    ) -> bool {
        self.ground_cell_probe(cell, self.cell_xy(cell), on_bridge, mover)
            .0
    }

    /// Standability + destination cost (once per probe; facts cache the pair).
    #[inline]
    fn ground_cell_probe(
        &self,
        cell: usize,
        at: (i32, i32),
        on_bridge: bool,
        mover: &MoverFacts,
    ) -> (bool, u32) {
        let facts = self.ground_cell_facts(cell, at, on_bridge, mover);
        let (open, speed) = self.open_or_breach(cell, on_bridge, mover, facts);
        let mut cost = terrain_cost(speed);
        // Price losing a friendly segment in route selection only. The
        // vehicle still crosses at the speed of the underlying surface.
        if open
            && !on_bridge
            && self.terrain_grid().is_some_and(|g| g.cells()[cell].wall)
            && self.friendly_wall(at, mover)
        {
            cost *= 60;
        }
        (open, cost)
    }

    fn ground_cell_facts(
        &self,
        cell: usize,
        (x, y): (i32, i32),
        on_bridge: bool,
        mover: &MoverFacts,
    ) -> (bool, u16) {
        // Test the physical floor only for a ground node. A bridge deck has
        // its own surface speed, independent of water and cliffs underneath.
        if on_bridge {
            if !self.deck_allowed(cell, mover.mode)
                || !self
                    .terrain_grid()
                    .is_some_and(|g| g.cells()[cell].has_bridge())
            {
                return (false, 0);
            }
        } else if !self.ground_surface_allows(cell, mover.mode, mover.speed) {
            return (false, 0);
        }
        let mut speed: u16 = 1000;
        if let Some(grid) = self.ground_path.terrain.as_ref() {
            speed = grid.passable_speed(
                x,
                y,
                mover.speed,
                mover.infantry,
                on_bridge,
                mover.crush_walls,
            );
            if speed == 0 {
                return (false, 0);
            }
        }
        if mover.lone && !self.fixed_mark(cell, on_bridge, mover) {
            let spot = !mover.infantry
                || on_bridge
                || self.terrain_object_mask(x, y).is_none_or(|mask| {
                    crate::map::INFANTRY_SUB_CELLS
                        .into_iter()
                        .any(|sub| !crate::map::OccupationBits::test(sub, mask))
                });
            return (spot, speed);
        }
        // Optional TileMap deck marks (high bridge upper vs lower).
        if self.ground_path.tiles.width() > 0
            && self
                .ground_path
                .tiles
                .deck_blocked(x, y, on_bridge, mover.id)
        {
            return (false, speed);
        }
        // Keep normal surface, deck and obstruction checks. No global
        // occupancy changes are needed to plan up to the first contact.
        if mover.facility != 0 && !on_bridge && self.layer_mark(cell, mover.mode) == mover.facility
        {
            return (true, speed);
        }
        if let Some((side, house)) = mover.walker {
            let upper = on_bridge && self.high_deck_at(cell);
            return (
                self.walk_cell_open_for(cell, upper, mover.id, side, house, true),
                speed,
            );
        }
        if on_bridge && self.high_deck_at(cell) {
            let Some(deck) = self.deck_traffic.get(&cell) else {
                return (true, speed);
            };
            if deck.id == mover.id {
                return (true, speed);
            }
            let soft = mover.infantry
                && mover.sub.is_some_and(|sub| {
                    self.mark_is_living_infantry(self.deck_mark(cell, true))
                        && !deck.slots.blocks(sub, mover.id)
                        && deck.slots.pick_free(sub).is_some()
                });
            let crush = !mover.infantry
                && self
                    .index_of(mover.id)
                    .is_some_and(|ui| self.can_crush_cell(ui, cell, true));
            return (soft || crush, speed);
        }
        // Infantry: same-cell peers only block matching sub-cells.
        if mover.infantry {
            if !on_bridge && let Some(mask) = self.terrain_object_mask(x, y) {
                let available = crate::map::INFANTRY_SUB_CELLS.into_iter().any(|sub| {
                    !crate::map::OccupationBits::test(sub, mask)
                        && !self.sub_cell_blocks_ground(x, y, sub, mover.id)
                        && self.infantry_layer_soft(cell, mover.id, sub)
                });
                return (available, speed);
            }
            if let Some(sub) = mover.sub {
                if self.ground_path.tiles.width() > 0
                    && self.sub_cell_blocks_ground(x, y, sub, mover.id)
                {
                    return (false, speed);
                }
                // Soft: another infantry on the same layer with a different sub-cell
                // does not seal the tile for pathing.
                if !self.route_layer_blocked(cell, mover.mode, mover.id) {
                    return (true, speed);
                }
                // Layer mark occupied: allow when the occupant is infantry on a
                // different sub-cell (formation neighbour avoidance stays soft).
                return (self.infantry_layer_soft(cell, mover.id, sub), speed);
            }
        }
        (!self.route_layer_blocked(cell, mover.mode, mover.id), speed)
    }

    /// Route planning and goal selection must accept every spot that the
    /// actual stride can reserve. Probing must never advance the walk RNG.
    pub(super) fn walk_cell_open(&self, cell: usize, upper: bool, id: u32, side: u8) -> bool {
        let house = if self.campaign {
            self.mission_house(id)
        } else {
            None
        };
        self.walk_cell_open_for(cell, upper, id, side, house, false)
    }

    // A mission house may field both placed and arriving infantry. Tactical
    // side alone neither identifies that house nor conveys its alliances.
    fn walk_cell_open_for(
        &self,
        cell: usize,
        upper: bool,
        id: u32,
        side: u8,
        house: Option<u32>,
        planning: bool,
    ) -> bool {
        let depot = if upper { None } else { self.depot_on(cell) };
        if depot.is_some_and(|depot| !self.crew_may_cross(depot, cell, id)) {
            return false;
        }
        let mark = self.deck_mark(cell, upper);
        if mark != 0 {
            let index = mark as usize - 1;
            let Some(other) = self.units.get(index) else {
                return false;
            };
            // Unloading and immediate placement require an actual free spot.
            let via_gate = planning && !upper && self.gate_route(index, id);
            if other.id != id && depot != Some(other.id) && !via_gate {
                if other.kind != KIND_INFANTRY || other.hp <= 0 {
                    return false;
                }
                let friendly = if house.is_some()
                    && let Some(owner) = self.controlling_house(index)
                {
                    self.considers_friendly(side, house, other.side, Some(owner))
                } else {
                    self.orders_allied(side, other.side)
                };
                if !friendly {
                    return false;
                }
            }
        }
        let (x, y) = self.cell_xy(cell);
        let (slots, mask) = if upper {
            (self.deck_traffic.get(&cell).map(|d| &d.slots), None)
        } else {
            (
                self.occ_subs.sub_slots(x, y),
                self.terrain_object_mask(x, y),
            )
        };
        crate::map::INFANTRY_SUB_CELLS.into_iter().any(|sub| {
            mask.is_none_or(|m| !crate::map::OccupationBits::test(sub, m))
                && slots.is_none_or(|s| !s.blocks(sub, id))
                && (upper || !self.sub_cell_blocks_ground(x, y, sub, id))
        })
    }

    /// Sub-cell soft block: only living ground (non-fly) infantry on this tile.
    /// Air occupants may leave a stale sub claim after lift; they must not seal
    /// ground cross-layer pathing.
    fn sub_cell_blocks_ground(&self, x: i32, y: i32, sub: u8, self_id: u32) -> bool {
        let Some(holder) = self
            .ground_path
            .tiles
            .sub_slots(x, y)
            .and_then(|s| s.get(sub))
        else {
            return false;
        };
        if holder == self_id {
            return false;
        }
        let Some(ui) = self.index_of(holder) else {
            return false;
        };
        let other = &self.units[ui];
        if other.hp <= 0 || other.x != x || other.y != y {
            return false;
        }
        if self.agents[ui].mobility == MOBILITY_FLY {
            return false;
        }
        other.kind == KIND_INFANTRY
    }

    fn ensure_islands(&mut self, facts: &MoverFacts) -> Option<()> {
        let key = IslandKey {
            speed: facts.speed,
            infantry: facts.infantry,
            crush_walls: facts.crush_walls,
        };
        let grid = self.ground_path.terrain.as_ref()?;
        self.ground_path.islands.islands_for(grid, key);
        Some(())
    }

    pub fn unit_on_bridge(&self, id: u32) -> bool {
        self.index_of(id).is_some_and(|ui| {
            self.units[ui].hp > 0 && self.agents[ui].motion.flags & super::FLAG_ON_BRIDGE != 0
        })
    }

    /// Sparse assignments are kept in ascending unit ID order.
    pub(super) fn assigned_sub_cells(&self) -> impl ExactSizeIterator<Item = (u32, u8)> + '_ {
        self.ground_path
            .sub_ids
            .iter()
            .copied()
            .zip(self.ground_path.sub_vals.iter().copied())
    }

    /// The preferred infantry sub-cell, if assigned. This does not reserve a slot.
    #[inline]
    pub fn unit_sub_cell(&self, id: u32) -> Option<u8> {
        match self.ground_path.sub_ids.binary_search(&id) {
            Ok(i) => Some(self.ground_path.sub_vals[i]),
            Err(_) => None,
        }
    }

    /// Soft formation: peer infantry on another sub-cell is not a hard wall.
    fn infantry_layer_soft(&self, cell: usize, self_id: u32, self_sub: u8) -> bool {
        let occ = self.layer_mark(cell, super::MOBILITY_LAND);
        if occ == 0 {
            return true;
        }
        let oi = (occ as usize).saturating_sub(1);
        if oi >= self.units.len() {
            return false;
        }
        let other = &self.units[oi];
        if other.id == self_id {
            return true;
        }
        // Stale ground mark after lift: air peers never seal land pathing.
        if self.agents[oi].mobility == MOBILITY_FLY {
            return true;
        }
        if other.kind != KIND_INFANTRY {
            return false;
        }
        match self.unit_sub_cell(other.id) {
            Some(sub) => sub != self_sub,
            None => false,
        }
    }
}

/// Nearby goals repeat the same integer roots across a formation. The
/// read-only 64 KiB table is shared by every battle and contains no map data.
const NEAR: usize = 128;
static NEAR_COST: [[u32; NEAR]; NEAR] = {
    let mut costs = [[0; NEAR]; NEAR];
    let mut x = 0;
    while x < NEAR {
        let mut y = 0;
        while y <= x {
            let cost = distance_cost(x as u64, y as u64);
            costs[x][y] = cost;
            costs[y][x] = cost;
            y += 1;
        }
        x += 1;
    }
    costs
};

const fn distance_cost(dx: u64, dy: u64) -> u32 {
    let squared = (dx * dx).saturating_add(dy * dy);
    squared
        .saturating_mul((CELL_COST * CELL_COST) as u64)
        .isqrt() as u32
}

/// Euclidean priority in thousandths, rounded down once. This can exceed
/// the cost of a diagonal route and favours early progress on both axes.
#[inline]
fn remaining_cost(at: (i32, i32), goal: (i32, i32)) -> u32 {
    let dx = at.0.abs_diff(goal.0);
    let dy = at.1.abs_diff(goal.1);
    if dx < NEAR as u32 && dy < NEAR as u32 {
        NEAR_COST[dx as usize][dy as usize]
    } else {
        distance_cost(u64::from(dx), u64::from(dy))
    }
}

/// Apply the destination's speed before adding the compass bias.
#[inline]
fn terrain_cost(speed: u16) -> u32 {
    match speed {
        1000 => CELL_COST,
        0 => 0,
        _ => (CELL_COST * 1000).div_ceil(u32::from(speed)),
    }
}

// Medium+ maps run a reverse sealed probe before A*; Move best-effort improves
// locally when the goal pocket is proven sealed. MoverFacts caches speed /
// infantry / sub-cell for the search so neighbour expand skips id lookups.
// Scratch cell facts reuse standability + route cost within one ground_step.

#[cfg(test)]
mod tests;
