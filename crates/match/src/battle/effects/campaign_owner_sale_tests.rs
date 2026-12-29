use std::collections::{BTreeMap, HashMap, HashSet};

use rera21_sim::battle::{CampaignEvent, KIND_BASE, KIND_INFANTRY, Unit, default_hp};

use super::Support;
use super::apply;
use super::{Battle, Rules};
use crate::mission::{Mission, Sections, WorldEffect};

fn sections(rows: &[(&str, &[(&str, &str)])]) -> Sections {
    let mut map = Sections::new();
    for (name, entries) in rows {
        map.insert(
            (*name).to_string(),
            entries
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        );
    }
    map
}

fn house_mission() -> Mission {
    let secs = sections(&[
        ("Basic", &[("Player", "Greece")]),
        ("Greece", &[("Country", "Greeks"), ("Allies", "Greece")]),
        ("Soviets", &[("Country", "Russians"), ("Allies", "Soviets")]),
        ("Cuba", &[("Country", "Cubans"), ("Allies", "Soviets")]),
        (
            "Houses",
            &[("0", "Greece"), ("1", "Soviets"), ("2", "Cuba")],
        ),
        ("Triggers", &[("trig", "Greece,<none>,n,0,1,1,1,0")]),
        ("Events", &[("trig", "1,13,0,99")]),
        ("Actions", &[("trig", "1,0,0,0,0,0,0,0,0")]),
    ]);
    let mut mission = Mission::new(&secs);
    mission.configure_world(None, &BTreeMap::new());
    mission
}

fn sell_rules() -> Rules {
    Rules::new(&sections(&[
        ("BuildingTypes", &[("0", "PROP")]),
        (
            "PROP",
            &[("Strength", "200"), ("Cost", "400"), ("Sight", "2")],
        ),
    ]))
}

fn unit(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
    Unit {
        id,
        side,
        x,
        y,
        hp: default_hp(kind),
        kind,
    }
}

#[test]
fn tags_skip_passengers_and_house_destruction_obeys_the_selected_class() {
    use rera21_sim::battle::{CombatVisualKind, KIND_TANK};
    let mut battle = Battle::new(
        10,
        5,
        vec![
            unit(1, 0, KIND_INFANTRY, 1, 1),
            unit(2, 0, KIND_TANK, 2, 1),
            unit(3, 0, KIND_BASE, 4, 1),
            unit(4, 0, KIND_TANK, 7, 1),
        ],
        vec![false; 50],
    );
    battle.set_campaign(true);
    assert!(battle.board(&[(1, 1)], 2, 2, 1));
    battle.clear_campaign_events();
    let mut mission = house_mission();
    for id in 1..=4 {
        mission.register_owner(id, "Greece");
    }
    let mut rules = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "LandingCraft")]),
        ("LandingCraft", &[("Naval", "yes"), ("SpeedType", "Hover")]),
    ]));
    let mut meta = HashMap::from([(
        4,
        super::UnitMeta {
            type_id: Some("LandingCraft".into()),
            ..Default::default()
        },
    )]);
    let targets =
        |kind| super::purge_targets(&battle, Some(&rules), &meta, &mission, "Greece", kind);
    assert_eq!(targets(119), [1, 2, 3, 4]);
    assert_eq!(targets(120), [3]);
    assert_eq!(targets(121), [2]);
    assert_eq!(targets(122), [4]);
    mission.push_effect_for_test(WorldEffect::Destroy(vec![1]));
    for kind in [120, 122] {
        mission.push_effect_for_test(WorldEffect::Purge {
            kind,
            owner: "Greece".into(),
        });
    }
    let mut next_id = 5;
    apply(
        &mut battle,
        Some(&mut rules),
        &mut meta,
        &mut next_id,
        &mut mission,
        &mut HashSet::new(),
        &mut Support::default(),
    );
    assert!(battle.is_carried(1));
    assert_eq!(
        battle.campaign_events(),
        &[
            CampaignEvent::Destroyed { id: 3, attacker: 0 },
            CampaignEvent::Destroyed { id: 4, attacker: 0 },
        ]
    );
    assert!(
        battle
            .combat_visuals()
            .iter()
            .any(|v| v.kind == CombatVisualKind::BuildingDeath)
    );
    assert!(
        battle
            .combat_visuals()
            .iter()
            .any(|v| v.kind == CombatVisualKind::VehicleDeath)
    );
}

