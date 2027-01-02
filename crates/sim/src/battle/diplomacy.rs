//! Skirmish seat / team tables plus campaign dynamic ally / anger / preferred targets.
//! Team lookups use the seat table. Named mission houses also have directed ties.

use super::{
    Battle, KIND_BASE, KIND_INFANTRY, KIND_TANK, Order, SIDE_ALLY, SIDE_ENEMY, SIDE_NEUTRAL,
    SIDE_PLAYER, maneuvers,
};

/// A team keeps its objective while each member navigates to its own free cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamDestination {
    Gather(i32, i32),
    Building(u32),
}

use rera21_profiles::seats::SIDE_MAX as SKIRMISH_SIDE_MAX;
pub(super) const SKIRMISH_SIDE_SLOTS: usize = (SKIRMISH_SIDE_MAX as usize) + 1;

use alloc::{collections::BTreeSet, vec::Vec};

/// Sentinel: no anger / preferred-enemy side.
const NO_ANGER: u8 = 255;
/// PreferredTarget "Anything" (RA2 enum value 1).
pub const PREFERRED_ANYTHING: i32 = 1;
const PREFERRED_BUILDING: i32 = 2;
const PREFERRED_HARVESTER: i32 = 3;
const PREFERRED_INFANTRY: i32 = 4;
const PREFERRED_VEHICLE: i32 = 5;
const PREFERRED_FACTORY: i32 = 6;
const PREFERRED_DEFENSE: i32 = 7;
// 8 = unused / leave ready in baseline SW path.
const PREFERRED_POWER: i32 = 9;
const PREFERRED_OCCUPY: i32 = 10;
const PREFERRED_ENGINEER: i32 = 11;

/// Compact seat table. Absent until [`Battle::set_skirmish_teams`] succeeds.
/// Campaign overlays (ally pairs, anger, preferred quarry) always apply.
#[derive(Clone)]
pub(super) struct Diplomacy {
    configured: bool,
    /// Registered combatant sides.
    combatant: [bool; SKIRMISH_SIDE_SLOTS],
    /// Seat controller, independent of alliance, visibility and local input.
    computer: [bool; SKIRMISH_SIDE_SLOTS],
    /// Team id per side; meaningful only when `combatant[side]`.
    team: [u8; SKIRMISH_SIDE_SLOTS],
    /// Sticky eliminated owners; cleared only on a successful new seat config.
    /// Combatant / team rows stay so end-of-match display can still read seats.
    eliminated: [bool; SKIRMISH_SIDE_SLOTS],
    /// Unordered campaign ally pairs `(lo, hi)` with `lo <= hi`.
    allies: BTreeSet<(u8, u8)>,
    /// Unlike player-relative sides, several distinct houses can share a team.
    house_links: BTreeSet<(u32, u32)>,
    player_house: Option<u32>,
    ally_reveal: bool,
    passive_houses: Vec<bool>,
    pub(super) civilian_house: Option<u32>,
    /// Additional campaign controllers are named house slots, never sides.
    controlled_houses: Vec<u32>,
    /// Ground vehicle duty after an Attack, in scenario house order.
    guard_area: Vec<(u32, bool)>,
    /// Per-side anger / preferred enemy (`NO_ANGER` = none). MakeEnemy sets; MakeAlly clears.
    anger: [u8; SKIRMISH_SIDE_SLOTS],
    /// PreferredTarget quarry type per side (`0` → treat as [`PREFERRED_ANYTHING`]).
    preferred_target: [i32; SKIRMISH_SIDE_SLOTS],
    /// Preferred target cell (map coords); `pref_cell_on` gates validity.
    /// Actions 135 / 136 only — never aliased to base center.
    pref_cell_x: [i32; SKIRMISH_SIDE_SLOTS],
    pref_cell_y: [i32; SKIRMISH_SIDE_SLOTS],
    pref_cell_on: [bool; SKIRMISH_SIDE_SLOTS],
    /// Alternate base center (action 137); separate from preferred cell.
    base_x: [i32; SKIRMISH_SIDE_SLOTS],
    base_y: [i32; SKIRMISH_SIDE_SLOTS],
    base_on: [bool; SKIRMISH_SIDE_SLOTS],
}

impl Default for Diplomacy {
    fn default() -> Self {
        Self {
            configured: false,
            combatant: [false; SKIRMISH_SIDE_SLOTS],
            computer: [false; SKIRMISH_SIDE_SLOTS],
            team: [0; SKIRMISH_SIDE_SLOTS],
            eliminated: [false; SKIRMISH_SIDE_SLOTS],
            allies: BTreeSet::new(),
            house_links: BTreeSet::new(),
            player_house: None,
            ally_reveal: false,
            passive_houses: Vec::new(),
            civilian_house: None,
            controlled_houses: Vec::new(),
            guard_area: Vec::new(),
            anger: [NO_ANGER; SKIRMISH_SIDE_SLOTS],
            preferred_target: [0; SKIRMISH_SIDE_SLOTS],
            pref_cell_x: [0; SKIRMISH_SIDE_SLOTS],
            pref_cell_y: [0; SKIRMISH_SIDE_SLOTS],
            pref_cell_on: [false; SKIRMISH_SIDE_SLOTS],
            base_x: [0; SKIRMISH_SIDE_SLOTS],
            base_y: [0; SKIRMISH_SIDE_SLOTS],
            base_on: [false; SKIRMISH_SIDE_SLOTS],
        }
    }
}

impl Diplomacy {
    fn slot(side: u8) -> Option<usize> {
        if side <= SKIRMISH_SIDE_MAX {
            Some(side as usize)
        } else {
            None
        }
    }

