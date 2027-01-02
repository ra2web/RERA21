//! Selection commands operate on a single immutable snapshot. Hidden cargo
//! never becomes selectable, even when expanding a selection to the map.
use super::{BattleResponse, CAM_ORIGIN_X, CAM_ORIGIN_Y, Game, UnitDto, clamp_cam};
use crate::commands::Command;
use crate::hud::SelectionNotice;
use crate::input::{passenger_id_set, pose_by_id, unit_by_sorted_id};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Navigation {
    pub(super) previous: Option<Command>,
    cohort: Vec<u32>,
    band: u8,
    pub(super) follow: Option<u32>,
    pub(super) views: [Option<(i32, i32)>; 4],
    pub(super) group: Option<(u8, web_time::Instant)>,
}
impl Navigation {
    /// Empty bands are observable. Keep the same cohort until a new
    /// selection or command starts another navigation cycle.
    fn advance(&mut self, repeated: bool, initial: impl FnOnce(&mut Vec<u32>)) {
        if repeated {
            self.band = (self.band + 1) % 3;
        } else {
            self.cohort.clear();
            initial(&mut self.cohort);
            self.band = 0;
        }
    }

    pub(super) fn interrupt(&mut self) {
        self.previous = None;
        self.group = None;
        self.cohort.clear();
    }
}

pub(crate) fn eligible<'a>(
    units: &'a [UnitDto],
    cargo: Option<&[rera21_match::battle::CargoDto]>,
) -> impl DoubleEndedIterator<Item = &'a UnitDto> {
    let passengers = passenger_id_set(cargo);
    units.iter().filter(move |u| {
        u.hp > 0
            && u.player_commands()
            && !u.sortie
            && u.kind != 2
            && !passengers.as_ref().is_some_and(|p| p.contains(&u.id))
    })
}

