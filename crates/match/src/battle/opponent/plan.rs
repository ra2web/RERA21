//! Per-house construction order. A slot remembers the building it stands for
//! and the ground picked for it. A lost building reopens its slot without
//! rerolling the plan, and the replacement looks for new ground.
use super::sites::{Footprint, Preference};
use super::*;
use crate::rules::ai_plan::PlanRules;
use crate::rules::{CountrySide, PrereqCategory};
use rera21_sim::battle::SiteAnswer;

#[derive(Clone, Copy, PartialEq)]
enum Need {
    /// Resolved to a type and a site when the house reaches the slot.
    Defense,
    Building(u16),
}

#[derive(Clone, Copy)]
struct Slot {
    need: Need,
    site: Option<(i32, i32)>,
    /// A building already stood here once.
    built: bool,
    /// Its building stands on `site` right now.
    filled: bool,
    failures: u32,
}

impl Slot {
    fn new(need: Need, site: Option<(i32, i32)>) -> Self {
        Self {
            need,
            site,
            built: false,
            filled: false,
            failures: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct BuildPlan {
    slots: Vec<Slot>,
    live: Vec<u32>,
    /// Type and cell of every own building.
    standing: Vec<(u16, i32, i32)>,
    remaining: Vec<u32>,
    generated: bool,
    reviewed_access: bool,
}

impl BuildPlan {
    pub(super) fn refresh(&mut self) {
        self.live.fill(0);
        self.standing.clear();
    }

    pub(super) fn note(&mut self, id: u16) {
        let i = usize::from(id);
        if i >= self.live.len() {
            self.live.resize(i + 1, 0);
        }
        self.live[i] += 1;
    }

    pub(super) fn note_at(&mut self, id: u16, x: i32, y: i32) {
        self.note(id);
        self.standing.push((id, x, y));
    }

    pub(super) fn count(&self, id: u16) -> u32 {
        self.live.get(usize::from(id)).copied().unwrap_or(0)
    }

    /// Match buildings to the slots that placed them. The others remain
    /// available to any slot of their type.
    fn match_sites(&mut self) {
        self.remaining.clone_from(&self.live);
        self.standing.sort_unstable();
        for i in 0..self.slots.len() {
            let Slot { need, site, .. } = self.slots[i];
            self.slots[i].filled = match (need, site) {
                (Need::Building(id), Some((x, y))) => {
                    self.standing.binary_search(&(id, x, y)).is_ok() && self.consume(id)
                }
                _ => false,
            };
        }
    }

    /// Whether a slot of this type has its building. Ask in the order of the
    /// plan after [`Self::match_sites`], because a building without a slot
    /// counts for the first one that lacks its own.
    fn settles(&mut self, b: &Battle, rules: &Rules, t: &Techno, slot: Slot) -> bool {
        if slot.filled {
            return true;
        }
        if let (Some(wall), Some((x, y))) = (rules.wall_material(t), slot.site) {
            return b
                .field_wall(x, y)
                .is_some_and(|o| o.overlay_id == wall.overlay)
                || b.structure_on_cell(x, y);
        }
        self.consume(t.index)
    }

    /// First slot that waits for a building of this type. A finished building
    /// goes there, whichever slot it was started for.
    fn open_slot(&mut self, b: &Battle, rules: &Rules, t: &Techno) -> Option<usize> {
        self.match_sites();
        (0..self.slots.len()).find(|&i| {
            let slot = self.slots[i];
            slot.need == Need::Building(t.index) && !self.settles(b, rules, t, slot)
        })
    }

    fn consume(&mut self, id: u16) -> bool {
        if let Some(n) = self.remaining.get_mut(usize::from(id))
            && *n > 0
        {
            *n -= 1;
            return true;
        }
        false
    }
}

impl Opponent {
    pub(super) fn house_faction(&self, rules: &Rules, yard: Option<u8>) -> u8 {
        match self
            .country
            .as_deref()
            .and_then(|id| rules.country(id))
            .map(|c| c.side)
        {
            Some(CountrySide::Gdi) => 0,
            Some(CountrySide::Nod) => 1,
            Some(CountrySide::Third) => 2,
            _ => yard.unwrap_or(self.faction),
        }
    }

    /// Whether the price and the tech level let a building into the plan.
    pub(super) fn plans(&self, t: &Techno) -> bool {
        t.cost > 0 && self.kit.plans_tech(t.tech_level)
    }

    pub(super) fn admits_building(&self, rules: &Rules, plan: &PlanRules, t: &Techno) -> bool {
        t.kind == KIND_BUILDING
            && plan.allows(t.index, self.faction)
            && rules.available_to_country(t, self.country.as_deref())
            && self.country.as_deref().map_or_else(
                || rules.faction_owns(self.faction, t),
                |country| rules.country_owns(t, Some(country)),
            )
    }

    fn group_member<'a>(
        &self,
        rules: &'a Rules,
        plan: &PlanRules,
        category: PrereqCategory,
    ) -> Option<&'a Techno> {
        plan.group(category)
            .iter()
            .filter_map(|&id| rules.get_by_index(id))
            .find(|t| self.admits_building(rules, plan, t) && self.plans(t))
    }

    pub(super) fn refinery<'a>(&self, rules: &'a Rules) -> Option<&'a Techno> {
        match rules.ai_plan.as_ref() {
            Some(plan) => self.group_member(rules, plan, PrereqCategory::Proc),
            None => rules.buildable_refinery_for(self.faction),
        }
    }

    pub(super) fn economy_products<'a>(
        &self,
        rules: &'a Rules,
    ) -> (Option<&'a Techno>, Option<&'a Techno>, Option<&'a Techno>) {
        let miner = rules.standard_miner_for(self.faction);
        let refinery = self.refinery(rules);
        if let Some(plan) = &rules.ai_plan {
            return (
                refinery,
                miner,
                self.group_member(rules, plan, PrereqCategory::Factory),
            );
        }
        let chain = build_chain(self.faction);
        (
            refinery.or_else(|| rules.get(chain[1])),
            miner.or_else(|| harvester_type(self.faction).and_then(|id| rules.get(id))),
            rules.get(chain[3]),
        )
    }

    pub(super) fn prerequisites_met(&self, rules: &Rules, t: &Techno) -> bool {
        match &rules.ai_plan {
            Some(plan) => plan.prerequisites(t.index, false, |i| self.build_plan.count(i) != 0),
            None => meets_prerequisites(&self.owned, t),
        }
    }

    fn generate_plan(&self, b: &mut Battle, rules: &Rules, plan: &PlanRules) -> Vec<Option<u16>> {
        use PrereqCategory::{Barracks, Factory, Power, Proc};
        let mut order = Vec::new();
        if let Some(yard) = plan.yards.iter().copied().find(|&i| {
            self.build_plan.count(i) > 0
                && rules
                    .get_by_index(i)
                    .is_some_and(|t| self.admits_building(rules, plan, t))
        }) {
            order.push(Some(yard));
        }
        if let Some(plant) = self.group_member(rules, plan, Power) {
            order.push(Some(plant.index));
        }
        let mut pending: Vec<_> = plan
            .ordered
            .iter()
            .copied()
            .filter(|&id| {
                !order.contains(&Some(id))
                    && rules.get_by_index(id).is_some_and(|t| {
                        !t.construction_yard
                            && self.admits_building(rules, plan, t)
                            && self.plans(t)
                    })
            })
            .collect();
        for (slot, category) in [Barracks, Factory].into_iter().enumerate() {
            if slot >= pending.len() {
                break;
            }
            if let Some(seed) = self.group_member(rules, plan, category)
                && let Some(pos) = pending.iter().position(|&id| id == seed.index)
            {
                pending.swap(slot, pos);
            }
        }
        // Freeze the dependency frontier per pass. A late entry must not
        // overtake its peers just because its parent appeared earlier in a file.
        while !pending.is_empty() {
            let frontier = order.len();
            pending.retain(|&id| {
                if !plan.prerequisites(id, true, |i| order[..frontier].contains(&Some(i))) {
                    return true;
                }
                order.push(Some(id));
                false
            });
            if order.len() == frontier {
                break;
            }
        }
        let row = difficulty_row(self.level);
        if let Some(refinery) = self.group_member(rules, plan, Proc) {
            let slot = Some(refinery.index);
            if let Some(first) = order
                .iter()
                .position(|&s| s == slot)
                .filter(|&i| i + 1 < order.len())
            {
                let extra = if rules.standard_miner_for(self.faction).is_some() {
                    plan.extra_refineries[row]
                } else {
                    rules.ai_slave_miner_number[row].saturating_sub(1)
                };
                insert_slots(b, &mut order, first, extra, slot);
            }
        }
        let side = usize::from(self.faction);
        if !plan.defenses[side].is_empty() {
            insert_slots(b, &mut order, 3, plan.defense_counts[side][row], None);
        }
        order
    }

    fn generator<'a>(&self, rules: &'a Rules, plan: &PlanRules) -> Option<&'a Techno> {
        let primary = plan.generators[usize::from(self.faction)].or_else(|| {
            self.group_member(rules, plan, PrereqCategory::Power)
                .map(|t| t.index)
        });
        let advanced = if self.faction == 1 {
            plan.advanced_power
        } else {
            None
        };
        [advanced, primary]
            .into_iter()
            .flatten()
            .filter_map(|id| rules.get_by_index(id))
            .find(|t| {
                t.power > 0
                    && self.admits_building(rules, plan, t)
                    && self.prerequisites_met(rules, t)
                    && self.plans(t)
                    && self.within_build_limit(rules, t)
            })
    }

    pub(super) fn within_build_limit(&self, rules: &Rules, t: &Techno) -> bool {
        let limit = rules.build_limit_of(t);
        (limit > 0 && !rules.tracks_ownership(t))
            || self.build_plan.count(t.index) < limit.unsigned_abs()
    }

    fn separated_front(&self, b: &mut Battle) -> Option<bool> {
        let home = self.base_focus(b)?;
        let enemy = threat::base_center(b, self.threat.enemy()?)?;
        Some(b.needs_sea_crossing(home, enemy))
    }

    /// An island base needs a port before spending the remaining shore on
    /// duplicate industry and turrets. Keep the normal prerequisites intact.
    fn schedule_port(&mut self, b: &mut Battle, rules: &Rules) {
        if self.build_plan.reviewed_access {
            return;
        }
        let Some(separate) = self.separated_front(b) else {
            return;
        };
        self.build_plan.reviewed_access = true;
        if !separate {
            return;
        }
        let slots = &mut self.build_plan.slots;
        let factory = |slot: &Slot| match slot.need {
            Need::Building(id) => rules.get_by_index(id).and_then(producer_slot),
            _ => None,
        };
        let Some(port) = slots.iter().position(|s| factory(s) == Some(P_SHIP)) else {
            return;
        };
        let Some(war) = slots[..port].iter().position(|s| factory(s) == Some(P_WAR)) else {
            return;
        };
        slots[war + 1..=port].rotate_right(1);
    }

    pub(super) fn plan_building(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        share: &StrategyShare,
    ) -> bool {
        let Some(plan) = &rules.ai_plan else {
            // Small catalogs can supply a conventional faction without AI data.
            for &tid in build_chain(self.faction) {
                if self.owns(tid)
                    || (rules.has_skirmish_teams
                        && !rules
                            .get(tid)
                            .is_some_and(|t| self.kit.admits_tech(t.tech_level)))
                {
                    continue;
                }
                self.try_start(rules, tid);
                return true;
            }
            return self.expand_technology(rules);
        };
        if !self.capacity.yard {
            return false;
        }
        if !self.build_plan.generated {
            self.build_plan.slots = self
                .generate_plan(b, rules, plan)
                .into_iter()
                .map(|id| Slot::new(id.map_or(Need::Defense, Need::Building), None))
                .collect();
            self.build_plan.generated = true;
        }
        self.schedule_port(b, rules);
        // A house that unpacks again elsewhere keeps the same first slot.
        if let Some(first) = self.build_plan.slots.first_mut()
            && matches!(first.need, Need::Building(id) if plan.yards.contains(&id))
        {
            first.site = self.area.center();
        }
        self.build_plan.match_sites();
        let mut i = 0;
        while let Some(slot) = self.build_plan.slots.get(i).copied() {
            let id = match slot.need {
                Need::Building(id) => id,
                Need::Defense => {
                    i = self.resolve_defense(i, b, rules, plan, meta, share);
                    continue;
                }
            };
            let index = i;
            i += 1;
            let Some(t) = rules.get_by_index(id) else {
                continue;
            };
            if self.build_plan.settles(b, rules, t, slot) {
                continue;
            }
            if t.construction_yard
                || !self.prerequisites_met(rules, t)
                || !self.within_build_limit(rules, t)
                || !self.plans(t)
                || !rules.meets_stolen_tech(t, self.stolen_mask)
            {
                continue;
            }
            if t.water_bound && self.inland {
                self.build_plan.slots.remove(index);
                i = index;
                continue;
            }
            if slot.built {
                // The replacement goes wherever the base has room near its centre.
                self.build_plan.slots[index].site = None;
                self.build_plan.slots[index].built = false;
            }
            let projected = self
                .power_out
                .saturating_add(t.power)
                .saturating_sub(self.power_drain);
            let power_first = t.power < 0
                && projected < plan.surplus
                && !b.grid_drained(self.side)
                && self.blackout_frames() == 0;
            if power_first && let Some(plant) = self.generator(rules, plan) {
                return self.try_start(rules, &plant.id);
            }
            return self.try_start(rules, &t.id);
        }
        false
    }

    /// Settle what an open defense slot becomes and where it goes. The slot is
    /// dropped when no type or no site qualifies. Returns the slot to visit next.
    fn resolve_defense(
        &mut self,
        i: usize,
        b: &mut Battle,
        rules: &Rules,
        plan: &PlanRules,
        meta: &HashMap<u32, UnitMeta>,
        share: &StrategyShare,
    ) -> usize {
        if b.next_ai_choice(0..=99) < plan.wall_chance[difficulty_row(self.level)]
            && let Some(first) = self.plan_walls(i, rules, plan)
        {
            return first;
        }
        let found = self
            .select_defense(b, rules, meta, share)
            .and_then(|choice| {
                let t = rules.get_by_index(choice.index)?;
                let preference = Preference::Defense(choice, &self.defenses);
                Some((t.index, self.rim_site(b, plan, t, preference)?))
            });
        match found {
            Some((id, site)) => {
                self.build_plan.slots[i] = Slot::new(Need::Building(id), Some(site));
            }
            None => {
                self.build_plan.slots.remove(i);
            }
        }
        i
    }

    /// Replace a defense slot by a ring of walls around the last standing
    /// building before it that is meant to have one and does not.
    fn plan_walls(&mut self, i: usize, rules: &Rules, plan: &PlanRules) -> Option<usize> {
        let wall = plan
            .walls
            .iter()
            .copied()
            .find(|&id| plan.allows(id, self.faction))?;
        let slots = &mut self.build_plan.slots;
        let (at, protected) = (0..i).rev().find_map(|at| match slots[at] {
            Slot {
                need: Need::Building(id),
                site: Some(site),
                filled: true,
                ..
            } if plan.walled(id) && slots[at + 1].need != Need::Building(wall) => {
                Some((at, (site, rules.get_by_index(id)?)))
            }
            _ => None,
        })?;
        let ((x, y), t) = protected;
        let (w, h) = techno_foundation(t);
        let (left, top, right, bottom) = (x - 1, y - 1, x + w, y + h);
        // Corners first. The segments between two corners fill in by themselves
        // as far as the wall type reaches.
        let ring = [(right, bottom), (left, bottom), (right, top), (left, top)]
            .into_iter()
            .chain((y..bottom).rev().flat_map(|y| [(right, y), (left, y)]))
            .chain((x..right).rev().flat_map(|x| [(x, bottom), (x, top)]))
            .map(|site| Slot::new(Need::Building(wall), Some(site)));
        slots.remove(i);
        slots.splice(at + 1..at + 1, ring);
        Some(at + 1)
    }

    fn rim_site(
        &self,
        b: &Battle,
        plan: &PlanRules,
        t: &Techno,
        preference: Preference<'_>,
    ) -> Option<(i32, i32)> {
        let (w, h) = techno_foundation(t);
        let extra = plan.extra_border(t.index);
        let center = self.base_focus(b)?;
        self.area
            .site(b, self.side, center, Footprint { w, h, extra }, preference)
    }

    /// Water for a finished shipyard near the construction yard. The house only
    /// finds out here. After one failure it stops planning for the sea.
    pub(super) fn claim_dock(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        t: &Techno,
    ) -> Option<(i32, i32)> {
        self.job.as_mut()?.slot = self.build_plan.open_slot(b, rules, t);
        let (w, h) = techno_foundation(t);
        let yard = b
            .units_on_side(self.side)
            .map(|(_, u)| u)
            .find(|u| {
                u.hp > 0
                    && u.kind == KIND_BUILDING
                    && crate::battle::techno_for(meta, rules, u.id)
                        .is_some_and(|t| t.construction_yard)
            })
            .copied();
        let reach = rules
            .ai_plan
            .as_ref()
            .map_or(i32::MAX, |plan| plan.dock_reach);
        let yard_center = yard.map(|yard| {
            let (yw, yh) = b.structure_size(yard.id).unwrap_or((1, 1));
            (2 * yard.x + yw, 2 * yard.y + yh)
        });
        let site = self.base_focus(b).and_then(|home| {
            if let (Some(yard), Some(enemy), Some(_)) =
                (yard_center, self.threat.enemy(), &rules.ai_plan)
                && let Some(rival) = threat::base_center(b, enemy)
                && b.needs_sea_crossing(home, rival)
            {
                return b.overseas_dock(home, rival, (w, h), yard, reach);
            }
            b.dock_site(home.0, home.1, w, h).filter(|&(x, y)| {
                yard_center.is_none_or(|(cx, cy)| {
                    let dx = i64::from(2 * x + 1 - cx);
                    let dy = i64::from(2 * y + 1 - cy);
                    dx * dx + dy * dy <= (2 * i64::from(reach)).saturating_pow(2)
                })
            })
        });
        if site.is_none() {
            self.inland = true;
            self.give_up_site(false);
        }
        site
    }

    /// Ground for the finished building. `None` leaves it in the yard for now,
    /// or gives it up when the site cannot be used any more.
    pub(super) fn claim_site(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        plan: &PlanRules,
        t: &Techno,
    ) -> Option<(i32, i32)> {
        let job = self.job.as_mut()?;
        if job.retry != 0 {
            return None;
        }
        let slot = self.build_plan.open_slot(b, rules, t);
        job.slot = slot;
        let (w, h) = (job.w, job.h);
        let planned = slot.and_then(|i| self.build_plan.slots[i].site);
        let site = planned
            .filter(|&(x, y)| self.area.touches(x, y, w, h))
            .or_else(|| self.rim_site(b, plan, t, Preference::Center));
        let site = site.filter(|&(x, y)| {
            planned.is_some() || b.can_build(x, y, w, h) || self.separated_front(b) == Some(true)
        });
        let answer = site.map_or(SiteAnswer::Shut, |(x, y)| {
            b.ask_for_site(self.side, x, y, w, h)
        });
        match answer {
            SiteAnswer::Open => {
                if let Some(i) = slot {
                    self.build_plan.slots[i].site = site;
                }
                return site;
            }
            SiteAnswer::Busy => {
                if let Some(i) = slot {
                    let entry = &mut self.build_plan.slots[i];
                    entry.site = site;
                    entry.failures += 1;
                    if entry.failures > plan.placement_failures {
                        self.build_plan.slots.remove(i);
                    }
                }
                if let Some(job) = self.job.as_mut() {
                    job.retry = plan.placement_delay;
                }
            }
            SiteAnswer::Shut => {
                self.give_up_site(t.wall);
                // Keep the request, but let independent jobs (e.g. a water
                // foundation) proceed when this footprint has no room.
                if !t.wall
                    && site.is_none()
                    && let Some(i) = slot
                    && self.separated_front(b) == Some(true)
                {
                    self.build_plan.slots[i..].rotate_left(1);
                }
            }
        }
        None
    }

    /// Return the finished building. A wall segment without its cell is
    /// useless. Anything else looks for new ground on the next attempt.
    pub(super) fn give_up_site(&mut self, wall: bool) {
        if let Some(i) = self.job.as_ref().and_then(|job| job.slot) {
            if wall {
                self.build_plan.slots.remove(i);
            } else {
                self.build_plan.slots[i].site = None;
            }
        }
        self.refund_job();
    }

    /// The slot of the job that just went up now stands for that building.
    pub(super) fn fill_slot(&mut self, wall: bool) {
        if let Some(i) = self.job.as_ref().and_then(|job| job.slot) {
            // A lost wall segment is replaced in place, a building is not.
            self.build_plan.slots[i].built = !wall;
        }
    }
}

fn insert_slots(
    b: &mut Battle,
    order: &mut Vec<Option<u16>>,
    first: usize,
    count: u32,
    slot: Option<u16>,
) {
    // Only representable plan counts are valid. Reject an overflowing value
    // before drawing or mutating the list.
    let Ok(count) = u16::try_from(count) else {
        return;
    };
    for _ in 0..count {
        let at = if first + 1 < order.len() {
            1 + b.next_ai_choice(first as u32..=order.len() as u32 - 1) as usize
        } else {
            order.len()
        };
        order.insert(at, slot);
    }
}

#[cfg(test)]
mod tests;
