//! One live roster scan for slave managers, miners, docks, and purifiers.

use std::collections::HashMap;
use std::ops::Range;

use crate::battle::parallel;

use rera21_sim::battle::KIND_BASE;

use super::super::factory::{foundation_of, techno_foundation};
use super::{Battle, Rules, UnitMeta, named_harvester, named_refinery};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Roles {
    pub index: u16,
    pub master: bool,
    pub miner: bool,
    pub purifier: bool,
    pub dock: Option<(i32, i32)>,
}

impl Roles {
    fn read(rules: &Rules, name: &str) -> Self {
        let techno = rules.get(name);
        let ability = techno.and_then(|t| rules.abilities(t.index));
        let master = ability.is_some_and(|a| !a.enslaves.is_empty() && a.slaves_number > 0);
        let refinery = techno.is_some_and(|t| t.refinery) || named_refinery(name);
        Self {
            index: techno.map_or(0, |t| t.index),
            master,
            miner: !master && (techno.is_some_and(|t| t.harvester) || named_harvester(name)),
            purifier: ability.is_some_and(|a| a.ore_purifier),
            dock: refinery.then(|| {
                techno
                    .map(techno_foundation)
                    .unwrap_or_else(|| foundation_of(name, KIND_BASE))
            }),
        }
    }
}

/// Rows remain in unit-id order. Consumers only change worker flags and local
/// bookkeeping before the first operation that can insert a unit (crew spawn).
#[derive(Default)]
pub(super) struct Roster {
    pub rows: Vec<(usize, Roles)>,
    chunks: Vec<Vec<(usize, Roles)>>,
}

impl Roster {
    pub(super) fn refresh(&mut self, b: &Battle, rules: &Rules, meta: &HashMap<u32, UnitMeta>) {
        let len = b.units().len();
        if !parallel::split_roster(len) {
            Self::collect(&mut self.rows, 0..len, b, meta, |name| {
                Roles::read(rules, name)
            });
            return;
        }
        // Each worker classifies immutable rows. Preserve the order used by
        // refinery ties and registration, regardless of worker completion.
        parallel::for_each_chunk(len, &mut self.chunks, |range, out| {
            Self::collect(out, range, b, meta, |name| Roles::read(rules, name));
        });
        self.rows.clear();
        for chunk in &mut self.chunks {
            self.rows.append(chunk);
        }
    }