impl Game {
    pub(super) fn select_command(&mut self, cmd: Command, shifted: bool) {
        let Some(BattleResponse::State { units, cargo, .. }) = self.state.as_ref() else {
            return;
        };
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let repeated = self.nav.previous == Some(cmd);
        let mut notify = |result| {
            let ink = self
                .art
                .as_ref()
                .map_or([255; 3], |art| art.message_color());
            self.hud.selection_notice(result, ink);
        };
        let view = self.views.displayed.as_ref();
        let field = self.viewport.field;
        let cam = field.camera(self.cam);
        let visible = |unit: &UnitDto| {
            if let Some(p) = view.and_then(|v| pose_by_id(&v.poses, unit.id)) {
                return field.in_raster((p.x, p.y));
            }
            self.land.as_ref().is_some_and(|land| {
                let (x, y) = land.world(unit.x, unit.y);
                field.in_raster((x - cam.0 + CAM_ORIGIN_X, y - cam.1 + CAM_ORIGIN_Y))
            })
        };
        let candidates = || {
            eligible(units, cargo.as_deref())
                .filter(|u| !session.unit_offline(u.id) && !session.recruit_inside(u.id))
        };
        match cmd {
            Command::NextObject | Command::PreviousObject => {
                let current = self.input.selected.first().copied();
                let mut selected = None;
                let direction = cmd == Command::NextObject;
                let key = |u: &UnitDto| (u.air_height > 0, i64::from(u.x) + i64::from(u.y), u.id);
                let start = current.and_then(|id| unit_by_sorted_id(units, id)).map(key);
                // The display traverses the ground plane by depth, then the air
                // layer. Resolve one neighbour without sorting the entire scene.
                for unit in candidates().filter(|u| session.marquee_candidate(u.id) == Some(true)) {
                    let rank = key(unit);
                    let candidate = if direction {
                        (start.is_some_and(|s| rank <= s), rank)
                    } else {
                        (start.is_none_or(|s| rank < s), rank)
                    };
                    if selected.is_none_or(|prev| {
                        if direction {
                            candidate < prev
                        } else {
                            candidate > prev
                        }
                    }) {
                        selected = Some(candidate);
                    }
                }
                if let Some((_, (_, _, id))) = selected {
                    self.input.replace_selection([id]);
                    self.center_selection();
                }
            }
            Command::TypeSelect | Command::CombatantSelect => {
                let by_type = cmd == Command::TypeSelect;
                let mut types = HashSet::new();
                if by_type {
                    if self.input.selected.is_empty() {
                        notify(SelectionNotice::Nothing);
                        return;
                    }
                    for id in &self.input.selected {
                        if let Some((ty, alt)) = session.selection_type(*id) {
                            types.insert(ty);
                            types.extend(alt);
                        }
                    }
                    if types.is_empty() {
                        let ids: Vec<_> = candidates()
                            .filter(|u| repeated || visible(u))
                            .map(|u| u.id)
                            .collect();
                        let start = self.input.selected.len();
                        self.input.extend_by_type(units, &ids);
                        self.audio.selection_each(&self.input.selected[start..]);
                        notify(SelectionNotice::scope(
                            self.input.selected.is_empty(),
                            repeated,
                        ));
                        self.nav.previous = Some(cmd);
                        return;
                    }
                }
                let selected: HashSet<_> = self.input.selected.iter().copied().collect();
                let mut ready = Vec::new();
                let mut unseen = false;
                for u in candidates() {
                    if by_type {
                        if !session
                            .selection_type(u.id)
                            .is_some_and(|(ty, _)| types.contains(&ty))
                            || session.marquee_candidate(u.id) != Some(true)
                        {
                            continue;
                        }
                    } else if !session.selectable_combatant(u.id) {
                        continue;
                    }
                    let here = visible(u);
                    unseen |= here && !selected.contains(&u.id);
                    ready.push((u, here));
                }
                let global = repeated || !unseen;
                if !global {
                    ready.retain(|(_, here)| *here);
                }
                let append = by_type || shifted;
                let answer = |ready: &[(&UnitDto, bool)]| {
                    for (unit, _) in ready {
                        if !append || !selected.contains(&unit.id) {
                            self.audio.selection_each(std::slice::from_ref(&unit.id));
                        }
                    }
                };
                // The expansion dispatches responses in roster order. The
                // selection itself still follows screen depth in both games.
                let roster_order = self.lib.profile() == crate::library::ProfileId::Yuri;
                if roster_order {
                    answer(&ready);
                }
                if !global {
                    ready.sort_by_key(|(u, _)| (u.air_height > 0, i64::from(u.y) + i64::from(u.x)));
                }
                if !roster_order {
                    answer(&ready);
                }
                if by_type || shifted {
                    let start = self.input.selected.len();
                    self.input.selected.extend(
                        ready
                            .into_iter()
                            .filter_map(|(u, _)| (!selected.contains(&u.id)).then_some(u.id)),
                    );
                    if !by_type {
                        self.input.order_additions(units, start);
                    }
                } else {
                    self.input
                        .replace_selection(ready.into_iter().map(|(u, _)| u.id));
                    self.input.order_selection(units);
                }
                notify(SelectionNotice::scope(
                    self.input.selected.is_empty(),
                    global,
                ));
            }
            Command::HealthNav | Command::VeterancyNav => {
                self.nav.advance(repeated, |cohort| {
                    if self.input.selected.is_empty() {
                        cohort.extend(
                            candidates()
                                .filter(|u| {
                                    visible(u) && session.marquee_candidate(u.id) == Some(true)
                                })
                                .map(|u| u.id),
                        );
                    } else {
                        cohort.extend_from_slice(&self.input.selected);
                    }
                });
                if self.nav.cohort.is_empty() {
                    notify(SelectionNotice::NoCandidates);
                    self.nav.previous = None;
                    return;
                }
                let passengers = passenger_id_set(cargo.as_deref());
                let band_for = |id: u32| {
                    let u = unit_by_sorted_id(units, id)?;
                    if u.hp <= 0
                        || !u.player_commands()
                        || u.sortie
                        || session.unit_offline(id)
                        || session.recruit_inside(id)
                        || passengers.as_ref().is_some_and(|p| p.contains(&id))
                    {
                        return None;
                    }
                    Some(if cmd == Command::VeterancyNav {
                        2u8.saturating_sub(session.unit_rank(id))
                    } else {
                        self.art
                            .as_ref()
                            .map_or(2, |a| a.pips.health_band(u.hp, u.max_hp.unwrap_or(u.hp)))
                    })
                };
                let matches = self
                    .nav
                    .cohort
                    .iter()
                    .copied()
                    .filter(|&id| band_for(id) == Some(self.nav.band));
                if shifted && repeated {
                    let start = self.input.selected.len();
                    let seen: HashSet<_> = self.input.selected.iter().copied().collect();
                    self.input
                        .selected
                        .extend(matches.filter(|id| !seen.contains(id)));
                    self.input.order_additions(units, start);
                } else {
                    self.input.replace_selection(matches);
                    self.input.order_selection(units);
                }
                let mixed = shifted
                    && repeated
                    && self
                        .input
                        .selected
                        .iter()
                        .copied()
                        .filter_map(band_for)
                        .any(|band| band != self.nav.band);
                let category = match (mixed, cmd, self.nav.band) {
                    (true, _, _) => ("msg:mixed", "Mixed"),
                    (_, Command::VeterancyNav, 0) => ("msg:elite", "Elite"),
                    (_, Command::VeterancyNav, 1) => ("msg:veteran", "Veteran"),
                    (_, Command::VeterancyNav, _) => ("msg:littleexperience", "Green"),
                    (_, _, 0) => ("msg:critical", "Critical"),
                    (_, _, 1) => ("msg:heavilydamaged", "Heavily Damaged"),
                    _ => ("msg:healthy", "Healthy"),
                };
                let worth = self
                    .input
                    .selected
                    .iter()
                    .map(|&id| u64::from(session.selection_cost(id)))
                    .sum();
                notify(SelectionNotice::Summary {
                    category,
                    count: self.input.selected.len(),
                    worth,
                });
            }
            _ => return,
        }
        self.nav.previous = Some(cmd);
        self.target_lines.restart(self.tick());
    }

