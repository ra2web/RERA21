//! ResourceDestination / ResourceGatherer flags and ordered AI economy candidates.
//! Side tables keyed by [`Techno::index`]; ordered lists from General.HarvesterUnit
//! and AI.BuildRefinery. No fields added to Techno.

use std::collections::BTreeMap;

use super::{SectionIndex, Techno, parse_bool, parse_list};

/// Per-type resource role flags (ResourceDestination / ResourceGatherer).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ResourceFlags {
    pub destination: bool,
    pub gatherer: bool,
}

/// Sparse side tables filled once while building [`super::Rules`].
pub(super) struct ResourceEconomyTables {
    pub flags: BTreeMap<u16, ResourceFlags>,
    pub harvester_units: Vec<String>,
    pub build_refinery: Vec<String>,
}

/// Scan indexed technos for resource flags; capture ordered economy name lists.
pub(super) fn build_tables(
    lookup: &SectionIndex<'_>,
    by_id: &mut BTreeMap<String, Techno>,
) -> ResourceEconomyTables {
    let mut flags = BTreeMap::new();
    for techno in by_id.values_mut() {
        let section = techno.id.as_str();
        let destination = parse_bool(
            lookup.value(section, "ResourceDestination").unwrap_or(""),
            false,
        );
        let gatherer = parse_bool(
            lookup.value(section, "ResourceGatherer").unwrap_or(""),
            false,
        );
        techno.quarters.gathering_destination = destination && gatherer;
        if destination || gatherer {
            flags.insert(
                techno.index,
                ResourceFlags {
                    destination,
                    gatherer,
                },
            );
        }
    }
    let harvester_units = parse_list(lookup.value("General", "HarvesterUnit").unwrap_or(""));
    let build_refinery = parse_list(lookup.value("AI", "BuildRefinery").unwrap_or(""));
    ResourceEconomyTables {
        flags,
        harvester_units,
        build_refinery,
    }
}

/// First listed type of this kind (1 vehicle, 2 building) that the house can own.
fn first_owned<'a>(
    rules: &'a super::Rules,
    names: &[String],
    kind: u8,
    owns: impl Fn(&Techno) -> bool,
) -> Option<&'a Techno> {
    names
        .iter()
        .filter_map(|name| rules.get(name))
        .find(|techno| techno.kind == kind && owns(techno))
}

/// Ore vehicle and refinery of a house. `General.HarvesterUnit` lists no slave
/// miner, so a house that uses one has only the refinery.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OreTypes<'a> {
    pub miner: Option<&'a Techno>,
    pub refinery: Option<&'a Techno>,
}

impl super::Rules {
    /// First General.HarvesterUnit vehicle owned by `faction`, if any.
    pub(crate) fn standard_miner_for(&self, faction: u8) -> Option<&Techno> {
        first_owned(self, &self.harvester_units, 1, |t| {
            self.faction_owns(faction, t)
        })
    }

    /// First AI.BuildRefinery building owned by `faction`, if any.
    pub(crate) fn buildable_refinery_for(&self, faction: u8) -> Option<&Techno> {
        first_owned(self, &self.build_refinery, 2, |t| {
            self.faction_owns(faction, t)
        })
    }

    /// Ore types of a mission house. A map can give a country a parent from
    /// another side: the parent decides the Owner list, and the side of the
    /// country itself decides which refinery the computer plans.
    pub(crate) fn ore_types_of(&self, country: &str) -> OreTypes<'_> {
        let entry = self.country(country);
        let parent = entry.map_or(country, |c| c.parent.as_str());
        let side = entry.and_then(|c| (0..=2).find(|&f| super::faction_side(f) == Some(c.side)));
        let owns = |t: &Techno| self.country_owns(t, Some(parent));
        OreTypes {
            miner: first_owned(self, &self.harvester_units, 1, owns),
            refinery: first_owned(self, &self.build_refinery, 2, |t| {
                owns(t)
                    && self.available_to_country(t, Some(country))
                    && self
                        .ai_plan
                        .as_ref()
                        .is_none_or(|plan| plan.allows_side(t.index, side))
            }),
        }
    }
}

#[cfg(test)]
mod tests;