    fn collect(
        out: &mut Vec<(usize, Roles)>,
        rows: Range<usize>,
        b: &Battle,
        meta: &HashMap<u32, UnitMeta>,
        mut classify: impl FnMut(&str) -> Roles,
    ) {
        out.clear();
        // This lookup is local to one pass. Names are borrowed, compared in full,
        // and re-resolved on collisions. The number of types is unrestricted.
        let mut recent = [None; 128];
        for slot in rows {
            let unit = &b.units()[slot];
            if unit.hp <= 0 {
                continue;
            }
            let Some(name) = meta.get(&unit.id).and_then(|m| m.type_id.as_deref()) else {
                continue;
            };
            let key = name.bytes().fold(0u8, |h, byte| h.rotate_left(3) ^ byte);
            let idx = usize::from(key) % recent.len();
            let entry = &mut recent[idx];
            let role = match *entry {
                Some((cached, role)) if cached == name => role,
                _ => {
                    let role = classify(name);
                    *entry = Some((name, role));
                    role
                }
            };
            if role.master
                || role.miner
                || role.dock.is_some()
                || (role.purifier && unit.kind == KIND_BASE)
            {
                out.push((slot, role));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Sections;
    use rera21_sim::battle::{KIND_TANK, SIDE_PLAYER, Unit};

    fn group(size: u32) -> (Battle, HashMap<u32, UnitMeta>) {
        let mut meta = HashMap::new();
        let units = (1..=size)
            .map(|id| {
                meta.insert(
                    id,
                    UnitMeta {
                        type_id: Some("TANK".into()),
                        ..Default::default()
                    },
                );
                Unit {
                    id,
                    side: SIDE_PLAYER,
                    kind: KIND_TANK,
                    x: (id % 16) as i32,
                    y: (id / 16) as i32,
                    hp: 100,
                }
            })
            .collect();
        let height = 1 + size as i32 / 16;
        (
            Battle::new(16, height, units, vec![false; 16 * height as usize]),
            meta,
        )
    }

    #[test]
    fn repeated_army_type_resolves_once_per_pass_and_morphs_are_live() {
        let (b, mut meta) = group(184);
        let rules = Rules::new(&Sections::from([
            ("VehicleTypes".into(), vec![("0".into(), "TANK".into())]),
            ("TANK".into(), vec![("Strength".into(), "100".into())]),
        ]));
        let mut roster = Roster::default();
        let mut calls = 0;
        for _ in 0..64 {
            Roster::collect(&mut roster.rows, 0..b.units().len(), &b, &meta, |name| {
                calls += 1;
                Roles::read(&rules, name)
            });
            assert!(roster.rows.is_empty());
        }
        assert_eq!(calls, 64);
        meta.get_mut(&184).unwrap().type_id = Some("hArV".into());
        roster.refresh(&b, &rules, &meta);
        assert_eq!(roster.rows.len(), 1);
        let (slot, role) = roster.rows[0];
        assert_eq!(b.units()[slot].id, 184);
        assert!(role.miner);
        meta.remove(&184);
        roster.refresh(&b, &rules, &meta);
        assert!(roster.rows.is_empty());
    }

    #[test]
    fn sparse_roles_keep_roster_order_across_partitions_and_reuse() {
        let (b, mut meta) = group(4256);
        let rules = Rules::new(&Sections::new());
        let mut roster = Roster::default();
        let mut reference = Vec::new();
        for step in [5, 0, 7] {
            for (&id, row) in &mut meta {
                row.type_id = Some(
                    if step > 0 && id.is_multiple_of(step) {
                        "HARV"
                    } else {
                        "OTHER"
                    }
                    .into(),
                );
            }
            roster.refresh(&b, &rules, &meta);
            Roster::collect(&mut reference, 0..b.units().len(), &b, &meta, |name| {
                Roles::read(&rules, name)
            });
            assert_eq!(roster.rows, reference);
            assert_eq!(
                roster.rows.len(),
                4256u32.checked_div(step).unwrap_or(0) as usize
            );
        }
    }

    #[test]
    fn colliding_and_mixed_types_match_direct_rules_in_roster_order() {
        let (b, mut meta) = group(184);
        let mut sections = Sections::new();
        let mut names = Vec::new();
        for id in 1..=184 {
            let name = format!("CUSTOM{id}");
            names.push((id.to_string(), name.clone()));
            let mut values = vec![("Strength".into(), "100".into())];
            if id % 2 == 0 {
                values.push(("ResourceGatherer".into(), "yes".into()));
            }
            if id % 3 == 0 {
                values.push(("Refinery".into(), "yes".into()));
            }
            sections.insert(name.clone(), values);
            meta.get_mut(&id).unwrap().type_id = Some(name);
        }
        sections.insert("VehicleTypes".into(), names);
        let mut roster = Roster::default();
        roster.refresh(&b, &Rules::new(&sections), &meta);
        let mut expected = (1..=184).filter(|id| id % 2 == 0 || id % 3 == 0);
        for &(slot, role) in &roster.rows {
            let id = expected.next().unwrap();
            assert_eq!(b.units()[slot].id, id);
            assert_eq!(role.miner, id % 2 == 0);
            assert_eq!(role.dock.is_some(), id % 3 == 0);
        }
        assert_eq!(expected.next(), None);
        roster.refresh(&b, &Rules::new(&Sections::new()), &meta);
        assert!(
            roster.rows.is_empty(),
            "no eligibility survives a rules replacement"
        );
    }
}
