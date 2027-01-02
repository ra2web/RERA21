//! Which objects an automatic search may pick. Orders name their target and
//! never ask here.

use super::super::{Battle, KIND_BASE, SIDE_PLAYER};

/// A search skips a target whose armor lets less than 2 percent of the
/// warhead's damage through. Orders and return fire still engage it.
const SEARCH_MIN_VERSES: i32 = 20;

/// Type-specific behavior for searches and player-directed watches.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SearchTraits {
    /// How an attacker treats a contact already covered by incoming fire.
    pub vhp_scan: super::VhpScan,
    /// No search picks it (`LegalTarget=no`, walls, hidden and immune structures).
    pub barred: bool,
    /// `Insignificant=yes`: passed over while it belongs to the map.
    pub insignificant: bool,
    /// A building that has no weapon or poses no threat. A person's units
    /// leave it to orders. Computer houses and map owners do attack it.
    pub harmless: bool,
    /// No equipped slot for a player-directed area watch. A tool is an
    /// equipped slot even when it cannot deal damage or acquire enemies.
    pub unarmed: bool,
    /// The untargeted Guard command can also start a resource search.
    pub guard_action: super::super::GuardAction,
    /// `Sight` in cells. A person's unit answers an attacker beyond it only
    /// within weapon range. Without a value it answers from any distance.
    pub sight: Option<u16>,
    /// An entry of `AircraftTypes`. A search also finds it in the shroud.
    pub aircraft: bool,
}

/// What the player of a mission knows about an object on the map.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::battle) enum Sighting {
    /// It has entered the map since the last look at the shroud.
    #[default]
    New,
    Hidden,
    /// Seen once. It stays known after it has gone back into the shroud.
    Seen,
}

impl Battle {
    /// Replace the units that a script team leads. `ids` must be sorted.
    pub fn set_script_members(&mut self, ids: &[u32]) {
        self.script_members.clear();
        self.script_members.extend_from_slice(ids);
    }

    /// A person gives this unit its orders, and no script team leads it.
    pub(super) fn commanded_by_person(&self, i: usize) -> bool {
        self.person_controlled(i)
            && self
                .script_members
                .binary_search(&self.units[i].id)
                .is_err()
    }

    /// Look at every object that the player of a mission has not seen yet.
    /// Explored ground under one cell of the object is enough.
    pub(in crate::battle) fn discover_objects(&mut self, explored: &dyn Fn(u8, i32, i32) -> bool) {
        for i in 0..self.units.len() {
            let unit = self.units[i];
            if self.agents[i].sighting == Sighting::Seen || unit.hp <= 0 || unit.in_parasite_limbo()
            {
                continue;
            }
            let (x, y) = self.sight_cell(i).unwrap_or((unit.x, unit.y));
            let (w, h) = self.footprint(unit.id).map_or((1, 1), |f| (f.w, f.h));
            let seen = (y..y + h).any(|y| (x..x + w).any(|x| explored(SIDE_PLAYER, x, y)));
            self.agents[i].sighting = if seen {
                Sighting::Seen
            } else {
                Sighting::Hidden
            };
        }
    }

    /// In a mission, a search for the player skips what the player has never
    /// seen. Computer houses have no such rule, and a skirmish game hides nothing.
    fn hidden_from_search(&self, attacker: usize, target: usize) -> bool {
        let agent = &self.agents[target];
        agent.sighting == Sighting::Hidden
            && !agent.search.aircraft
            && self.person_controlled(attacker)
    }

    /// Mind control makes a civilian matter to every search. So does a
    /// change of owner for a civilian building.
    fn taken_from_the_map(&self, i: usize) -> bool {
        let unit = self.units[i];
        self.is_controlled(unit.id)
            || self.control.permanent.contains_key(&unit.id)
            || (unit.kind == KIND_BASE && !self.passive_owner(i))
    }

    /// Occupants arm a building and give it a threat of its own.
    fn occupied(&self, i: usize) -> bool {
        let id = self.units[i].id;
        self.is_shelter(id) && self.shelter_cargo_count(id) > 0
    }

    fn searchable(&self, target: usize) -> bool {
        let traits = self.agents[target].search;
        self.entered_play_area(target)
            && !self.units[target].in_parasite_limbo()
            && !traits.barred
            && (!traits.insignificant || self.taken_from_the_map(target))
    }

    /// Targets for a search that acts for a whole side instead of a unit.
    pub(in crate::battle) fn auto_candidate(&self, target: usize) -> bool {
        self.searchable(target) && (!self.agents[target].search.harmless || self.occupied(target))
    }

    /// Type and owner rules for a contact of `attacker`. They also hold for a
    /// contact that is already engaged, so the warhead is not tested here.
    pub(in crate::battle) fn acquisition_candidate(&self, attacker: usize, target: usize) -> bool {
        // Secondary-only land fire is an explicit order capability. A threat
        // search tests the occupied surface before scoring the contact.
        if self.agents[attacker].naval.land == 2 && !self.air_target(target) {
            let u = self.units[target];
            if !self.cell_is_water(u.x, u.y) {
                return false;
            }
        }
        self.searchable(target)
            && !self.drain_station_busy(attacker, target)
            && !self.hidden_from_search(attacker, target)
            && (!self.agents[target].search.harmless
                || !self.commanded_by_person(attacker)
                || self.occupied(target)
                || (self.berth_peer(target).is_some() && self.claims_bunker(attacker)))
    }

    /// The warhead that `attacker` would use does enough harm to start a
    /// fight. A target without an eligible weapon is left to the caller.
    pub(in crate::battle) fn worth_firing_at(&self, attacker: usize, target: usize) -> bool {
        let Some(spec) = self.agents[attacker].spec.as_ref() else {
            return true;
        };
        let armor = usize::from(self.agents[target].spec.map_or(0, |s| s.armor).min(10));
        if Self::verses_worthwhile(&spec.verses, armor)
            && spec
                .secondary
                .is_none_or(|s| Self::verses_worthwhile(&s.verses, armor))
        {
            return true;
        }
        self.select_engage_weapon(attacker, target)
            .is_none_or(|(_, weapon)| Self::verses_worthwhile(weapon.verses, armor))
    }

    pub(in crate::battle) fn verses_worthwhile(verses: &[i32; 11], armor: usize) -> bool {
        verses[armor] >= SEARCH_MIN_VERSES
    }
}

#[cfg(test)]
mod tests;
