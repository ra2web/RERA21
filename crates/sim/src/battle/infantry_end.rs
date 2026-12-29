//! Ground infantry can finish their own body sequence after the lethal hit.
//! They cannot be targeted, block a path, or receive orders. A passing
//! jumpjet still clears the body until its final object visit.

use super::{Battle, CombatVisual, CombatVisualKind, SyncStamp};
use crate::time::scenario::ScenarioRng;
use alloc::{collections::BTreeMap, vec::Vec};

#[derive(Default)]
pub(super) struct InfantryEnds {
    frames: BTreeMap<u16, [u16; 4]>,
    variants: BTreeMap<u16, u16>,
    clocks: BTreeMap<u16, Vec<(u32, u32)>>,
    ground_effects: Vec<u64>,
    active: Vec<Body>,
    clearance: GroundBodies,
}

#[derive(Default)]
struct GroundBodies {
    counts: BTreeMap<usize, u32>,
    // Retirement is batched before movement. Only flyers visited before the
    // last departing body in a cell still see it on the same simulation step.
    departed: BTreeMap<usize, (u64, u32)>,
}

impl GroundBodies {
    fn remove(
        &mut self,
        body: &Body,
        tick: u32,
        rng: &mut ScenarioRng,
        visuals: &mut Vec<CombatVisual>,
    ) {
        if body.variants != 0 {
            // A single-entry list also draws one word at the last visit.
            let variant = (rng.next_u32() % u32::from(body.variants)) as u16;
            let [x, y, _] = body.position;
            visuals.push(CombatVisual {
                tick,
                target: body.id,
                x: (x + 128).div_euclid(256),
                y: (y + 128).div_euclid(256),
                side: body.side,
                deck: body.deck,
                footprint: (1, 1),
                kind: CombatVisualKind::InfantryRemains {
                    animation: 0,
                    type_key: body.key,
                    variant,
                    position: body.position,
                },
            });
        }
        let Some(cell) = body.cell else {
            return;
        };
        let Some(count) = self.counts.get_mut(&cell) else {
            return;
        };
        *count -= 1;
        if *count == 0 {
            self.counts.remove(&cell);
            self.departed.insert(cell, (body.visit, body.id));
        }
    }
}

struct Body {
    id: u32,
    key: u16,
    visit: u64,
    end: u32,
    cell: Option<usize>,
    position: [i32; 3],
    variants: u16,
    side: u8,
    deck: u8,
}

impl Battle {
    /// Die1, Die2 and their water variants, from the infantry body sequence.
    pub fn set_infantry_end_frames(&mut self, key: u16, frames: [u16; 4]) {
        if self.campaign && key != 0 && frames != [0; 4] {
            self.infantry_ends.frames.insert(key, frames);
        }
    }

    /// Authored variants, independent of whether the renderer has the images.
    pub fn set_infantry_body_variants(&mut self, key: u16, count: usize) {
        if key != 0 && self.infantry_ends.frames.contains_key(&key) {
            self.infantry_ends
                .variants
                .insert(key, count.min(u16::MAX as usize) as u16);
        }
    }

    /// Bind the resolved SHP duration and per-frame interval in declaration order.
    /// The art clock never changes the number or order of random choices.
    pub fn set_infantry_body_clocks(&mut self, key: u16, clocks: impl Iterator<Item = (u32, u32)>) {
        if let Some(&count) = self.infantry_ends.variants.get(&key)
            && count > 0
        {
            self.infantry_ends
                .clocks
                .insert(key, clocks.take(usize::from(count)).collect());
        }
    }

