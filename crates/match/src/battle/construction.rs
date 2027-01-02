//! Building admission and visual progress use the same first mission visit.

use super::{Battle, BattleSession, Rules, Techno, techno_for};
use rera21_sim::battle::FoundationAccess;

#[derive(Clone, Copy)]
pub(super) enum Placement {
    Player,
    Computer,
    Scenario,
    Unfold,
}

pub(super) fn foundation_access(rules: &Rules, building: &Techno) -> FoundationAccess {
    if building.refinery {
        FoundationAccess::Refinery {
            apron: rules.refinery_apron(building.index),
        }
    } else if rules
        .factory_lane(building.index)
        .is_some_and(|lane| lane.apron)
    {
        FoundationAccess::FactoryApron
    } else {
        FoundationAccess::Solid
    }
}

/// Register passable cells and roof height after reserving any building footprint.
/// The building owner and its production queue do not change the footprint.
pub(super) fn register_access(b: &mut Battle, id: u32, rules: &Rules, building: &Techno) {
    if let Some(&levels) = rules.roof_levels.get(&building.index) {
        b.set_structure_roof(id, levels);
    }
    if let Some(gate) = rules.abilities(building.index).filter(|a| a.gate) {
        b.set_gate(id, gate.gate_travel_ticks, gate.gate_close_ticks);
    }
    match foundation_access(rules, building) {
        FoundationAccess::Solid => {}
        FoundationAccess::FactoryApron => {
            b.set_factory_apron(id);
        }
        FoundationAccess::Refinery { apron } => {
            b.set_refinery_access(id, apron);
        }
    }
}

impl Placement {
    fn first_visit(self) -> u32 {
        match self {
            // The yard queues player placement, then promotes it on its next visit.
            Self::Player => 2,
            // The computer starts construction in its placement visit.
            Self::Computer | Self::Scenario => 0,
            // A morph has already promoted the mission when the new body appears.
            Self::Unfold => 1,
        }
    }

    pub(super) fn begin(self, battle: &mut Battle, id: u32, rules: &Rules, building: &Techno) {
        register_access(battle, id, rules, building);
        if matches!(self, Self::Unfold) {
            battle.record_campaign_event(rera21_sim::battle::CampaignEvent::Unfolded {
                id,
                house: battle.mission_house(id),
            });
        }
        let duration = building.construction.map_or_else(
            || {
                rules
                    .buildup_ticks
                    .saturating_add(u32::from(rules.buildup_ticks != 0))
            },
            |control| self.first_visit().saturating_add(control.active_ticks()),
        );
        if matches!(self, Self::Scenario) {
            battle.begin_scenario_buildup_for(id, duration);
        } else {
            battle.begin_buildup_for(id, duration);
        }
    }
}

impl BattleSession {
    /// Tick on which a visible structure finished construction in this match.
    pub fn structure_completed_at(&self, id: u32) -> Option<u32> {
        self.visible_body(id)?.structure_completed_at(id)
    }

    /// Start of layers that were already attached on placement.
    pub fn initial_layers_at(&self, id: u32) -> Option<u32> {
        self.visible_body(id)?.initial_layers_at(id)
    }

    /// State of the scenario switch of a visible structure, apart from its house grid.
    pub fn structure_switched_on(&self, id: u32) -> Option<bool> {
        Some(self.visible_body(id)?.is_building_turned_on(id))
    }

    /// Opening distance and total travel of the visible gate.
    pub fn gate_position(&self, id: u32) -> Option<(u32, u32)> {
        self.visible_body(id)?.gate_position(id)
    }