#[test]
fn campaign_sale_uses_rules_for_owned_structures_only() {
    let mut b = Battle::new(
        8,
        8,
        vec![
            unit(1, 0, super::KIND_BUILDING, 1, 1),
            unit(2, 1, super::KIND_BUILDING, 5, 5),
        ],
        vec![false; 64],
    );
    b.set_campaign(true);
    b.set_economy(1000);
    let rules = Rules::new(&sections(&[
        ("General", &[("RefundPercent", "30%")]),
        ("BuildingTypes", &[("0", "POST")]),
        (
            "POST",
            &[("Strength", "200"), ("Cost", "700"), ("Unsellable", "yes")],
        ),
    ]));
    let mut meta = HashMap::new();
    for id in [1, 2] {
        meta.insert(
            id,
            super::UnitMeta {
                type_id: Some("POST".into()),
                max_hp: Some(200),
                sight: Some(2),
            },
        );
    }
    let mut mission = house_mission();
    super::finish_sale(
        &mut b,
        Some(&rules),
        &mut meta,
        &mut mission,
        &[2, 1, 1, 99],
    );
    assert_eq!(b.credits(), 1210);
    assert!(meta.is_empty());
}

#[test]
fn finish_sale_records_sold_once_skips_misses_and_forgets() {
    let mut battle = Battle::new(
        8,
        8,
        vec![
            unit(1, 0, KIND_BASE, 1, 1),
            unit(2, 1, KIND_BASE, 3, 1),
            unit(3, 1, KIND_INFANTRY, 5, 1),
        ],
        vec![false; 64],
    );
    battle.set_campaign(true);
    let mut rules = sell_rules();
    let mut meta = HashMap::new();
    meta.insert(
        1,
        super::UnitMeta {
            type_id: Some("PROP".into()),
            max_hp: Some(200),
            sight: Some(2),
        },
    );
    meta.insert(
        2,
        super::UnitMeta {
            type_id: Some("PROP".into()),
            max_hp: Some(200),
            sight: Some(2),
        },
    );
    let mut next_id = 10;
    let mut registered = HashSet::new();
    let mut mission = house_mission();
    mission.register_owner(1, "Greece");
    mission.register_owner(2, "Soviets");

    // Duplicate + missing + non-building ids; only real sells emit Sold.
    mission.push_effect_for_test(WorldEffect::Sell(vec![1, 99, 1, 3, 2]));
    assert!(!apply(
        &mut battle,
        Some(&mut rules),
        &mut meta,
        &mut next_id,
        &mut mission,
        &mut registered,
        &mut Support::default(),
    ));
    assert_eq!(
        battle.campaign_events(),
        &[CampaignEvent::Sold { id: 1 }, CampaignEvent::Sold { id: 2 },]
    );
    assert!(!meta.contains_key(&1));
    assert!(!meta.contains_key(&2));
    assert!(!battle.units().iter().any(|u| u.id == 1 && u.hp > 0));
    assert!(!battle.units().iter().any(|u| u.id == 2 && u.hp > 0));
    // Infantry left alone.
    assert!(battle.units().iter().any(|u| u.id == 3 && u.hp > 0));
}

#[test]
fn finish_transfer_owner_changed_only_on_known_house_flip() {
    let mut battle = Battle::new(
        8,
        8,
        vec![
            unit(1, 1, KIND_INFANTRY, 1, 1),
            unit(2, 1, KIND_INFANTRY, 2, 1),
            unit(3, 1, KIND_INFANTRY, 3, 1),
        ],
        vec![false; 64],
    );
    battle.set_campaign(true);
    let mut rules = sell_rules();
    let mut meta = HashMap::new();
    let mut next_id = 10;
    let mut registered = HashSet::new();
    let mut mission = house_mission();
    // 1: Soviets → Greece (emit). 2: already Greece (no). 3: unregistered (no).
    mission.register_owner(1, "Soviets");
    mission.register_owner(2, "Greece");

    mission.push_effect_for_test(WorldEffect::Transfer {
        ids: vec![1, 2, 3],
        owner: "Greece".into(),
        side: 0,
    });
    assert!(!apply(
        &mut battle,
        Some(&mut rules),
        &mut meta,
        &mut next_id,
        &mut mission,
        &mut registered,
        &mut Support::default(),
    ));
    assert_eq!(
        battle.campaign_events(),
        &[CampaignEvent::OwnerChanged { id: 1 }]
    );
    assert!(mission.owns(1, "Greece"));
    assert!(mission.owns(2, "Greece"));
    assert!(mission.owns(3, "Greece"));
    assert!(registered.contains(&1));
    assert!(registered.contains(&2));
    assert!(registered.contains(&3));
    assert_eq!(battle.units()[0].side, 0);
    assert_eq!(battle.units()[1].side, 0);
    assert_eq!(battle.units()[2].side, 0);
}