    pub(super) fn center_selection(&mut self) {
        if self.mission_locked() {
            return;
        }
        let Some(BattleResponse::State { units, .. }) = self.state.as_ref() else {
            return;
        };
        let Some(land) = self.land.as_ref() else {
            return;
        };
        let mut sum = (0i64, 0i64, 0i64);
        for &id in self.input.selected.iter().chain(&self.input.inspected) {
            let Some(unit) = unit_by_sorted_id(units, id) else {
                continue;
            };
            let (x, y) = land.world(unit.x, unit.y);
            sum.0 += i64::from(x);
            sum.1 += i64::from(y);
            sum.2 += 1;
        }
        if sum.2 > 0 {
            self.center_world(((sum.0 / sum.2) as i32, (sum.1 / sum.2) as i32));
        }
    }
    pub(super) fn center_world(&mut self, world: (i32, i32)) {
        self.set_camera(super::field_centered_camera(world));
    }

    // Saved views are camera coordinates, so restoring one must not
    // run the field-centering transform a second time.
    pub(super) fn set_camera(&mut self, world: (i32, i32)) {
        self.cam = clamp_cam(self.cam_lim, world);
    }
    pub(super) fn follow_camera(&mut self) {
        let Some(id) = self.nav.follow else { return };
        if self.mission_locked() || self.key_pan != (0, 0) {
            self.nav.follow = None;
            return;
        }
        if let Some(v) = &self.views.displayed
            && let Some(p) = pose_by_id(&v.poses, id)
        {
            self.cam = clamp_cam(
                self.cam_lim,
                super::field_centered_camera(super::screen_to_world(v.camera, p.x, p.y)),
            );
        } else {
            self.nav.follow = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Navigation;

    #[test]
    fn navigation_retains_the_cohort_through_empty_bands_and_wraps() {
        let mut nav = Navigation::default();
        let mut selected = vec![4, 7];
        for (n, expected) in [0, 1, 2, 0].into_iter().enumerate() {
            nav.advance(n != 0, |cohort| cohort.extend_from_slice(&selected));
            assert_eq!(nav.band, expected);
            assert_eq!(nav.cohort, [4, 7]);
            selected.clear();
            selected.extend(nav.cohort.iter().copied().filter(|_| nav.band == 2));
        }
        nav.interrupt();
        nav.advance(false, |cohort| cohort.push(9));
        assert_eq!(nav.cohort, [9]);
        assert_eq!(nav.band, 0);
    }
}
