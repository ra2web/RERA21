//! Wall purchases become terrain overlays. A placed segment belongs to a
//! house, but its art connects to the same material even across ownership.
use super::{Battle, Field, FieldOverlay};
use crate::battle::rings::spread_offsets;

/// Clockwise, in the low-bit order used by the wall art.
const DIRECTIONS: [(i16, i16); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

/// Map building that participates in initial ownership without a tactical unit.
#[derive(Clone, Copy, Debug)]
pub struct WallSite {
    pub origin: [i32; 2],
    pub foundation: [i32; 2],
    pub side: u8,
    pub house: u32,
    pub visit: u64,
    pub source_row: usize,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WallMaterial {
    pub overlay: u16,
    pub strength: u16,
    pub crushable: bool,
    pub range: u16,
    pub damage_levels: u8,
    pub wood: bool,
    pub sellable: bool,
}

impl Field {
    pub(super) fn detach_wall(&mut self, old: FieldOverlay) {
        self.wall_owners.remove(&(old.y, old.x));
        self.map_walls.remove(&(old.y, old.x));
        self.update_links(old, false);
    }

    /// Change just the two facing bits at each shared edge. Preserve damage
    /// stages, other connections and the frame of untouched authored walls.
    fn update_links(&mut self, wall: FieldOverlay, connect: bool) -> u8 {
        let mut links = 0;
        for (dir, (dx, dy)) in DIRECTIONS.into_iter().enumerate() {
            let (Some(x), Some(y)) = (wall.x.checked_add(dx), wall.y.checked_add(dy)) else {
                continue;
            };
            let Some(&i) = self.overlay_at.get(&(x, y)) else {
                continue;
            };
            let neighbor = &mut self.overlays[i];
            if neighbor.wall_hp == 0 || neighbor.overlay_id != wall.overlay_id {
                continue;
            }
            let opposite = 1 << (dir ^ 2);
            if connect {
                links |= 1 << dir;
                neighbor.value |= opposite;
            } else {
                neighbor.value &= !opposite;
            }
        }
        links
    }

    fn wall(&self, x: i16, y: i16) -> Option<&FieldOverlay> {
        let overlay = &self.overlays[*self.overlay_at.get(&(x, y))?];
        (overlay.wall_hp > 0).then_some(overlay)
    }
}

impl Battle {
    pub fn bind_wall_types(&mut self, materials: &[WallMaterial]) {
        self.field.wall_types.clear();
        self.field.wall_types.extend_from_slice(materials);
    }

    pub fn wall_type(&self, id: u16) -> Option<WallMaterial> {
        self.field
            .wall_types
            .get(usize::from(id))
            .copied()
            .filter(|w| w.strength != 0)
    }

    /// Weapon hits advance wall art stages. A direct crusher and an
    /// untyped terrain barrier still use the terrain damage operation.
    pub(in crate::battle) fn wall_blast(
        &mut self,
        (x, y): (i32, i32),
        spread: u16,
        damage: i32,
        wood_only: bool,
    ) {
        if self.field.live_walls == 0 {
            return;
        }
        // Integer form of trunc(CellSpread + 0.99) for a fixed-point spread.
        let radius = (i32::from(spread) + 253) / 256;
        for (dx, dy) in spread_offsets(radius) {
            let (cx, cy) = (x + dx, y + dy);
            if !self
                .terrain_grid()
                .and_then(|g| g.get(cx, cy))
                .is_some_and(|c| c.wall)
            {
                continue;
            }
            let Some(segment) = self.field_wall(cx, cy).copied() else {
                continue;
            };
            let Some(material) = self.wall_type(segment.overlay_id) else {
                continue;
            };
            if !wood_only || material.wood {
                self.hit_wall(segment, material, damage);
            }
        }
    }

    fn hit_wall(&mut self, segment: FieldOverlay, wall: WallMaterial, damage: i32) {
        if damage != -1
            && damage < i32::from(wall.strength)
            && self.scenario_rng.range(0..=u32::from(wall.strength)) as i32 >= damage
        {
            return;
        }
        let key = (segment.x, segment.y);
        let stage = (segment.value >> 4) + 1;
        let links = segment.value & 15;
        if stage < wall.damage_levels {
            let i = self.field.overlay_at[&key];
            self.field.overlays[i].value = (stage << 4) | links;
        }
        let (x, y) = (i32::from(segment.x), i32::from(segment.y));
        let last = stage + 1 == wall.damage_levels;
        if last && wall.damage_levels > 2 {
            // Only pristine neighbors can receive this hit. Their first stage
            // cannot itself be penultimate, so recursion is one level deep.
            for (dx, dy) in DIRECTIONS {
                if let Some(neighbor) = self
                    .field_wall(x + i32::from(dx), y + i32::from(dy))
                    .copied()
                    .filter(|o| o.overlay_id == wall.overlay && o.value >> 4 == 0)
                {
                    self.hit_wall(neighbor, wall, 200);
                }
            }
        }
        if damage == -1 || stage >= wall.damage_levels || (last && links == 0) {
            self.field_clear_overlay(x, y);
        }
    }

    pub fn field_wall(&self, x: i32, y: i32) -> Option<&FieldOverlay> {
        if self.field.live_walls == 0 {
            return None;
        }
        self.field.wall(x.try_into().ok()?, y.try_into().ok()?)
    }

    /// Resolve the nearest structure once, before any capture or demolition.
    /// Use the original object order to break equal-distance ties.
    pub fn bind_map_walls(&mut self) {
        self.bind_map_walls_with(&[], &[]);
    }

    /// WallOwner is checked before distance. An ineligible building cannot
    /// screen a more distant neighbor. Hidden buildings have no unit index.
    pub fn bind_map_walls_with(&mut self, sites: &[WallSite], excluded: &[u32]) {
        if self.field.live_walls == 0 {
            return;
        }
        struct Source {
            center: [i32; 3],
            order: (u64, Option<usize>),
            side: u8,
            house: Option<u32>,
        }
        let excluded: alloc::collections::BTreeSet<u32> = excluded.iter().copied().collect();
        let terrain = self.ground_path.terrain.as_ref();
        let floor = |x, y| terrain?.get(x, y).map(|c| c.surface_z(false, 0, 0));
        let mut buildings: alloc::vec::Vec<_> = self
            .units
            .iter()
            .enumerate()
            .filter(|(_, unit)| unit.kind == crate::battle::KIND_BASE && unit.hp > 0)
            .map(|(i, unit)| Source {
                center: self.object_center_256(i),
                order: (self.sight_visit_order(i), None),
                side: unit.side,
                house: self.controlling_house(i),
            })
            .filter(|b| b.house.is_none_or(|h| !excluded.contains(&h)))
            .collect();
        for site in sites.iter().filter(|s| !excluded.contains(&s.house)) {
            let [x, y] = site.origin;
            let [w, h] = site.foundation;
            let Some(z) = floor(x, y) else { continue };
            if !(1..=i32::from(u16::MAX)).contains(&w) || !(1..=i32::from(u16::MAX)).contains(&h) {
                continue;
            }
            let center = |v: i32, size: i32| v * 256 + (size - 1) * 128;
            buildings.push(Source {
                center: [center(x, w), center(y, h), z],
                order: (site.visit, Some(site.source_row)),
                side: site.side,
                house: Some(site.house),
            });
        }
        buildings.sort_unstable_by_key(|b| (b.center[0], b.order));
        for wall in self.field.overlays.iter().filter(|o| o.wall_hp > 0) {
            let key = (wall.y, wall.x);
            if self.field.wall_owners.contains_key(&key) || self.field.map_walls.contains_key(&key)
            {
                continue;
            }
            let x = i32::from(wall.x) * 256;
            let y = i32::from(wall.y) * 256;
            let z = floor(i32::from(wall.x), i32::from(wall.y)).unwrap_or(0);
            let split = buildings.partition_point(|b| b.center[0] < x);
            let mut best = (i64::MAX, (u64::MAX, Some(usize::MAX)));
            let mut owner = None;
            let mut visit = |b: &Source| {
                let [cx, cy, cz] = b.center;
                let dx = i64::from(x - cx);
                if dx.abs() > best.0 {
                    return false;
                }
                let dy = i64::from(y - cy);
                let dz = i64::from(z - cz);
                let rank = ((dx * dx + dy * dy + dz * dz).isqrt(), b.order);
                if rank < best {
                    best = rank;
                    owner = Some((b.side, b.house));
                }
                true
            };
            let _ = buildings[split..].iter().all(&mut visit);
            let _ = buildings[..split].iter().rev().all(visit);
            if let Some(value) = owner {
                self.field.map_walls.insert(key, value);
            }
        }
    }

    pub(in crate::battle) fn wall_house(&self, x: i32, y: i32) -> Option<(u8, Option<u32>)> {
        let key = (y.try_into().ok()?, x.try_into().ok()?);
        self.field.map_walls.get(&key).copied().or_else(|| {
            let side = self.wall_owner(x, y)?;
            Some((side, self.viewer_house(side)))
        })
    }

    /// Ownership of purchased segments, used by construction and sale.
    pub fn wall_owner(&self, x: i32, y: i32) -> Option<u8> {
        self.field
            .wall_owners
            .get(&(y.try_into().ok()?, x.try_into().ok()?))
            .copied()
    }

    /// The map already supplies static walls. Yield only additional segments
    /// in the inclusive visible rectangle, in deterministic row-major order.
    pub fn placed_walls(
        &self,
        min: (i32, i32),
        max: (i32, i32),
    ) -> impl Iterator<Item = (&FieldOverlay, u8)> + '_ {
        let row = |v: i32| v.clamp(0, i32::from(i16::MAX)) as i16;
        let first = row(min.1);
        let last = row(max.1).max(first);
        self.field
            .wall_owners
            .range((first, 0)..=(last, i16::MAX))
            .filter_map(move |(&(y, x), &owner)| {
                if !(min.0..=max.0).contains(&i32::from(x))
                    || !(min.1..=max.1).contains(&i32::from(y))
                {
                    return None;
                }
                Some((self.field.wall(x, y)?, owner))
            })
    }

    pub fn can_place_wall(&self, x: i32, y: i32) -> bool {
        self.terrain_grid()
            .and_then(|g| g.get(x, y))
            .is_some_and(|c| c.ramp == 0 && !c.has_bridge() && !c.terrain_object)
            && i16::try_from(x).is_ok()
            && i16::try_from(y).is_ok()
            && !self.field.overlay_blocks_crate(x, y)
            && self.can_build(x, y, 1, 1)
    }

    /// One span length per direction, excluding both endpoints. A blocker
    /// before the matching endpoint invalidates the whole ray, not the rest.
    fn wall_spans(&self, wall: WallMaterial, side: u8, x: i32, y: i32) -> [u16; 4] {
        DIRECTIONS.map(|(dx, dy)| {
            for d in 1..=wall.range {
                let cx = x + i32::from(dx) * i32::from(d);
                let cy = y + i32::from(dy) * i32::from(d);
                if self.wall_owner(cx, cy) == Some(side)
                    && self
                        .field_wall(cx, cy)
                        .is_some_and(|o| o.overlay_id == wall.overlay)
                {
                    return d - 1;
                }
                if !self.can_place_wall(cx, cy) {
                    break;
                }
            }
            0
        })
    }

    pub fn preview_wall(
        &self,
        wall: WallMaterial,
        side: u8,
        x: i32,
        y: i32,
        emit: impl FnMut(i32, i32),
    ) {
        if wall.strength != 0 && self.can_place_wall(x, y) {
            visit_gaps(self.wall_spans(wall, side, x, y), x, y, emit);
        }
    }

    pub fn build_wall(&mut self, wall: WallMaterial, side: u8, x: i32, y: i32) -> bool {
        if wall.strength == 0 || !self.can_place_wall(x, y) {
            return false;
        }
        let spans = self.wall_spans(wall, side, x, y);
        let mut put = |cx: i32, cy: i32| {
            let mut overlay = FieldOverlay {
                x: cx as i16,
                y: cy as i16,
                overlay_id: wall.overlay,
                value: 0,
                wall_hp: wall.strength,
            };
            overlay.value = self.field.update_links(overlay, true);
            self.field_add_overlay_with_crushability(overlay, wall.crushable);
            self.field.wall_owners.insert((overlay.y, overlay.x), side);
        };
        put(x, y);
        visit_gaps(spans, x, y, put);
        true
    }
}

fn visit_gaps(spans: [u16; 4], x: i32, y: i32, mut emit: impl FnMut(i32, i32)) {
    for ((dx, dy), len) in DIRECTIONS.into_iter().zip(spans) {
        for d in 1..=len {
            emit(
                x + i32::from(dx) * i32::from(d),
                y + i32::from(dy) * i32::from(d),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::terrain::Grid;
    use alloc::{vec, vec::Vec};

    const WALL: WallMaterial = WallMaterial {
        overlay: 1,
        strength: 300,
        range: 5,
        crushable: false,
        damage_levels: 3,
        wood: false,
        sellable: true,
    };

    fn battle() -> Battle {
        let mut b = Battle::new(13, 13, vec![], vec![false; 169]);
        let mut grid = Grid::default();
        grid.resize(13, 13);
        assert!(b.bind_terrain(grid));
        b.bind_wall_types(&[WallMaterial::default(), WALL]);
        b
    }

    #[test]
    fn wall_preview_and_build_share_four_rays_then_split_and_rejoin() {
        let mut b = battle();
        for (x, y) in [(6, 1), (9, 6), (6, 10), (3, 6)] {
            assert!(b.build_wall(WALL, 0, x, y));
        }
        let mut cells = Vec::new();
        b.preview_wall(WALL, 0, 6, 6, |x, y| cells.push((x, y)));
        assert_eq!(
            cells,
            [
                (6, 5),
                (6, 4),
                (6, 3),
                (6, 2),
                (7, 6),
                (8, 6),
                (6, 7),
                (6, 8),
                (6, 9),
                (5, 6),
                (4, 6)
            ]
        );
        assert_eq!(b.field_overlays().len(), 4);
        assert!(b.build_wall(WALL, 0, 6, 6));
        assert_eq!(b.field_overlays().len(), cells.len() + 5);
        for (x, y) in cells {
            let expected = if x == 6 { 5 } else { 10 };
            assert_eq!(b.field_wall(x, y).unwrap().value, expected);
            assert_eq!(b.wall_owner(x, y), Some(0));
            assert!(!b.can_place(x, y, 1, 1));
        }
        assert_eq!(b.field_wall(6, 6).unwrap().value, 15);
        assert_eq!(b.placed_walls((5, 5), (7, 7)).count(), 5);
        assert_eq!(b.placed_walls((7, 7), (5, 5)).count(), 0);
        assert!(b.damage_terrain_wall(6, 6, u16::MAX));
        assert!(b.can_place(6, 6, 1, 1));
        assert_eq!(b.wall_owner(6, 6), None);
        for (x, y, frame) in [(6, 5, 1), (7, 6, 2), (6, 7, 4), (5, 6, 8)] {
            assert_eq!(b.field_wall(x, y).unwrap().value, frame);
        }
        assert!(b.build_wall(WALL, 0, 6, 6));
        assert_eq!(b.field_wall(6, 6).unwrap().value, 15);
        assert_eq!(b.placed_walls((5, 5), (7, 7)).count(), 5);
    }

    #[test]
    fn wall_removal_reindexes_the_tail_before_editing_adjacent_overlays() {
        for mixed in [false, true] {
            let mut b = battle();
            assert!(b.build_wall(WALL, 0, 1, 4));
            assert!(b.build_wall(WALL, 0, 6, 4));
            // Fill order ends at x=2, a neighbor of the x=3 gap.
            assert_eq!(b.field_overlays().last().unwrap().x, 2);
            if mixed {
                assert!(b.field_add_overlay(FieldOverlay {
                    x: 3,
                    y: 3,
                    overlay_id: 10,
                    value: 7,
                    wall_hp: 0,
                }));
            }
            assert!(b.field_clear_overlay(3, 4));
            assert_eq!(b.field_wall(2, 4).unwrap().value, 8);
            assert_eq!(b.field_wall(4, 4).unwrap().value, 2);
            assert!(b.build_wall(WALL, 0, 3, 4));
            assert_eq!(b.field_wall(2, 4).unwrap().value, 10);
            assert!(b.damage_terrain_wall(2, 4, u16::MAX));
            assert_eq!(b.field_wall(3, 4).unwrap().value, 2);
            if mixed {
                assert!(b.field_clear_overlay(3, 3));
            }
            for (i, cell) in b.field_overlays().iter().enumerate() {
                assert_eq!(b.field.overlay_at[&(cell.x, cell.y)], i);
            }
            assert_eq!(b.placed_walls((0, 0), (12, 12)).count(), 5);
        }
    }

    #[test]
    fn wall_damage_keeps_connections_and_only_draws_for_eligible_hits() {
        let mut b = battle();
        let material = WallMaterial {
            strength: 150,
            ..WALL
        };
        b.bind_wall_types(&[WallMaterial::default(), material]);
        let rng = b.scenario_rng.clone();
        b.wall_blast((5, 5), 512, 10, false);
        for x in [4, 6] {
            assert!(b.build_wall(material, 0, x, 5));
        }
        b.wall_blast((5, 5), 0, 20, true);
        assert_eq!(b.scenario_rng, rng);
        assert_eq!(b.field_wall(5, 5).unwrap().value, 10);
        b.wall_blast((5, 5), 0, 150, false);
        assert_eq!(b.field_wall(5, 5).unwrap().value, 16 + 10);
        b.wall_blast((5, 5), 0, 150, false);
        assert_eq!(b.field_wall(5, 5).unwrap().value, 32 + 10);
        assert_eq!(b.field_wall(4, 5).unwrap().value, 16 + 2);
        assert_eq!(b.field_wall(6, 5).unwrap().value, 16 + 8);
        assert_eq!(b.scenario_rng, rng);
        b.wall_blast((5, 5), 0, -1, false);
        assert!(b.field_wall(5, 5).is_none());
        assert_eq!(b.field_wall(4, 5).unwrap().value, 16);
        assert_eq!(b.field_wall(6, 5).unwrap().value, 16);
        b.wall_blast((5, 5), 256, 150, false);
        assert!(b.field_overlays().is_empty());
        let mut cells = Vec::new();
        cells.extend(spread_offsets(10));
        assert_eq!(&cells[..4], &[(0, 0), (1, -1), (0, -1), (-1, -1)]);
        assert_eq!(cells.len(), 309);
        cells.sort_unstable();
        cells.dedup();
        assert_eq!(cells.len(), 309);
    }

    #[test]
    fn wall_never_spans_an_obstacle_another_house_or_another_material() {
        let mut b = battle();
        assert!(b.build_wall(WALL, 0, 6, 0));
        assert!(b.build_wall(WALL, 1, 10, 6));
        assert!(b.build_wall(WallMaterial { overlay: 2, ..WALL }, 0, 6, 9));
        assert!(b.build_wall(WALL, 0, 1, 6));
        assert!(b.field_add_overlay(FieldOverlay {
            x: 3,
            y: 6,
            overlay_id: 3,
            value: 2,
            wall_hp: 0
        }));
        b.preview_wall(WALL, 0, 6, 6, |_, _| panic!("invalid link"));
        assert!(b.build_wall(WALL, 0, 6, 6));
        assert_eq!(b.field_wall(6, 6).unwrap().value, 0);
        assert_eq!(b.placed_walls((0, 0), (12, 12)).count(), 5);
        assert!(!b.build_wall(WALL, 0, 3, 6));
        assert!(!b.build_wall(WALL, 0, 6, 6));
        assert!(b.build_wall(WALL, 0, 9, 6));
        assert_eq!(b.field_wall(10, 6).unwrap().value, 8);
        assert_eq!(b.wall_owner(10, 6), Some(1));
        assert_eq!(b.field_wall(9, 6).unwrap().value, 10);
        assert_eq!(b.field_wall(6, 6).unwrap().value, 2);
    }
}