    /// Objects still counted by the scenario, but absent from the living roster.
    pub fn retiring_infantry(&self) -> impl Iterator<Item = (u32, u16)> + '_ {
        self.infantry_ends.active.iter().map(|b| (b.id, b.key))
    }

    pub(super) fn start_infantry_end(
        &mut self,
        i: usize,
        code: u8,
        position: [i32; 3],
        deck: bool,
    ) {
        if !self.campaign || !matches!(code, 1 | 2) {
            return;
        }
        let key = self.abilities.rows.get(i).map_or(0, |r| r.type_key);
        let Some(frames) = self.infantry_ends.frames.get(&key) else {
            return;
        };
        let unit = self.units[i];
        let [x, y, _] = position;
        let (cx, cy) = ((x + 128).div_euclid(256), (y + 128).div_euclid(256));
        let wet = !deck && self.cell_is_water(cx, cy);
        let count = frames[usize::from(code - 1) + 2 * usize::from(wet)];
        if count == 0 {
            return;
        }
        let cell = if deck { None } else { self.cell_index(cx, cy) };
        if let Some(c) = cell {
            *self.infantry_ends.clearance.counts.entry(c).or_default() += 1;
        }
        let visit = self.agents[i].activation;
        let variants = if wet {
            0
        } else {
            self.infantry_ends
                .variants
                .get(&key)
                .copied()
                .unwrap_or_default()
        };
        let deck = if deck {
            self.terrain_grid()
                .and_then(|g| g.get(cx, cy))
                .map_or(0, |c| c.bridge_elev)
        } else {
            0
        };
        self.infantry_ends.active.push(Body {
            id: unit.id,
            key,
            visit,
            cell,
            position,
            side: unit.side,
            deck,
            variants,
            end: self.tick.saturating_add(count.into()),
        });
    }

    pub(super) fn clears_infantry_body(&self, ui: usize, cell: usize) -> bool {
        let ground = &self.infantry_ends.clearance;
        ground.counts.contains_key(&cell)
            || ground
                .departed
                .get(&cell)
                .is_some_and(|&last| (self.agents[ui].activation, self.units[ui].id) < last)
    }

    pub(super) fn advance_infantry_ends(&mut self) {
        self.infantry_ends
            .ground_effects
            .retain(|&id| self.projectiles.has_animation(id));
        self.infantry_ends.clearance.departed.clear();
        if !self.infantry_ends.active.iter().any(|b| b.end <= self.tick) {
            return;
        }
        let first = self.combat_visuals.len();
        self.retire_infantry_sequences();
        // The ground effect joins the same ordered pass as missile trails.
        // Its last visit can postpone the next round, even outside the view.
        for i in first..self.combat_visuals.len() {
            let CombatVisualKind::InfantryRemains {
                type_key, variant, ..
            } = self.combat_visuals[i].kind
            else {
                continue;
            };
            let Some(&(duration, interval)) = self
                .infantry_ends
                .clocks
                .get(&type_key)
                .and_then(|rows| rows.get(usize::from(variant)))
            else {
                continue;
            };
            let id = self.admit_timed_animation(duration, interval);
            if id != 0
                && let CombatVisualKind::InfantryRemains { animation, .. } =
                    &mut self.combat_visuals[i].kind
            {
                *animation = id;
                self.infantry_ends.ground_effects.push(id);
            }
        }
    }

    fn retire_infantry_sequences(&mut self) {
        if self.infantry_ends.active.len() == 1 {
            let visit = self.infantry_ends.active[0].visit;
            if visit != 0 && self.projectiles.has_following_object(visit) {
                let next = if self.order_bank.next_activation <= visit + 1 {
                    u64::MAX
                } else {
                    self.agents
                        .iter()
                        .zip(&self.units)
                        .filter(|(a, u)| u.hp > 0 && a.activation > visit)
                        .map(|(a, _)| a.activation)
                        .min()
                        .unwrap_or(u64::MAX)
                };
                self.projectiles.displace_after(visit, next);
            }
            self.infantry_ends.clearance.remove(
                &self.infantry_ends.active[0],
                self.tick,
                &mut self.scenario_rng,
                &mut self.combat_visuals,
            );
            self.infantry_ends.active.clear();
            return;
        }

        // Removing an object moves its direct successor into the slot just
        // visited. A living object between two bodies absorbs that missed visit.
        let mut live = self.take_active_visits();
        self.infantry_ends
            .active
            .sort_unstable_by_key(|b| (b.visit, b.id));
        let mut removed: Option<(u64, u32)> = None;
        let mut cursor = 0;
        let ground = &mut self.infantry_ends.clearance;
        self.infantry_ends.active.retain_mut(|b| {
            let slot = (b.visit, b.id);
            if let Some(previous) = removed.take() {
                let next = live.get(cursor).copied().unwrap_or((u64::MAX, u32::MAX));
                if !self
                    .projectiles
                    .displace_after(previous.0, next.0.min(slot.0))
                    && slot < next
                {
                    b.end = b.end.saturating_add(1);
                    return true;
                }
            }
            while cursor < live.len() && live[cursor] < slot {
                cursor += 1;
            }
            if self.tick < b.end {
                return true;
            }
            ground.remove(
                b,
                self.tick,
                &mut self.scenario_rng,
                &mut self.combat_visuals,
            );
            removed = Some(slot);
            false
        });
        if let Some(previous) = removed {
            let next = live.get(cursor).map_or(u64::MAX, |row| row.0);
            self.projectiles.displace_after(previous.0, next);
        }
        live.clear();
        self.order_bank.visit_order = live;
    }

    pub(super) fn stamp_infantry_ends(&self, stamp: &mut SyncStamp) {
        for &id in &self.infantry_ends.ground_effects {
            self.projectiles.stamp_infantry_ground_effect(id, stamp);
        }
        let departed = &self.infantry_ends.clearance.departed;
        if self.infantry_ends.active.is_empty() && departed.is_empty() {
            return;
        }
        stamp.word(self.infantry_ends.active.len() as u32);
        for b in &self.infantry_ends.active {
            stamp.word(b.id);
            stamp.word(b.key.into());
            stamp.word(b.end);
            stamp.word(u32::from(b.variants));
            stamp.word(u32::from(b.side));
            stamp.word(u32::from(b.deck));
            for p in b.position {
                stamp.word(p as u32);
            }
            stamp.word(b.visit as u32);
            stamp.word((b.visit >> 32) as u32);
            stamp.optional(b.cell.map(|cell| cell as u32));
        }
        stamp.word(departed.len() as u32);
        for (&cell, &(visit, id)) in departed {
            stamp.word(cell as u32);
            stamp.wide(visit);
            stamp.word(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::{KIND_INFANTRY, SIDE_PLAYER, Unit};
    use alloc::vec;

    #[test]
    fn death_sequences_keep_the_house_after_the_unit_leaves_the_roster() {
        for code in [1, 2] {
            let mut b = Battle::new(
                4,
                4,
                vec![Unit {
                    id: 1,
                    side: crate::battle::SIDE_ENEMY,
                    x: 2,
                    y: 2,
                    hp: 100,
                    kind: KIND_INFANTRY,
                }],
                vec![false; 16],
            );
            b.set_campaign(true);
            b.assign_mission_house(1, 5);
            b.units[0].hp = 0;
            b.combat_fell(0, code);
            b.cull_dead();
            assert!(b.mission_house(1).is_none());
            assert!(matches!(b.combat_visuals()[0].kind,
                CombatVisualKind::InfantryDeath { house: Some(5), code: observed, .. } if observed == code
            ));
        }
    }

    #[test]
    fn remains_use_the_selected_art_clock_and_hold_the_successor_once() {
        let mut b = Battle::new(
            6,
            6,
            vec![Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 3,
                y: 3,
                hp: 20,
                kind: KIND_INFANTRY,
            }],
            vec![false; 36],
        );
        b.set_campaign(true);
        b.sync_binding_rows();
        b.abilities.rows[0].type_key = 4;
        b.set_infantry_end_frames(4, [2, 3, 0, 0]);
        b.set_infantry_body_variants(4, 1);
        b.set_infantry_body_clocks(4, [(4, 2)].into_iter());
        b.start_infantry_end(0, 1, [3 * 256, 3 * 256, 0], false);
        b.units[0].hp = 0;
        b.cull_dead();
        b.tick += 2;
        b.advance_infantry_ends();
        let CombatVisualKind::InfantryRemains { animation, .. } = b.combat_visuals[0].kind else {
            panic!("no ground animation");
        };
        assert_ne!(animation, 0);
        let next = b.admit_animation(12);
        for age in 0..4 {
            b.visit_projectiles(0);
            assert_eq!(b.impact_logic_age(animation), Some(age));
            assert_eq!(b.impact_logic_age(next), Some(age));
            b.tick += 1;
            b.advance_infantry_ends();
        }
        b.visit_projectiles(0);
        assert_eq!(b.impact_logic_age(animation), None);
        assert_eq!(b.impact_logic_age(next), Some(3));
        b.tick += 1;
        b.advance_infantry_ends();
        assert!(b.infantry_ends.ground_effects.is_empty());
        b.visit_projectiles(0);
        assert_eq!(b.impact_logic_age(next), Some(4));
    }

    #[test]
    fn body_choice_draws_once_at_sequence_end_even_for_one_variant() {
        for variants in [0, 1, 6] {
            let mut b = Battle::new(
                6,
                6,
                vec![Unit {
                    id: 1,
                    side: SIDE_PLAYER,
                    x: 3,
                    y: 3,
                    hp: 20,
                    kind: KIND_INFANTRY,
                }],
                vec![false; 36],
            );
            b.set_campaign(true);
            b.sync_binding_rows();
            b.abilities.rows[0].type_key = 4;
            b.set_infantry_end_frames(4, [2, 3, 0, 0]);
            b.set_infantry_body_variants(4, variants);
            let contact = [3 * 256 - 64, 3 * 256 + 64, 0];
            b.start_infantry_end(0, 2, contact, false);
            b.units[0].hp = 0;
            b.cull_dead();
            let mut expected = b.scenario_rng.clone();
            b.tick += 2;
            b.advance_infantry_ends();
            assert_eq!(b.scenario_rng, expected);
            assert!(b.combat_visuals.is_empty());
            b.tick += 1;
            b.advance_infantry_ends();
            if variants == 0 {
                assert!(b.combat_visuals.is_empty());
            } else {
                let pick = expected.next_u32() % variants as u32;
                assert_eq!(b.combat_visuals.len(), 1);
                let event = b.combat_visuals[0];
                assert_eq!(
                    (event.tick, event.target, event.x, event.y),
                    (b.tick, 1, 3, 3)
                );
                assert_eq!(
                    event.kind,
                    CombatVisualKind::InfantryRemains {
                        animation: 0,
                        type_key: 4,
                        variant: pick as u16,
                        position: contact,
                    }
                );
            }
            b.tick += 1;
            b.advance_infantry_ends();
            assert_eq!(b.scenario_rng, expected);
            assert_eq!(b.retiring_infantry().count(), 0);
        }
    }
}