    fn pair_key(a: u8, b: u8) -> (u8, u8) {
        if a <= b { (a, b) } else { (b, a) }
    }

    fn has_campaign_ally(&self, a: u8, b: u8) -> bool {
        if a == b {
            return true;
        }
        self.allies.contains(&Self::pair_key(a, b))
    }

    fn set_campaign_ally(&mut self, a: u8, b: u8, form: bool) -> bool {
        if a == b || a == SIDE_NEUTRAL || b == SIDE_NEUTRAL {
            return false;
        }
        let pair = Self::pair_key(a, b);
        if form {
            self.allies.insert(pair);
        } else {
            self.allies.remove(&pair);
        }
        true
    }

    fn set_anger(&mut self, from: u8, to: Option<u8>) {
        let Some(i) = Self::slot(from) else {
            return;
        };
        self.anger[i] = match to {
            Some(t) if t != from && t != SIDE_NEUTRAL => t,
            _ => NO_ANGER,
        };
    }

    fn anger_of(&self, from: u8) -> Option<u8> {
        let i = Self::slot(from)?;
        let t = self.anger[i];
        if t == NO_ANGER { None } else { Some(t) }
    }

    fn set_preferred_target(&mut self, side: u8, target_type: i32) {
        if let Some(i) = Self::slot(side) {
            self.preferred_target[i] = target_type;
        }
    }

    fn preferred_target_of(&self, side: u8) -> i32 {
        Self::slot(side)
            .map(|i| {
                let v = self.preferred_target[i];
                if v == 0 { PREFERRED_ANYTHING } else { v }
            })
            .unwrap_or(PREFERRED_ANYTHING)
    }

    fn set_preferred_cell(&mut self, side: u8, cell: Option<(i32, i32)>) {
        let Some(i) = Self::slot(side) else {
            return;
        };
        match cell {
            Some((x, y)) if x != 0 || y != 0 => {
                self.pref_cell_x[i] = x;
                self.pref_cell_y[i] = y;
                self.pref_cell_on[i] = true;
            }
            _ => {
                self.pref_cell_on[i] = false;
            }
        }
    }

    fn preferred_cell_of(&self, side: u8) -> Option<(i32, i32)> {
        let i = Self::slot(side)?;
        if self.pref_cell_on[i] {
            Some((self.pref_cell_x[i], self.pref_cell_y[i]))
        } else {
            None
        }
    }

    fn set_base_center(&mut self, side: u8, cell: Option<(i32, i32)>) {
        let Some(i) = Self::slot(side) else {
            return;
        };
        match cell {
            Some((x, y)) if x != 0 || y != 0 => {
                self.base_x[i] = x;
                self.base_y[i] = y;
                self.base_on[i] = true;
            }
            _ => {
                self.base_on[i] = false;
            }
        }
    }

    fn base_center_of(&self, side: u8) -> Option<(i32, i32)> {
        let i = Self::slot(side)?;
        if self.base_on[i] {
            Some((self.base_x[i], self.base_y[i]))
        } else {
            None
        }
    }

    fn is_combatant(&self, side: u8) -> bool {
        if self.configured {
            return Self::slot(side).is_some_and(|i| self.combatant[i]);
        }
        side == SIDE_PLAYER || side == SIDE_ENEMY
    }

    fn allied(&self, a: u8, b: u8) -> bool {
        if a == b {
            return true;
        }
        if self.has_campaign_ally(a, b) {
            return true;
        }
        if self.configured {
            let (Some(ia), Some(ib)) = (Self::slot(a), Self::slot(b)) else {
                return false;
            };
            if !self.combatant[ia] || !self.combatant[ib] {
                return false;
            }
            let ta = self.team[ia];
            ta != 0 && ta == self.team[ib]
        } else {
            matches!((a, b), (SIDE_PLAYER, SIDE_ALLY) | (SIDE_ALLY, SIDE_PLAYER))
        }
    }

    fn hostile(&self, a: u8, b: u8) -> bool {
        if a == b {
            return false;
        }
        if self.has_campaign_ally(a, b) {
            return false;
        }
        if self.configured {
            self.is_combatant(a) && self.is_combatant(b) && !self.allied(a, b)
        } else {
            matches!(
                (a, b),
                (SIDE_PLAYER, SIDE_ENEMY) | (SIDE_ENEMY, SIDE_PLAYER)
            )
        }
    }

    fn is_eliminated(&self, side: u8) -> bool {
        Self::slot(side).is_some_and(|i| self.eliminated[i])
    }

    fn mark_eliminated(&mut self, side: u8) {
        if let Some(i) = Self::slot(side) {
            self.eliminated[i] = true;
        }
    }
}

/// Kind-only preferred-target filter (rules-backed factory/power/etc. need match layer).
fn preferred_kind_ok(preferred: i32, kind: u8) -> bool {
    match preferred {
        PREFERRED_ANYTHING | 0 => true,
        PREFERRED_BUILDING | PREFERRED_FACTORY | PREFERRED_DEFENSE | PREFERRED_POWER
        | PREFERRED_OCCUPY | PREFERRED_ENGINEER => kind == KIND_BASE,
        PREFERRED_HARVESTER | PREFERRED_VEHICLE => kind == KIND_TANK,
        PREFERRED_INFANTRY => kind == KIND_INFANTRY,
        8 => false,
        _ => true,
    }
}