    /// Age of the active body sequence and the length of one full cycle.
    /// The visible first frame is held while the mission is still queued.
    pub fn buildup_animation(&self, id: u32) -> Option<(u32, u32)> {
        let progress = self.buildup(id)?;
        let control = self
            .rules
            .as_ref()
            .and_then(|rules| techno_for(&self.unit_meta, rules, id))
            .and_then(|building| building.construction);
        let selling = self.sale_animation(id);
        // The final sale visit holds the footprint but has no visible frame.
        let last_frame = progress.1.saturating_sub(u32::from(selling.is_some()));
        let (elapsed, cycle) = control.map_or(progress, |c| c.animation(progress.0, last_frame));
        if selling == Some(false) {
            return None;
        }
        if selling == Some(true) || self.packing.iter().any(|order| order.id == id) {
            return Some((cycle.saturating_sub(1).saturating_sub(elapsed), cycle));
        }
        Some((elapsed, cycle))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Sections;
    use rera21_sim::battle::{KIND_BASE, Unit};

    #[test]
    fn construction_visit_and_last_stage_follow_placement_and_sheet() {
        for (frames, active, interval) in
            [(25u32, 48u32, 2u32), (26, 50, 2), (31, 30, 1), (54, 1, 0)]
        {
            let mut sections = Sections::new();
            sections.insert("General".into(), vec![("BuildupTime".into(), ".06".into())]);
            sections.insert("BuildingTypes".into(), vec![("0".into(), "SITE".into())]);
            sections.insert(
                "SITE".into(),
                vec![("BuildupFrames".into(), frames.to_string())],
            );
            let rules = Rules::new(&sections);
            let site = rules.get("SITE").unwrap();
            let control = site.construction.unwrap();
            for (placement, first) in [
                (Placement::Player, 2),
                (Placement::Computer, 0),
                (Placement::Scenario, 0),
                (Placement::Unfold, 1),
            ] {
                let mut b = Battle::new(
                    4,
                    4,
                    vec![
                        Unit {
                            id: 1,
                            side: 0,
                            kind: KIND_BASE,
                            x: 0,
                            y: 0,
                            hp: 1000,
                        },
                        Unit {
                            id: 2,
                            side: 1,
                            kind: KIND_BASE,
                            x: 3,
                            y: 3,
                            hp: 1000,
                        },
                    ],
                    vec![false; 16],
                );
                placement.begin(&mut b, 1, &rules, site);
                assert_eq!(
                    b.initial_layers_at(1),
                    matches!(placement, Placement::Scenario).then_some(0)
                );
                for age in 0..first + active {
                    let (elapsed, last) = b.buildup(1).unwrap();
                    assert_eq!(elapsed, age);
                    let (body_age, cycle) = control.animation(elapsed, last);
                    assert_eq!(body_age, age.saturating_sub(first));
                    assert_eq!(cycle, (interval * frames).max(1));
                    b.tick();
                }
                assert_eq!(b.buildup(1), None);
                b.begin_buildup_for(1, 3);
                assert_eq!(b.initial_layers_at(1), None);
            }
        }
    }

    #[test]
    fn gate_access_binds_both_rule_durations_only_for_gates() {
        let mut sections = Sections::new();
        sections.insert("BuildingTypes".into(), vec![("0".into(), "BOOM".into())]);
        for enabled in [false, true] {
            sections.insert(
                "BOOM".into(),
                vec![
                    ("Gate".into(), if enabled { "yes" } else { "no" }.into()),
                    ("DeployTime".into(), ".044".into()),
                    ("GateCloseDelay".into(), ".2".into()),
                ],
            );
            let rules = Rules::new(&sections);
            let mut b = Battle::new(
                4,
                4,
                vec![Unit {
                    id: 1,
                    side: 0,
                    kind: KIND_BASE,
                    x: 0,
                    y: 0,
                    hp: 100,
                }],
                vec![false; 16],
            );
            assert!(b.reserve_structure(1, 3, 1));
            let site = rules.get("BOOM").unwrap();
            register_access(&mut b, 1, &rules, site);
            assert_eq!(b.gate_position(1), enabled.then_some((0, 39)));
            assert_eq!(rules.abilities(site.index).unwrap().gate_close_ticks, 180);
        }
    }
}
