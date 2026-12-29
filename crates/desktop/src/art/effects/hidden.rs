//! Building cover is a cell rule independent of silhouette clipping. Its
//! optional animation is local presentation state and never advances the match.
use super::{
    Art, Canvas, Clip, HashMap, Ini, Library, Rc, paint_at, resolve_art_section,
    resolve_rules_image,
};
use crate::art::flag_no;
use crate::motion::Pose;
use rera21_match::battle::UnitDto;
use std::collections::HashSet;

type Cell = (i32, i32);

#[derive(Default)]
pub(crate) struct Cover(HashSet<Cell>);

impl Cover {
    pub(crate) fn insert(&mut self, art: &Ini, name: &str, origin: Cell, size: Cell) {
        if flag_no(art.get(name, "CanHideThings")) {
            return;
        }
        let depth = ["OccupyHeight", "Height"]
            .into_iter()
            .find_map(|key| art.get(name, key)?.trim().parse::<i32>().ok())
            .unwrap_or(2)
            .saturating_sub(1)
            .max(1);
        // Project the foundation towards the back. Only the leading row
        // and column can contribute new cells after the first step.
        let (x, y) = origin;
        let (w, h) = size;
        for step in 0..depth.min(x.saturating_add(w).min(y.saturating_add(h))) {
            for dy in 0..h {
                for dx in 0..if step == 0 || dy == 0 { w } else { 1 } {
                    self.0.insert((x + dx - step, y + dy - step));
                }
            }
        }
        for n in 1..=8 {
            let offset = |key: &str| {
                let (a, b) = art.get(name, &format!("{key}{n}"))?.split_once(',')?;
                Some((
                    x.checked_add(a.trim().parse().ok()?)?,
                    y.checked_add(b.trim().parse().ok()?)?,
                ))
            };
            if let Some(cell) = offset("AddOccupy") {
                self.0.insert(cell);
            }
            if let Some(cell) = offset("RemoveOccupy") {
                self.0.remove(&cell);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Hidden {
    enabled: bool,
    clip: Option<Option<Rc<Clip>>>,
    eligible: HashMap<String, bool>,
    buildings: Vec<(u32, Cell, String)>,
    cover: Cover,
    started: HashMap<u32, (u32, u32)>,
}

fn name(u: &UnitDto) -> &str {
    u.type_id.as_deref().unwrap_or("").trim()
}

impl Art {
    pub(crate) fn set_show_hidden(&mut self, enabled: bool) {
        self.effects.hidden.enabled = enabled;
    }

    pub(crate) fn paint_hidden(
        &mut self,
        canvas: &mut Canvas,
        lib: &Library,
        tick: u32,
        order: &[(&Pose, &UnitDto)],
        scenery: &Cover,
    ) {
        if !self.effects.hidden.enabled {
            return;
        }
        let structures = || order.iter().map(|&(_, u)| u).filter(|u| u.kind == 2);
        let state = &self.effects.hidden;
        if !state
            .buildings
            .iter()
            .map(|(id, cell, key)| (*id, *cell, key.as_str()))
            .eq(structures().map(|u| (u.id, (u.x, u.y), name(u))))
        {
            // Rebuild only on construction, loss, reveal or a change of form.
            // This also preserves overlaps when a building disappears.
            self.effects.hidden.buildings.clear();
            self.effects.hidden.cover.0.clear();
            for u in structures() {
                let key = name(u);
                let (w, h, _) = self.building_shape(key);
                let art =
                    resolve_art_section(&self.art_ini, &resolve_rules_image(&self.rules, key), key);
                let state = &mut self.effects.hidden;
                state.buildings.push((u.id, (u.x, u.y), key.to_owned()));
                state.cover.insert(&self.art_ini, &art, (u.x, u.y), (w, h));
            }
        }
        if self.effects.hidden.clip.is_none() {
            let clip = self
                .effect_animation(lib.profile(), "Behind")
                .map(str::to_owned)
                .and_then(|id| self.clip(lib, &id));
            self.effects.hidden.clip = Some(clip);
        }
        let state = &mut self.effects.hidden;
        let Some(Some(clip)) = &state.clip else {
            return;
        };
        for &(pose, u) in order {
            if u.kind >= 2 || u.air_height != 0 {
                continue;
            }
            let cell = pose.surface.map_or((u.x, u.y), |cell| cell.xy);
            if !(state.cover.0.contains(&cell) || scenery.0.contains(&cell)) {
                continue;
            }
            let key = name(u);
            let eligible = state.eligible.get(key).copied().unwrap_or_else(|| {
                let art =
                    resolve_art_section(&self.art_ini, &resolve_rules_image(&self.rules, key), key);
                let can = !flag_no(self.art_ini.get(&art, "CanBeHidden"));
                state.eligible.insert(key.to_owned(), can);
                can
            });
            if !eligible {
                continue;
            }
            let (start, last) = state.started.entry(u.id).or_insert((tick, tick));
            *last = tick;
            if let Some(frame) = clip.index(tick.saturating_sub(*start), true) {
                paint_at(
                    canvas,
                    &mut self.effects.drawn,
                    clip,
                    u.id,
                    frame,
                    (pose.x, pose.y),
                    None,
                );
            }
        }
        state.started.retain(|_, (_, last)| *last == tick);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projection_uses_diagonal_height_overlay_slots_and_live_coverage() {
        let ini = Ini::parse(b"[A]\nHeight=9\nOccupyHeight=4\nAddOccupy8=-4,-5\nRemoveOccupy1=-1,0\n[B]\nCanHideThings=no\n").unwrap();
        let mut cover = Cover::default();
        cover.insert(&ini, "A", (11, 10), (2, 3));
        assert!(cover.0.contains(&(9, 8)));
        assert!(!cover.0.contains(&(8, 7)));
        assert!(cover.0.contains(&(7, 5)));
        assert!(!cover.0.contains(&(10, 10)));
        cover.insert(&ini, "B", (8, 7), (1, 1));
        assert!(!cover.0.contains(&(8, 7)));
        cover.insert(&ini, "C", (10, 10), (1, 1));
        assert!(cover.0.contains(&(10, 10)));
    }
}