impl Battle {
    /// Seed the actual directed declarations independently of the tactical sides.
    pub fn configure_mission_houses(
        &mut self,
        player: Option<u32>,
        links: impl IntoIterator<Item = (u32, u32)>,
    ) {
        self.diplomacy.player_house = player;
        self.diplomacy.guard_area.clear();
        self.diplomacy.passive_houses.clear();
        self.diplomacy.civilian_house = None;
        self.diplomacy.house_links = links.into_iter().collect();
    }

    /// House responsible for empty civilian shelters, in scenario order.
    pub fn set_mission_civilian(&mut self, slot: Option<u32>) {
        self.diplomacy.civilian_house = slot;
    }

    /// The map owner granting sight need not be a house the viewer controls.
    pub fn configure_mission_sight(
        &mut self,
        enabled: bool,
        passive: impl IntoIterator<Item = u32>,
    ) {
        let slots = &mut self.diplomacy.passive_houses;
        slots.clear();
        for slot in passive {
            let i = slot as usize;
            if i >= slots.len() {
                slots.resize(i + 1, false);
            }
            slots[i] = true;
        }
        self.diplomacy.ally_reveal = enabled;
    }

    /// Houses that never play, such as the owners of civilian buildings.
    pub fn passive_house(&self, slot: u32) -> bool {
        self.diplomacy.passive_houses.get(slot as usize) == Some(&true)
    }

    /// A source grants sight to its own house and, when enabled, the houses
    /// it lists as allies. Only scenarios with no house binding need a side fallback.
    #[inline]
    pub fn mission_sight_from(&self, owner: Option<u32>) -> Option<bool> {
        let viewer = self.viewer_house(SIDE_PLAYER)?;
        let owner = owner?;
        if self
            .diplomacy
            .passive_houses
            .get(owner as usize)
            .copied()
            .unwrap_or(false)
        {
            return Some(false);
        }
        Some(
            owner == viewer
                || (self.diplomacy.ally_reveal
                    && self.diplomacy.house_links.contains(&(owner, viewer))),
        )
    }

    #[inline]
    pub fn mission_sight_at(&self, index: usize) -> Option<bool> {
        if !self.campaign || index >= self.units.len() {
            return None;
        }
        self.mission_sight_from(self.controlling_house(index))
    }

    /// Replace the additional command grants. A house may share a tactical
    /// side or country with another house without sharing its input rights.
    pub fn set_mission_controlled_houses(&mut self, slots: impl IntoIterator<Item = u32>) {
        let controlled = &mut self.diplomacy.controlled_houses;
        controlled.clear();
        controlled.extend(slots);
        controlled.sort_unstable();
        controlled.dedup();
    }

    pub fn configure_mission_guards(&mut self, houses: impl IntoIterator<Item = (u32, bool)>) {
        let duties = &mut self.diplomacy.guard_area;
        duties.clear();
        duties.extend(houses);
        duties.sort_unstable();
    }

    pub(super) fn mission_area_duty(&self, i: usize) -> Option<bool> {
        let house = self.controlling_house(i)?;
        let duties = &self.diplomacy.guard_area;
        let row = duties
            .binary_search_by_key(&house, |&(owner, _)| owner)
            .ok()?;
        Some(duties[row].1)
    }