#[test]
fn finish_transfer_same_side_different_house_and_empty_owner() {
    let mut battle = Battle::new(
        8,
        8,
        vec![
            unit(1, 1, KIND_INFANTRY, 1, 1),
            unit(2, 1, KIND_INFANTRY, 2, 1),
        ],
        vec![false; 64],
    );
    battle.set_campaign(true);
    let mut rules = sell_rules();
    let mut meta = HashMap::new();
    let mut next_id = 10;
    let mut registered = HashSet::new();
    let mut mission = house_mission();
    mission.register_owner(1, "Soviets");
    mission.register_owner(2, "Soviets");

    // Same side, different House must still raise OwnerChanged.
    mission.push_effect_for_test(WorldEffect::Transfer {
        ids: vec![1],
        owner: "Cuba".into(),
        side: 1,
    });
    assert!(!apply(
        &mut battle,
        Some(&mut rules),
        &mut meta,
        &mut next_id,
        &mut mission,
        &mut registered,
        &mut Support::default(),
    ));
    assert_eq!(
        battle.campaign_events(),
        &[CampaignEvent::OwnerChanged { id: 1 }]
    );
    assert!(mission.owns(1, "Cuba"));
    assert_eq!(battle.units()[0].side, 1);

    battle.clear_campaign_events();
    // Empty owner: side may change, but no house event / register.
    mission.push_effect_for_test(WorldEffect::Transfer {
        ids: vec![2],
        owner: String::new(),
        side: 0,
    });
    assert!(!apply(
        &mut battle,
        Some(&mut rules),
        &mut meta,
        &mut next_id,
        &mut mission,
        &mut registered,
        &mut Support::default(),
    ));
    assert!(battle.campaign_events().is_empty());
    assert!(mission.owns(2, "Soviets"));
    assert_eq!(battle.units()[1].side, 0);
}

#[test]
fn non_campaign_finish_sale_and_transfer_stay_silent() {
    let mut battle = Battle::new(
        8,
        8,
        vec![unit(1, 0, KIND_BASE, 1, 1), unit(2, 1, KIND_INFANTRY, 2, 1)],
        vec![false; 64],
    );
    // campaign off — record_campaign_event is a no-op.
    let mut rules = sell_rules();
    let mut meta = HashMap::new();
    meta.insert(
        1,
        super::UnitMeta {
            type_id: Some("PROP".into()),
            max_hp: Some(200),
            sight: Some(2),
        },
    );
    let mut next_id = 10;
    let mut registered = HashSet::new();
    let mut mission = house_mission();
    mission.register_owner(1, "Greece");
    mission.register_owner(2, "Soviets");

    mission.push_effect_for_test(WorldEffect::Sell(vec![1]));
    mission.push_effect_for_test(WorldEffect::Transfer {
        ids: vec![2],
        owner: "Greece".into(),
        side: 0,
    });
    let _ = apply(
        &mut battle,
        Some(&mut rules),
        &mut meta,
        &mut next_id,
        &mut mission,
        &mut registered,
        &mut Support::default(),
    );
    // scenario_sell / scenario_transfer no-op off campaign → no Sold / OwnerChanged.
    assert!(battle.campaign_events().is_empty());
}

#[test]
fn house_attack_cannot_steal_an_order_from_another_controller() {
    let mut mission = house_mission();
    let mut battle = Battle::new(4, 4, vec![unit(1, 0, KIND_INFANTRY, 1, 1)], vec![false; 16]);
    battle.set_campaign(true);
    mission.register_owner(1, "Greece");
    mission.seed_battle_houses(&mut battle);
    assert_eq!(super::hunt_targets(&battle, &mission, "Greece"), [1]);
    battle.assign_mission_house(1, mission.house_slot("Soviets").unwrap());
    assert!(super::hunt_targets(&battle, &mission, "Greece").is_empty());
    assert_eq!(super::hunt_targets(&battle, &mission, "Soviets"), [1]);
    assert!(mission.owns(1, "Greece"));
    battle.assign_mission_house(1, mission.house_slot("Greece").unwrap());
    assert_eq!(super::hunt_targets(&battle, &mission, "Greece"), [1]);
}