    /// Live roster authority only. Movement, targeting and action-specific
    /// restrictions still apply when the requested order is admitted.
    pub fn player_controls(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.player_controls_at(i))
    }

    /// Index form for callers already traversing the current roster.
    #[inline]
    pub fn player_controls_at(&self, index: usize) -> bool {
        let Some(unit) = self.units.get(index) else {
            return false;
        };
        if unit.hp <= 0 {
            return false;
        }
        self.player_controls_owner(unit.side, self.agents[index].house)
    }

    #[inline]
    pub(super) fn remote_human(&self, side: u8) -> bool {
        !self.human_banks.is_empty() && side != SIDE_PLAYER && self.human_credits(side).is_some()
    }

    /// Cargo keeps its owner's command rights while outside the live roster.
    pub(super) fn player_controls_owner(&self, side: u8, owner: Option<(u32, u8)>) -> bool {
        side == self.human_side
            || self.resolving_human_orders && self.remote_human(side)
            || self.campaign
                && self.owner_slot(side, owner).is_some_and(|slot| {
                    self.diplomacy.player_house == Some(slot)
                        || self
                            .diplomacy
                            .controlled_houses
                            .binary_search(&slot)
                            .is_ok()
                })
    }

    /// Named houses may share a tactical side. Resolve ownership at target
    /// selection time so captures, mind control and changes of treaty apply.
    pub fn mission_enemy_at(&self, house: u32, index: usize) -> bool {
        index < self.units.len()
            && self
                .controlling_house(index)
                .is_some_and(|other| self.mission_enemy_house(house, other))
    }

    pub fn mission_enemy_house(&self, house: u32, other: u32) -> bool {
        self.campaign
            && other != house
            && !self.passive_house(other)
            && !self.diplomacy.house_links.contains(&(house, other))
    }

    /// Evaluate a live contact from the acting house's perspective.
    /// Other owners can share either tactical side without sharing its treaties.
    /// A mission holds its map owners to their treaties like any house. In a
    /// skirmish the seats ignore them, but their armed units turn on the seats.
    #[inline]
    pub(super) fn hostile_contact(&self, actor: usize, target: usize) -> bool {
        let side = self.units[actor].side;
        let victim = self.units[target].side;
        if self.campaign
            && let (Some(a), Some(b)) = (
                self.controlling_house(actor),
                self.controlling_house(target),
            )
        {
            return a != b && !self.diplomacy.house_links.contains(&(a, b));
        }
        if side == SIDE_NEUTRAL {
            return self.map_owner_fights(actor)
                && self.is_combatant(victim)
                && !self.agents[actor].common_ally;
        }
        self.hostile(side, victim)
    }

    /// Armed units of a map owner act on their own once the roster names the
    /// parties. Anonymous scenery of a bare battle stays passive.
    pub(super) fn map_owner_fights(&self, ui: usize) -> bool {
        if self.campaign {
            self.controlling_house(ui).is_some()
        } else {
            self.skirmish_configured()
        }
    }

    /// Check diplomacy before admission, even if no selected weapon can fire.
    pub fn player_opposes_target(&self, ids: &[u32], target: u32) -> bool {
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        self.units[ti].hp > 0
            && ids.iter().any(|&id| {
                self.index_of(id)
                    .is_some_and(|i| self.player_controls_at(i) && self.hostile_contact(i, ti))
            })
    }

    /// Civilians and other owners that never take part in the fighting.
    pub(super) fn passive_owner(&self, i: usize) -> bool {
        self.units[i].side == SIDE_NEUTRAL
            || self
                .controlling_house(i)
                .is_some_and(|slot| self.diplomacy.passive_houses.get(slot as usize) == Some(&true))
    }

    /// Explicit diplomatic changes affect the two named houses only.
    pub fn set_house_alliance(&mut self, a: u32, b: u32, form: bool) {
        self.flow.invalidate();
        let mut changed = false;
        for edge in [(a, b), (b, a)] {
            changed |= if form {
                self.diplomacy.house_links.insert(edge)
            } else {
                self.diplomacy.house_links.remove(&edge)
            };
        }
        if changed {
            self.discard_marches();
        }
    }

    pub fn assign_mission_house(&mut self, id: u32, slot: u32) {
        if let Some(i) = self.index_of(id) {
            let owner = Some((slot, self.units[i].side));
            // A spy's visit belongs to the house that sent it.
            if self.agents[i].house != owner && self.infiltrate_spy_ok(i) {
                self.cancel_capture(&[id]);
            }
            self.transfer_owner(i, self.units[i].side, owner);
        } else {
            self.assign_cargo_house(id, slot);
        }
    }

    /// Independent field actors in simulation order. Carrier sorties are
    /// part of their carrier and must not keep a defeated house alive.
    pub fn population_units(&self) -> impl Iterator<Item = &super::Unit> {
        self.units
            .iter()
            .zip(&self.agents)
            .filter_map(|(unit, agent)| (agent.sortie_home == 0).then_some(unit))
    }

    /// Current campaign owner, including control transfers since placement.
    pub fn mission_house(&self, id: u32) -> Option<u32> {
        self.mission_house_at(self.index_of(id)?)
    }

    /// Current controller for a unit index from the same population pass.
    pub fn mission_house_at(&self, index: usize) -> Option<u32> {
        self.units.get(index)?;
        self.controlling_house(index)
    }

    pub(super) fn controlling_house(&self, i: usize) -> Option<u32> {
        self.owner_slot(self.units[i].side, self.agents[i].house)
    }

    /// Compare actual control, without treating an alliance or shared
    /// tactical side as a common owner. Unassigned actors use seat identity.
    pub(super) fn same_owner(&self, i: usize, j: usize) -> bool {
        if self.campaign {
            match (self.controlling_house(i), self.controlling_house(j)) {
                (Some(a), Some(b)) => return a == b,
                (None, None) => {}
                _ => return false,
            }
        }
        self.units[i].side == self.units[j].side
    }

    pub(super) fn owner_slot(&self, side: u8, assignment: Option<(u32, u8)>) -> Option<u32> {
        match assignment {
            Some((slot, bound)) if bound == side => Some(slot),
            _ if side == SIDE_PLAYER => self.diplomacy.player_house,
            _ => None,
        }
    }

    pub(super) fn viewer_house(&self, viewer: u8) -> Option<u32> {
        (self.campaign && viewer == SIDE_PLAYER)
            .then_some(self.diplomacy.player_house)
            .flatten()
    }

    /// Campaign declarations are directed and can distinguish houses on one tactical side.
    pub(super) fn considers_friendly(
        &self,
        from: u8,
        house: Option<u32>,
        to: u8,
        other: Option<u32>,
    ) -> bool {
        if self.campaign
            && let (Some(a), Some(b)) = (house, other)
        {
            return a == b || self.diplomacy.house_links.contains(&(a, b));
        }
        self.allied(from, to)
    }

    pub(super) fn friendly_to_viewer(&self, side: u8, house: Option<u32>, viewer: u8) -> bool {
        self.considers_friendly(side, house, viewer, self.viewer_house(viewer))
    }

    /// Explicit orders use the issuing house's declaration. A neutral map
    /// owner can be an ally without being an active combatant.
    pub(super) fn declared_ally(&self, actor: usize, target: usize) -> bool {
        (self.agents[target].common_ally && self.units[target].side == SIDE_NEUTRAL)
            || self.considers_friendly(
                self.units[actor].side,
                self.controlling_house(actor),
                self.units[target].side,
                self.controlling_house(target),
            )
    }

    /// An object of a map owner outside the acting house's alliances. Direct
    /// orders and heavy hulls treat it as an enemy. It is still no combatant:
    /// automatic searches follow [`Self::hostile_contact`] and pass it over.
    #[inline]
    pub(super) fn civilian_contact(&self, actor: usize, target: usize) -> bool {
        self.units[target].side == SIDE_NEUTRAL
            && self.units[actor].side != SIDE_NEUTRAL
            && !self.declared_ally(actor, target)
    }

    /// Skirmish seats share an alliance with one of the passive map owners.
    /// The bond ends for them when the object changes hands.
    pub fn set_common_ally(&mut self, id: u32) {
        if let Some(i) = self.index_of(id) {
            self.agents[i].common_ally = true;
        }
    }

    /// Retaliation consults the receiver's declaration only. A change of
    /// control after launch must not replace the projectile's owner.
    pub(super) fn hostile_damage_source(&self, victim: usize, source: usize, owner: u8) -> bool {
        if self.campaign
            && self.units[source].side == owner
            && let (Some(a), Some(b)) = (
                self.controlling_house(victim),
                self.controlling_house(source),
            )
        {
            return a != b && !self.diplomacy.house_links.contains(&(a, b));
        }
        let side = self.units[victim].side;
        if side == SIDE_NEUTRAL {
            return self.map_owner_fights(victim)
                && self.is_combatant(owner)
                && !self.agents[victim].common_ally;
        }
        if owner == SIDE_NEUTRAL {
            return self.map_owner_fights(source)
                && self.is_combatant(side)
                && !self.agents[source].common_ally;
        }
        self.orders_hostile(side, owner)
    }

    /// Both participants must accept the other. A tactical ally side alone
    /// does not imply consent from every house represented by that side.
    pub(super) fn mutual_order_partners(&self, i: usize, j: usize) -> bool {
        if self.campaign
            && let (Some(a), Some(b)) = (self.controlling_house(i), self.controlling_house(j))
        {
            let links = &self.diplomacy.house_links;
            return a == b || (links.contains(&(a, b)) && links.contains(&(b, a)));
        }
        let (a, b) = (self.units[i].side, self.units[j].side);
        self.orders_allied(a, b) && self.orders_allied(b, a)
    }

    /// Register skirmish seats `(side, team)` once at tick 0 (non-campaign).
    ///
    /// Requires exactly one side `0`, unique valid sides, at least one non-player
    /// seat, and every existing non-neutral unit side covered. Failures leave
    /// prior tables untouched; success rebuilds winner. Campaign overlays reset.
    pub fn set_skirmish_teams(&mut self, seats: &[(u8, u8)]) -> bool {
        // This compact API has no map metadata. A high sparse slot, or a
        // larger roster, indicates that extended team identifiers are valid.
        use rera21_profiles::seats::{CLASSIC_TEAMS, COMPACT_ROWS, row_for_side};
        if seats
            .iter()
            .all(|(side, _)| row_for_side(*side).is_some_and(|i| i < COMPACT_ROWS))
            && seats
                .iter()
                .any(|(_, team)| usize::from(*team) > CLASSIC_TEAMS)
        {
            return false;
        }
        // Legacy solo callers supply the local seat and its computer opponents.
        self.set_skirmish_seats(
            seats
                .iter()
                .map(|&(side, team)| (side, team, side != SIDE_PLAYER)),
        )
    }

    /// Register (side, team, computer) together, so a remote human has the
    /// same mission policy on every participant's simulation.
    pub fn set_skirmish_seats(&mut self, seats: impl IntoIterator<Item = (u8, u8, bool)>) -> bool {
        if self.tick != 0 || self.campaign {
            return false;
        }
        let mut next = Diplomacy {
            configured: true,
            ..Default::default()
        };
        let mut player_seats = 0u8;
        for (side, team, computer) in seats {
            // Reserved campaign / neutral owner ids stay out of skirmish seats.
            if rera21_profiles::seats::row_for_side(side).is_none() {
                return false;
            }
            if usize::from(team) > rera21_profiles::seats::MAX_TEAMS {
                return false;
            }
            let i = side as usize;
            if next.combatant[i] {
                return false;
            }
            next.combatant[i] = true;
            next.team[i] = team;
            next.computer[i] = computer;
            if side == SIDE_PLAYER {
                player_seats = player_seats.saturating_add(1);
            }
        }
        if player_seats != 1 {
            return false;
        }
        // At least one registered seat must be hostile to the player (reject all-allied).
        let has_hostile = (0..=SKIRMISH_SIDE_MAX).any(|side| next.hostile(SIDE_PLAYER, side));
        if !has_hostile {
            return false;
        }
        for u in &self.units {
            if u.side == SIDE_NEUTRAL {
                continue;
            }
            if !next.is_combatant(u.side) {
                return false;
            }
        }
        self.diplomacy = next;
        self.refresh_winner();
        true
    }

    /// Read current control after capture or a transfer. Passive map owners
    /// have no independent computer mission controller.
    pub(super) fn computer_controlled(&self, i: usize) -> bool {
        let side = self.units[i].side;
        if side == SIDE_NEUTRAL {
            return false;
        }
        if self.diplomacy.configured {
            return Diplomacy::slot(side).is_some_and(|slot| {
                self.diplomacy.computer[slot] && !self.diplomacy.eliminated[slot]
            });
        }
        if self.campaign
            && let (Some(player), Some(owner)) =
                (self.diplomacy.player_house, self.controlling_house(i))
        {
            return side != SIDE_ALLY && owner != player;
        }
        side == SIDE_ENEMY
    }

    /// A person commands the owner. Computer houses and the owners of map
    /// objects run their units by themselves.
    pub(super) fn person_controlled(&self, i: usize) -> bool {
        if self.campaign {
            return self.player_controls_at(i);
        }
        let side = self.units[i].side;
        if self.diplomacy.configured {
            return Diplomacy::slot(side).is_some_and(|slot| {
                self.diplomacy.combatant[slot] && !self.diplomacy.computer[slot]
            });
        }
        side == SIDE_PLAYER
    }

    /// Live house authority is checked again when a team instruction executes.
    pub fn ai_team_active(&self, side: u8) -> bool {
        !self.campaign
            && self.winner.is_none()
            && self.skirmish_configured()
            && side != SIDE_PLAYER
            && self.is_combatant(side)
            && Diplomacy::slot(side)
                .is_some_and(|s| self.diplomacy.computer[s] && !self.diplomacy.eliminated[s])
    }

    pub fn ai_team_target(&self, side: u8, target: u32) -> bool {
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        let u = self.units[ti];
        self.ai_team_active(side)
            && u.has_combat_position()
            && self.is_combatant(u.side)
            && !self.allied(side, u.side)
            && (!self.is_cloaked(target) || self.cloak_detected_by(side, ti))
            && (!self.is_disguised(target) || self.disguise_detected_by(side, target))
    }

    /// Distances use the same interpolated three-dimensional centres as team travel.
    pub fn response_distance(&self, side: u8, id: u32, target: u32) -> Option<i32> {
        let i = self.index_of(id)?;
        let ti = self.index_of(target)?;
        if !self.can_ai_attack_move(side, id) || !self.can_engage_target(i, ti) {
            return None;
        }
        let a = self.object_center_256(i);
        let t = self.object_center_256(ti);
        let mut square = 0u64;
        for axis in 0..3 {
            square = square.saturating_add(u64::from(a[axis].abs_diff(t[axis])).pow(2));
        }
        Some(square.isqrt().min(i32::MAX as u64) as i32)
    }

    /// Explicit team attacks use the same per-unit weapon and demolition
    /// eligibility as campaign teams. A hostile house can change mid-order.
    pub fn ai_team_attack(&mut self, side: u8, ids: &[u32], target: u32) -> usize {
        if !self.ai_team_target(side, target) {
            return 0;
        }
        let Some(ti) = self.index_of(target) else {
            return 0;
        };
        self.issue_team_attack(side, ids, super::ScriptTarget::Contact(target), ti);
        self.order_ids.len()
    }

    /// A new guard, movement or unrelated retaliation order cannot hold
    /// another objective open in the team script.
    pub fn ai_team_attacking(&self, side: u8, id: u32, target: u32) -> bool {
        self.index_of(id).is_some_and(|i| {
            self.units[i].side == side
                && self.units[i].hp > 0
                && self.agents[i].order == (Order::Attack { target })
        })
    }

    pub fn ai_team_stop(&mut self, side: u8, ids: &[u32]) {
        if self.ai_team_active(side) {
            self.issue_team_stop(side, ids);
        }
    }

    /// Whether [`Battle::set_skirmish_teams`] has been applied.
    pub fn skirmish_configured(&self) -> bool {
        self.diplomacy.configured
    }

    /// Registered skirmish combatant, or legacy sides 0/1 when unconfigured.
    pub fn is_combatant(&self, side: u8) -> bool {
        self.diplomacy.is_combatant(side)
    }

    /// Owners that may shoot each other under current rules (incl. campaign ally overlay).
    pub fn hostile(&self, a: u8, b: u8) -> bool {
        self.diplomacy.hostile(a, b)
    }

    /// Same owner, same non-zero team, campaign MakeAlly pair, or legacy player↔passive ally.
    pub fn allied(&self, a: u8, b: u8) -> bool {
        self.diplomacy.allied(a, b)
    }

    /// Campaign / skirmish MakeAlly (`form=true`) or MakeEnemy break (`form=false`).
    /// MakeAlly also clears `from→to` anger; MakeEnemy sets anger and breaks the pair.
    /// Named campaign participants use their own declarations instead.
    pub fn set_campaign_alliance(&mut self, from: u8, to: u8, form: bool) -> bool {
        self.flow.invalidate();
        let prior = self.allied(from, to);
        self.diplomacy.set_anger(from, (!form).then_some(to));
        let accepted = self.diplomacy.set_campaign_ally(from, to, form);
        if accepted && prior != self.allied(from, to) {
            self.discard_marches();
        }
        accepted
    }

    /// Direct anger / preferred-enemy side for AI trigger enemy selection.
    pub fn set_campaign_anger(&mut self, from: u8, to: Option<u8>) {
        self.diplomacy.set_anger(from, to);
    }

    /// Current anger target for `from`, if any.
    pub fn campaign_anger(&self, from: u8) -> Option<u8> {
        self.diplomacy.anger_of(from)
    }

    /// PreferredTarget action (35): quarry category for auto-acquire / SW.
    pub fn set_preferred_target(&mut self, side: u8, target_type: i32) {
        self.diplomacy.set_preferred_target(side, target_type);
    }

    /// Current PreferredTarget type (`1` = Anything when unset).
    pub fn preferred_target(&self, side: u8) -> i32 {
        self.diplomacy.preferred_target_of(side)
    }

    /// SetPreferredTargetCell / ClearPreferredTargetCell (map cell coords).
    pub fn set_preferred_target_cell(&mut self, side: u8, cell: Option<(i32, i32)>) {
        self.diplomacy.set_preferred_cell(side, cell);
    }

    /// Preferred attack cell for `side`, if set.
    pub fn preferred_target_cell(&self, side: u8) -> Option<(i32, i32)> {
        self.diplomacy.preferred_cell_of(side)
    }

    /// SetBaseCenterCell (action 137). Independent of preferred target cell.
    pub fn set_base_center_cell(&mut self, side: u8, cell: Option<(i32, i32)>) {
        self.diplomacy.set_base_center(side, cell);
    }

    /// Alternate base center for `side`, if set by action 137.
    pub fn base_center_cell(&self, side: u8) -> Option<(i32, i32)> {
        self.diplomacy.base_center_of(side)
    }

    /// Map width in cells (row-major partner for preferred-cell decode).
    pub fn map_width(&self) -> i32 {
        self.width
    }

    /// Map height in cells.
    pub fn map_height(&self) -> i32 {
        self.height
    }

    /// Whether `side` was marked eliminated after a successful seat config.
    /// Unconfigured battles always report false. Combatant / team rows are kept.
    pub fn skirmish_eliminated(&self, side: u8) -> bool {
        self.diplomacy.configured && self.diplomacy.is_eliminated(side)
    }

    /// Sticky defeat mark for a registered skirmish owner (combatant / team unchanged).
    pub(super) fn mark_skirmish_eliminated(&mut self, side: u8) {
        if self.diplomacy.configured {
            self.diplomacy.mark_eliminated(side);
        }
    }

    /// Locked-ally asset handoff: move every living on-map unit from `from` to `to`.
    ///
    /// Skirmish-only (rejects campaign / ended / unconfigured). Clears orders and
    /// control links, then flips side. Limbo cargo for arbitrary skirmish sides is
    /// outside this module (`scenario_cargo` only accepts campaign 0/1/2); callers
    /// should still run [`Battle::eliminate_skirmish_owner`] for residue.
    /// Returns how many on-map units changed hands.
    pub fn skirmish_transfer_assets(&mut self, from: u8, to: u8) -> u32 {
        if self.campaign || self.winner.is_some() || !self.skirmish_configured() {
            return 0;
        }
        if from == to || from == SIDE_NEUTRAL || to == SIDE_NEUTRAL {
            return 0;
        }
        if !self.is_combatant(from) || !self.is_combatant(to) {
            return 0;
        }
        if self.skirmish_eliminated(from) || self.skirmish_eliminated(to) {
            return 0;
        }

        self.order_ids.clear();
        for u in &self.units {
            if u.hp > 0 && u.side == from {
                self.order_ids.push(u.id);
            }
        }
        if self.order_ids.is_empty() {
            return 0;
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        let batch = core::mem::take(&mut self.order_ids);

        self.detach_scenario_control(&batch);
        self.cancel_boarding(&batch);
        self.cancel_capture(&batch);
        self.cancel_garrison(&batch);

        let mut moved = 0u32;
        for &id in &batch {
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            if self.units[ui].hp <= 0 || self.units[ui].side != from {
                continue;
            }
            self.clear_skirmish_orders(ui);
            if self.units[ui].kind == super::KIND_BASE {
                self.set_auto_repair(id, false);
            }
            self.assign_side(ui, to);
            moved = moved.saturating_add(1);
        }
        // Campaign-side cargo can still ride along when donor/beneficiary are 0/1/2.
        if matches!(to, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY) {
            self.transfer_living_passengers(from, to);
        }
        moved
    }

    /// Clear active orders for a skirmish ownership flip (mirrors scenario reset).
    fn clear_skirmish_orders(&mut self, ui: usize) {
        if ui >= self.agents.len() {
            return;
        }
        self.agents[ui].order = Order::Idle;
        self.agents[ui].retaliate = false;
        self.agents[ui].maneuver = maneuvers::Maneuver::None;
        self.agents[ui].garrison_target = None;
        self.agents[ui].engineer_target = None;
        self.agents[ui].sleeping = false;
        self.agents[ui].hunting = false;
    }

    pub(super) fn rally_point(&self, x: i32, y: i32) -> [i32; 3] {
        let height = self
            .terrain_grid()
            .and_then(|g| g.get(x, y))
            .map_or(0, |cell| cell.surface_z(cell.has_bridge(), 0, 0));
        [x * 256, y * 256, height]
    }

    /// Returns true while a member is travelling. A stopped straggler
    /// reacquires the objective without replacing the rest of the team's paths.
    pub fn ai_team_coordinate(
        &mut self,
        side: u8,
        ids: &[u32],
        destination: TeamDestination,
        radius: u32,
        aggressive: bool,
        first: bool,
    ) -> bool {
        if !self.ai_team_active(side) {
            return false;
        }
        self.coordinate_team(side, ids, destination, radius, aggressive, first)
    }

    /// A rally uses the campaign roster and a single shared waypoint. It
    /// resumes interrupted members without assigning fresh paths to the rest.
    pub fn script_gather(
        &mut self,
        side: u8,
        ids: &[u32],
        cell: (i32, i32),
        radius: u32,
        aggressive: bool,
        first: bool,
    ) -> bool {
        self.campaign
            && self.winner.is_none()
            && self.coordinate_team(
                side,
                ids,
                TeamDestination::Gather(cell.0, cell.1),
                radius,
                aggressive,
                first,
            )
    }

    fn coordinate_team(
        &mut self,
        side: u8,
        ids: &[u32],
        destination: TeamDestination,
        radius: u32,
        aggressive: bool,
        first: bool,
    ) -> bool {
        let (x, y, goal, allowance) = match destination {
            TeamDestination::Gather(x, y) if self.in_bounds(x, y) => {
                (x, y, self.rally_point(x, y), 0)
            }
            TeamDestination::Building(id) => {
                let Some(i) = self.index_of(id) else {
                    return false;
                };
                let u = self.units[i];
                if u.hp <= 0 || u.kind != KIND_BASE {
                    return false;
                }
                let (w, h) = self.structure_size(id).unwrap_or((1, 1));
                (
                    u.x,
                    u.y,
                    self.object_center_256(i),
                    (w as u64 + h as u64) * 64,
                )
            }
            _ => return false,
        };
        let within = |p: [i32; 3], q: [i32; 3], d: u64| {
            let sum = (0..3).fold(0u64, |v, axis| {
                v.saturating_add(u64::from(p[axis].abs_diff(q[axis])).pow(2))
            });
            super::range_square(sum) < (d + 1).saturating_pow(2)
        };
        self.order_ids.clear();
        let mut moving = false;
        for &id in ids {
            let Some(i) = self.index_of(id) else { continue };
            let u = self.units[i];
            if u.hp <= 0 || u.side != side || !self.unit_mobile(i) || self.is_controlled(id) {
                continue;
            }
            if self.campaign && self.grip_blocks_action(i) {
                moving = true;
                continue;
            }
            let a = &self.agents[i];
            let in_stride = a.move_cooldown != 0 && a.motion.stride != 0;
            let aircraft = self.airfield.yaw(id).is_some();
            let balloon = a.motion.jet != 0 && self.jet_profile(i).balloon_hover;
            let pos = self.object_center_256(i);
            let stray = u64::from(radius) * if self.air_target(i) { 2 } else { 1 };
            let near = within(pos, goal, stray + allowance)
                && (!aircraft || a.motion.air_height == 0 || (u.x, u.y) == (x, y));
            if near {
                if let Order::Move { x: nx, y: ny } = a.order {
                    // A jumpjet ends its flight on its own.
                    if !in_stride
                        && a.motion.jet == 0
                        && within(
                            pos,
                            self.rally_point(nx, ny),
                            u64::from(self.drive_stop_radius),
                        )
                    {
                        self.agents[i].order = Order::Idle;
                        self.agents[i].path_outside = false;
                        self.clear_maneuver(i);
                    } else if !(aircraft && (u.x, u.y) == (nx, ny))
                        && !(balloon && stray > 0 && within(pos, goal, stray + allowance - 1))
                    {
                        moving = true;
                    }
                } else {
                    moving |= in_stride && !balloon;
                }
                continue;
            }
            if aggressive && matches!(a.order, Order::Attack { .. }) {
                continue;
            }
            moving = true;
            if first || (!in_stride && !matches!(a.order, Order::Move { .. })) {
                self.order_ids.push(id);
            }
        }
        if !self.order_ids.is_empty() {
            let source = if self.campaign {
                super::MoveSource::Script
            } else {
                super::MoveSource::Automatic
            };
            self.commit_side_move(x, y, source);
        }
        moving
    }

    /// Skirmish AI move for living mobile units of `side`.
    /// Only registered non-player combatants; rejects campaign, ended battles,
    /// out-of-bounds cells, and i32 extremes.
    pub fn ai_move_for(&mut self, side: u8, ids: &[u32], x: i32, y: i32) {
        if self.campaign || self.winner.is_some() {
            return;
        }
        if side == SIDE_PLAYER || !self.is_combatant(side) {
            return;
        }
        self.issue_side_move(side, ids, x, y, super::MoveSource::Automatic);
    }

    /// Single-pass nearest living hostile (Chebyshev, then smaller id).
    /// Anger side is preferred when set; PreferredTarget filters by unit kind.
    /// When `attacker` is set, skips candidates that fail [`Battle::can_engage_target`].
    pub(super) fn nearest_hostile_living(
        &self,
        from_side: u8,
        x: i32,
        y: i32,
        attacker: Option<usize>,
    ) -> Option<u32> {
        if attacker.is_some_and(|ui| self.units.get(ui).is_none_or(|u| u.in_parasite_limbo())) {
            return None;
        }
        let anger = self.diplomacy.anger_of(from_side);
        let preferred = self.diplomacy.preferred_target_of(from_side);
        let mut best: Option<(i32, i32, u32)> = None; // (anger_rank, dist, id)
        for (ui, u) in self.units.iter().enumerate() {
            if u.hp <= 0 || !self.hostile(from_side, u.side) {
                continue;
            }
            if !attacker.map_or_else(
                || self.auto_candidate(ui),
                |ai| self.acquisition_candidate(ai, ui),
            ) {
                continue;
            }
            if !preferred_kind_ok(preferred, u.kind) {
                continue;
            }
            if let Some(ai) = attacker
                && (!self.can_engage_target(ai, ui) || !self.worth_firing_at(ai, ui))
            {
                continue;
            }
            let anger_rank = match anger {
                Some(a) if u.side == a => 0,
                Some(_) => 1,
                None => 0,
            };
            let d = super::chebyshev(x, y, u.x, u.y);
            let better = match best {
                None => true,
                Some((br, bd, bid)) => {
                    anger_rank < br || (anger_rank == br && (d < bd || (d == bd && u.id < bid)))
                }
            };
            if better {
                best = Some((anger_rank, d, u.id));
            }
        }
        best.map(|(_, _, id)| id)
    }

    /// Nearest living hostile already inside weapon range.
    /// Delegates to the spatial / scan path with a legacy opposite-side hint.
    pub(super) fn nearest_hostile_in_weapon_range(&mut self, attacker: usize) -> Option<u32> {
        if attacker >= self.units.len() {
            return None;
        }
        self.nearest_living_in_weapon_range(attacker, self.hostile_side_hint(attacker))
    }

    /// Unconfigured battles use an exact side filter. Configured battles
    /// resolve hostility from diplomacy and ignore the hint.
    pub(super) fn hostile_side_hint(&self, attacker: usize) -> u8 {
        if self.units[attacker].side == SIDE_PLAYER {
            SIDE_ENEMY
        } else {
            SIDE_PLAYER
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod mission_control;
