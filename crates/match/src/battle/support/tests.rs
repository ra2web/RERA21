use super::*;
use rera21_sim::battle::{SIDE_ENEMY, Unit};
use std::collections::BTreeMap;

fn meta_entry(id: u32, type_id: &str) -> (u32, UnitMeta) {
    (
        id,
        UnitMeta {
            type_id: Some(type_id.to_string()),
            max_hp: None,
            sight: None,
        },
    )
}

fn insert_meta(map: &mut HashMap<u32, UnitMeta>, id: u32, type_id: &str) {
    let (k, v) = meta_entry(id, type_id);
    map.insert(k, v);
}

fn open_battle(units: Vec<Unit>) -> Battle {
    let w = 12;
    let h = 12;
    let blocked = vec![false; (w * h) as usize];
    let mut battle = Battle::new(w, h, units, blocked);
    battle.set_campaign(true);
    battle.set_economy(1000);
    battle
}

fn reconnaissance_rules() -> Sections {
    let mut sections = Sections::new();
    let mut section = |name: &str, entries: &[(&str, &str)]| {
        sections.insert(
            name.into(),
            entries.iter().map(|&(k, v)| (k.into(), v.into())).collect(),
        );
    };
    section("SuperWeaponTypes", &[("0", "Overflight"), ("1", "Eye")]);
    section("Overflight", &[("Type", "SpyPlane")]);
    section("Eye", &[("Type", "PsychicReveal")]);
    section("General", &[("FlightLevel", "1500"), ("CameraRange", "1")]);
    section("AudioVisual", &[("SpyPlaneCameraFrames", "4")]);
    section("CombatDamage", &[("PsychicRevealRadius", "3")]);
    section("AircraftTypes", &[("0", "SPYP")]);
    section(
        "SPYP",
        &[
            ("Speed", "15"),
            ("Sight", "0"),
            ("Strength", "600"),
            ("FlyBy", "yes"),
            ("Primary", "Photograph"),
            ("ROT", "2"),
        ],
    );
    section("Photograph", &[("Damage", "6"), ("Range", "20")]);
    sections
}

#[test]
fn reconnaissance_is_granted_by_type_and_never_shares_hostile_scans() {
    use super::super::{ScreenSight, VisionState, apply_scan, vision::VisionBank};
    let sections = reconnaissance_rules();
    let rules = Rules::new(&sections);
    let mut support = Support::new(Some(&sections), 0);
    assert!(support.allows_unexplored("eYe") && support.allows_unexplored("OVERFLIGHT"));
    assert!(!support.allows_unexplored("unknown"));
    let mut b = open_battle(Vec::new());
    let mut world = VisionState::new(12, 12);
    let mut screen = ScreenSight::new(12, 12, false);
    let mut bank = VisionBank::new(12, 12);
    bank.ensure(SIDE_ENEMY);
    bank.ensure(SIDE_PLAYER);
    let mut meta = HashMap::new();
    let mut next = 1;
    for side in [SIDE_ENEMY, SIDE_PLAYER] {
        assert!(support.force_activate(
            side,
            "Eye",
            6,
            6,
            &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next)
        ));
        if side == SIDE_ENEMY {
            assert!(support.powers.views().is_none());
        }
        support.tick(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
        let scans = support.drain_sight().collect::<Vec<_>>();
        assert_eq!(
            scans,
            [Scan {
                side,
                x: 6,
                y: 6,
                radius: 3,
                height: 0
            }]
        );
        assert_eq!(support.drain_sight().count(), 0);
        apply_scan(
            &b,
            scans[0],
            Default::default(),
            &mut world,
            Some(&mut screen),
            Some(&mut bank),
        );
        assert!(bank.get(side).unwrap().is_explored(6, 6));
        assert_eq!(world.is_explored(6, 6), side == SIDE_PLAYER);
        assert_eq!(screen.plane.is_explored(6, 6), side == SIDE_PLAYER);
        assert_eq!(
            bank.get(SIDE_PLAYER).unwrap().is_explored(6, 6),
            side == SIDE_PLAYER
        );
        assert_eq!(b.combat_visuals().len(), usize::from(side == SIDE_PLAYER));
        assert!(!world.is_explored(11, 6));
    }
}

#[test]
fn spy_plane_camera_uses_the_weapon_and_aircraft_clock_then_leaves_alive() {
    use rera21_sim::battle::{CombatVisualKind, PowerPhase};
    let sections = reconnaissance_rules();
    let rules = Rules::new(&sections);
    let mut support = Support::new(Some(&sections), 0);
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            kind: KIND_BASE,
            hp: 1000,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 11,
            y: 11,
            kind: KIND_BASE,
            hp: 1000,
        },
    ]);
    let mut meta = HashMap::new();
    let mut next = 3;
    assert!(support.force_activate(
        0,
        "Overflight",
        5,
        9,
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next)
    ));
    assert_eq!(b.sortie_home(3), Some(3));
    assert_eq!(meta.get(&3).unwrap().sight, Some(0));
    let mut exposures = 0;
    let mut outbound = 0;
    for _ in 0..300 {
        b.tick();
        support.tick(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
        let camera = b
            .combat_visuals()
            .iter()
            .filter(|e| matches!(e.kind, CombatVisualKind::Power(PowerPhase::SpyCamera)))
            .count();
        let scans = support.drain_sight().collect::<Vec<_>>();
        assert!(scans.len() <= 1 && camera <= scans.len());
        if let Some(scan) = scans.first() {
            assert_eq!(scan.side, SIDE_PLAYER);
            assert_eq!(scan.radius, 6);
            assert!(scan.height > 0);
            if camera == 1 {
                assert_eq!(outbound, 0);
                assert_eq!(b.tick_count(), 1 + exposures * 4);
                exposures += 1;
            } else {
                assert!(exposures > 0);
                assert_eq!(b.tick_count(), 2 + (exposures - 1) * 4 + outbound * 3);
                outbound += 1;
            }
        }
        if support.powers.views().is_none() {
            break;
        }
    }
    assert!(exposures > 1 && outbound > 1);
    assert!(support.powers.views().is_none());
    assert!(!meta.contains_key(&3));
    assert!(b.airlift_position(3, None).is_none());
    assert_eq!(b.units().iter().filter(|u| u.hp > 0).count(), 2);
}

fn para_sections(recharge: &str, is_powered: &str) -> Sections {
    let mut sections: Sections = BTreeMap::new();
    sections.insert(
        "SuperWeaponTypes".into(),
        vec![("0".into(), "ParaDrop".into())],
    );
    sections.insert(
        "ParaDrop".into(),
        vec![
            ("Type".into(), "ParaDrop".into()),
            ("RechargeTime".into(), recharge.into()),
            ("SidebarImage".into(), "PARAICON".into()),
            ("IsPowered".into(), is_powered.into()),
        ],
    );
    sections.insert(
        "BuildingTypes".into(),
        vec![("0".into(), "GAPAD".into()), ("1".into(), "NAPAD".into())],
    );
    sections.insert(
        "GAPAD".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("SuperWeapon".into(), "ParaDrop".into()),
        ],
    );
    sections.insert(
        "NAPAD".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("SuperWeapon2".into(), "ParaDrop".into()),
        ],
    );
    sections.insert("InfantryTypes".into(), vec![("0".into(), "E1".into())]);
    sections.insert("E1".into(), vec![("Strength".into(), "125".into())]);
    sections.insert(
        "General".into(),
        vec![
            ("AllyParaDropInf".into(), "E1".into()),
            ("AllyParaDropNum".into(), "2".into()),
            ("SovParaDropInf".into(), "E1".into()),
            ("SovParaDropNum".into(), "1".into()),
            ("YuriParaDropInf".into(), "E1".into()),
            ("YuriParaDropNum".into(), "1".into()),
            ("AmerParaDropInf".into(), "E1".into()),
            ("AmerParaDropNum".into(), "3".into()),
        ],
    );
    sections
}

fn player_pad(id: u32) -> Unit {
    Unit {
        id,
        side: SIDE_PLAYER,
        x: 1,
        y: 1,
        hp: 800,
        kind: KIND_BASE,
    }
}

fn foe(id: u32) -> Unit {
    Unit {
        id,
        side: SIDE_ENEMY,
        x: 10,
        y: 10,
        hp: 100,
        kind: 0,
    }
}

#[test]
fn paradrop_uses_the_grantees_country_and_does_not_fire_after_pad_loss() {
    let mut sections = para_sections("0", "no");
    sections.insert(
        "Countries".into(),
        vec![("0".into(), "Home".into()), ("1".into(), "Away".into())],
    );
    sections.insert("Home".into(), vec![("Side".into(), "GDI".into())]);
    sections.insert("Away".into(), vec![("Side".into(), "Nod".into())]);
    sections.insert("AircraftTypes".into(), vec![("0".into(), "PDPLANE".into())]);
    sections.insert(
        "PDPLANE".into(),
        vec![
            ("Strength".into(), "200".into()),
            ("Speed".into(), "12".into()),
        ],
    );
    let rules = Rules::new(&sections);
    let mut support = Support::new(Some(&sections), 0);
    let req = super::super::StartRequest {
        skirmish_countries: vec![(SIDE_PLAYER, "Home".into()), (SIDE_ENEMY, "Away".into())],
        ..Default::default()
    };
    support.configure_airspace(&req, Some(&rules));
    assert_eq!(support.squad_faction[&SIDE_PLAYER], 0);
    assert_eq!(support.squad_faction[&SIDE_ENEMY], 1);
    let mut b = open_battle(vec![player_pad(1), foe(2)]);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut next_id = 10;
    support.sync(&b, &meta, true);
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert!(support.view().unwrap()[0].ready);
    meta.clear();
    assert!(!support.activate(
        "ParaDrop",
        5,
        5,
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id)
    ));
    assert!(support.view().unwrap()[0].ready);
    assert!(support.gift_by_index(SIDE_ENEMY, 0, true));
    support.sync(&b, &meta, true);
    assert!(support.activate_for(
        SIDE_ENEMY,
        "ParaDrop",
        5,
        5,
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id)
    ));
    assert!(!support.activate_for(
        SIDE_ENEMY,
        "ParaDrop",
        5,
        5,
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id)
    ));
    assert_eq!(next_id, 11);
}

#[test]
fn zero_sight_contributes_no_explored_cells_and_keeps_the_body() {
    let mut session = super::super::BattleSession::new();
    session.battle = Some(open_battle(vec![player_pad(1), foe(2)]));
    session.vision = Some(super::super::VisionState::new(12, 12));
    insert_meta(&mut session.unit_meta, 1, "GAPAD");
    session.unit_meta.get_mut(&1).unwrap().sight = Some(0);
    session.refresh_session_vision();
    assert!(session.sight_scratch.is_empty());
    let b = session.battle.as_ref().unwrap();
    assert!(super::super::unit_visible(
        &b.units()[0],
        session.vision.as_ref(),
        b
    ));
    session.unit_meta.get_mut(&1).unwrap().sight = Some(1);
    session.refresh_session_vision();
    assert_eq!(session.sight_scratch.len(), 1);
}

#[test]
fn high_index_support_and_large_squad_keep_rule_identity() {
    let mut sections = para_sections("1", "no");
    for i in 1..=129 {
        let id = format!("S{i}");
        sections
            .get_mut("SuperWeaponTypes")
            .unwrap()
            .push((i.to_string(), id.clone()));
        sections.insert(id, vec![("Type".into(), "IronCurtain".into())]);
    }
    sections
        .get_mut("GAPAD")
        .unwrap()
        .push(("SuperWeapon2".into(), "S129".into()));
    sections.insert(
        "General".into(),
        vec![
            ("AllyParaDropInf".into(), "E1,E1".into()),
            ("AllyParaDropNum".into(), "10000000,2".into()),
        ],
    );
    let battle = open_battle(vec![player_pad(1), foe(2)]);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    let rules = Rules::new(&sections);
    let squad = rules
        .general
        .paradrop
        .squad_for_faction(support.squad_faction[&SIDE_PLAYER]);
    assert_eq!(squad.len(), 2);
    assert_eq!(squad[0].count, 10_000_000);
    assert_eq!(squad[1].count, 2);
    assert!(support.gift_by_index(SIDE_PLAYER, 100, true));
    for _ in 0..2 {
        support.sync(&battle, &meta, true);
        assert!(support.owned.contains_key(&(SIDE_PLAYER.into(), 100)));
        assert!(support.owned.contains_key(&(SIDE_PLAYER.into(), 129)));
        assert_eq!(support.owned.len(), 3);
    }
}

#[test]
fn loss_removes_owned_support() {
    let sections = para_sections("1", "no");
    let units = vec![player_pad(1), foe(2)];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    let view = support.view().expect("granted");
    assert_eq!(view.len(), 1);
    assert_eq!(view[0].key, "ParaDrop");
    assert_eq!(view[0].total, 900);
    assert!(!view[0].ready);

    b.scenario_destroy(&[1]);
    support.sync(&b, &meta, true);
    assert!(support.view().is_none(), "destroyed pad withdraws power");
}

#[test]
fn sabotage_restarts_only_the_affected_house_and_keeps_the_grant() {
    let sections = para_sections("2", "no");
    let mut support = Support::new(Some(&sections), 0);
    let b = open_battle(vec![player_pad(1), foe(9)]);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    support.sync(&b, &meta, true);
    let idx = support.owned.keys().next().unwrap().1;
    let id = *support.by_rule.iter().find(|(_, i)| **i == idx).unwrap().0;
    let charge = support.owned.get_mut(&(SIDE_PLAYER.into(), idx)).unwrap();
    charge.remaining = 0;
    charge.ready = true;
    support.sabotage(SIDE_ENEMY, id);
    assert!(support.view().unwrap()[0].ready);
    support.sabotage(SIDE_PLAYER, id);
    let view = support.view().unwrap();
    assert!(!view[0].ready);
    assert_eq!(view[0].remaining, 1800);
}

#[test]
fn regrant_after_loss_restarts_full_charge() {
    let sections = para_sections("2", "no");
    let units = vec![player_pad(1), foe(9)];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    let mut next_id = 10;
    let rules = Rules::new(&sections);
    // Burn a few charge ticks so remaining is below total.
    for _ in 0..3 {
        support.tick(&mut LiveBattle::new(
            &mut b,
            &rules,
            &mut meta,
            &mut next_id,
        ));
    }
    let mid = support.view().unwrap()[0].remaining;
    assert!(mid < 1800 && mid > 0);

    b.scenario_destroy(&[1]);
    support.sync(&b, &meta, true);
    assert!(support.view().is_none());

    // reinforce requires id > max living (foe=9); id3 is rejected.
    assert!(b.reinforce(Unit {
        id: 10,
        side: SIDE_PLAYER,
        x: 2,
        y: 2,
        hp: 800,
        kind: KIND_BASE,
    }));
    insert_meta(&mut meta, 10, "NAPAD");
    support.sync(&b, &meta, true);
    let view = support.view().expect("re-granted");
    assert_eq!(view.len(), 1);
    assert_eq!(view[0].remaining, 1800, "fresh grant resets full charge");
    assert!(!view[0].ready);
    assert!(!view[0].paused);
}

#[test]
fn power_outage_pauses_and_restore_resumes() {
    let sections = para_sections("1", "yes");
    let units = vec![player_pad(1), foe(2)];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    let rules = Rules::new(&sections);
    let mut next_id = 10;
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    let before = support.view().unwrap()[0].remaining;
    assert_eq!(before, 899);

    support.sync(&b, &meta, false);
    let paused = support.view().unwrap();
    assert!(paused[0].paused);
    assert!(!paused[0].ready);
    assert_eq!(paused[0].remaining, 899);

    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert_eq!(
        support.view().unwrap()[0].remaining,
        899,
        "paused charge must not advance"
    );

    support.sync(&b, &meta, true);
    let resumed = support.view().unwrap();
    assert!(!resumed[0].paused);
    assert_eq!(resumed[0].remaining, 899);

    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert_eq!(support.view().unwrap()[0].remaining, 898);
}

/// Remaining charge of the only weapon of the player and whether it is on hold.
fn held(support: &Support) -> (u32, bool) {
    let view = support.view().unwrap();
    (view[0].remaining, view[0].paused)
}

#[test]
fn a_weapon_granted_during_a_shortage_waits_for_the_grid() {
    for is_powered in ["yes", "no"] {
        let sections = para_sections("1", is_powered);
        let rules = Rules::new(&sections);
        let mut b = open_battle(vec![player_pad(1), foe(2)]);
        let mut meta = HashMap::new();
        insert_meta(&mut meta, 1, "GAPAD");
        let mut support = Support::new(Some(&sections), 0);
        let mut step = |support: &mut Support, powered| {
            support.sync(&b, &meta, powered);
            support.tick(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut 10));
            held(support)
        };
        for _ in 0..3 {
            assert_eq!(step(&mut support, false), (900, true), "{is_powered}");
        }
        assert_eq!(step(&mut support, true), (899, false), "{is_powered}");
        // A later shortage only holds the weapon that needs power.
        let later = step(&mut support, false);
        assert_eq!(
            later,
            if is_powered == "yes" {
                (899, true)
            } else {
                (898, false)
            }
        );
    }
}

#[test]
fn the_grid_never_holds_a_weapon_from_a_trigger_or_crate() {
    for is_powered in ["yes", "no"] {
        for (one_time, remaining) in [(false, 900), (true, 0)] {
            let sections = para_sections("1", is_powered);
            let b = open_battle(vec![foe(2)]);
            let mut support = Support::new(Some(&sections), 0);
            assert!(support.gift_by_index(SIDE_PLAYER, 0, one_time));
            support.sync(&b, &HashMap::new(), false);
            assert_eq!(held(&support), (remaining, false));
        }
    }
}

#[test]
fn shortage_applies_to_each_new_grant_but_not_to_a_second_building() {
    let sections = para_sections("1", "no");
    let rules = Rules::new(&sections);
    let mut meta = HashMap::new();
    for (id, name) in [(1, "GAPAD"), (2, "NAPAD"), (3, "GAPAD")] {
        insert_meta(&mut meta, id, name);
    }
    let mut support = Support::new(Some(&sections), 0);
    let pad = |id, x, side| Unit {
        x,
        side,
        ..player_pad(id)
    };
    let mut step = |support: &mut Support, units: &[Unit], powered| {
        let mut b = open_battle(units.to_vec());
        support.sync(&b, &meta, powered);
        support.tick(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut 10));
        support
            .view()
            .map(|view| (view[0].remaining, view[0].paused))
    };
    let first = pad(1, 1, SIDE_PLAYER);
    let second = pad(2, 5, SIDE_PLAYER);
    let running = step(&mut support, &[first], true);
    assert_eq!(running, Some((899, false)));
    // A second building of the kind joins the charge that already runs.
    assert_eq!(
        step(&mut support, &[first, second], false),
        Some((898, false))
    );
    assert_eq!(step(&mut support, &[second], false), Some((897, false)));
    // The house loses the last one and builds another during the shortage.
    assert_eq!(step(&mut support, &[foe(9)], false), None);
    let rebuilt = pad(3, 1, SIDE_PLAYER);
    assert_eq!(step(&mut support, &[rebuilt], false), Some((900, true)));
    assert_eq!(step(&mut support, &[rebuilt], true), Some((899, false)));
    // A captured building starts over for its new owner.
    let captured = Unit {
        side: SIDE_ENEMY,
        ..rebuilt
    };
    assert_eq!(step(&mut support, &[captured], false), None);
    let charge = &support.owned[&(SIDE_ENEMY.into(), 0)];
    assert_eq!((charge.remaining, charge.paused), (899, false));
}

#[test]
fn duplicate_buildings_merge_same_key() {
    let sections = para_sections("1", "no");
    let units = vec![
        player_pad(1),
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 3,
            hp: 800,
            kind: KIND_BASE,
        },
        foe(9),
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    insert_meta(&mut meta, 2, "NAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    assert_eq!(support.view().unwrap().len(), 1);

    b.scenario_destroy(&[1]);
    support.sync(&b, &meta, true);
    assert_eq!(
        support.view().unwrap().len(),
        1,
        "second grant keeps ownership"
    );
}

#[test]
fn zero_recharge_ready_after_one_tick() {
    let sections = para_sections("0", "no");
    let units = vec![player_pad(1), foe(2)];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    assert!(!support.view().unwrap()[0].ready);
    let rules = Rules::new(&sections);
    let mut next_id = 10;
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    let view = support.view().unwrap();
    assert!(view[0].ready);
    assert_eq!(view[0].remaining, 0);
    assert_eq!(view[0].icon, "PARAICON");
}

#[test]
fn activate_rejects_unready_without_reset() {
    let sections = para_sections("1", "no");
    let units = vec![player_pad(1), foe(2)];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    let rules = Rules::new(&sections);
    let mut next_id = 10;
    assert!(!support.activate(
        "ParaDrop",
        4,
        4,
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id)
    ));
    assert_eq!(support.view().unwrap()[0].remaining, 900);
}

#[test]
fn no_hardcoded_grant_without_building_field() {
    let mut sections = para_sections("1", "no");
    // Strip SuperWeapon from GAPAD — ownership must not appear.
    sections.insert("GAPAD".into(), vec![("Strength".into(), "1000".into())]);
    let units = vec![player_pad(1), foe(2)];
    let b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    assert!(support.view().is_none());
}

/// Non-paradrop filler occupies rules index 0; ParaDrop is index 1.
fn staggered_para_sections(recharge: &str) -> Sections {
    let mut sections = para_sections(recharge, "no");
    sections.insert(
        "SuperWeaponTypes".into(),
        vec![
            ("0".into(), "NukeDummy".into()),
            ("1".into(), "ParaDrop".into()),
        ],
    );
    sections.insert(
        "NukeDummy".into(),
        vec![
            ("Type".into(), "MultiMissile".into()),
            ("RechargeTime".into(), "5".into()),
        ],
    );
    sections
}

#[test]
fn shroud_targeting_uses_the_power_type() {
    let sections = staggered_para_sections("10");
    let support = Support::new(Some(&sections), 0);
    assert!(support.allows_unexplored("nukedummy"));
    assert!(!support.allows_unexplored("ParaDrop"));
}

#[test]
fn charge_percent_override_reset_and_invalid_inputs() {
    let sections = staggered_para_sections("10");
    let units = vec![player_pad(1), foe(2)];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    let rules = Rules::new(&sections);
    let mut next_id = 10;

    // 132 before ready: overlay full total; remaining unchanged until regrant/reset use.
    support.apply_charge_action(132, 1, 4500, SIDE_PLAYER);
    assert_eq!(support.view().unwrap()[0].total, 4500);
    assert_eq!(support.view().unwrap()[0].remaining, 9000);

    // 133 restores rules minutes→ticks; remaining stays.
    support.apply_charge_action(133, 1, 0, SIDE_PLAYER);
    assert_eq!(support.view().unwrap()[0].total, 9000);
    assert_eq!(support.view().unwrap()[0].remaining, 9000);

    // Re-apply overlay then 129 at 90% → remaining 901 (baseline fixed-point).
    support.apply_charge_action(132, 1, 9000, SIDE_PLAYER);
    support.apply_charge_action(129, 1, 90, SIDE_PLAYER);
    assert_eq!(support.view().unwrap()[0].remaining, 901);

    // Invalid percent / unknown index / wrong side leave state alone.
    support.apply_charge_action(129, 1, 101, SIDE_PLAYER);
    support.apply_charge_action(129, 1, -1, SIDE_PLAYER);
    support.apply_charge_action(129, 99, 50, SIDE_PLAYER);
    support.apply_charge_action(129, 1, 50, SIDE_ENEMY);
    assert_eq!(support.view().unwrap()[0].remaining, 901);

    // 100% leaves 1 tick; one advance reaches ready.
    support.apply_charge_action(129, 1, 100, SIDE_PLAYER);
    assert_eq!(support.view().unwrap()[0].remaining, 1);
    assert!(!support.view().unwrap()[0].ready);
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert!(support.view().unwrap()[0].ready);
    assert_eq!(support.view().unwrap()[0].remaining, 0);

    // Sticky ready: later 90% keeps ready once earned.
    support.apply_charge_action(129, 1, 90, SIDE_PLAYER);
    assert_eq!(support.view().unwrap()[0].remaining, 901);
    assert!(support.view().unwrap()[0].ready);
}

#[test]
fn a_mission_house_without_power_holds_its_own_charge_only() {
    let sections = para_sections("1", "yes");
    let mut pads = vec![player_pad(1), foe(2)];
    pads[0].side = SIDE_ENEMY;
    let mut b = open_battle(pads);
    b.set_campaign(true);
    b.configure_mission_houses(Some(0), []);
    b.assign_mission_house(1, 5);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    insert_meta(&mut meta, 3, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    let rules = Rules::new(&sections);
    let mut next_id = 10;
    let mut state = |b: &mut Battle, balance: i32| {
        b.begin_house_grid();
        b.add_house_power(5, balance);
        // Another house of the same side has power to spare.
        b.add_house_power(6, 500);
        support.sync_grid(b, &meta, |_| true);
        support.tick(&mut LiveBattle::new(b, &rules, &mut meta, &mut next_id));
        let charge = &support.owned[&((SIDE_ENEMY, Some(5)).into(), 0)];
        (charge.house, charge.paused, charge.remaining)
    };
    assert_eq!(state(&mut b, 0), (Some(5), false, 899));
    assert_eq!(state(&mut b, -1), (Some(5), true, 899));
    assert_eq!(state(&mut b, -1), (Some(5), true, 899));
    assert_eq!(state(&mut b, 100), (Some(5), false, 898));
    // A new host for a different house starts an independent countdown.
    assert!(b.reinforce(Unit {
        side: SIDE_ENEMY,
        x: 9,
        ..player_pad(3)
    }));
    b.assign_mission_house(3, 6);
    assert_eq!(state(&mut b, 100), (Some(5), false, 897));
    assert_eq!(state(&mut b, -1), (Some(5), true, 897));
    assert_eq!(
        support.owned[&((SIDE_ENEMY, Some(6)).into(), 0)].remaining,
        898
    );
}

#[test]
fn charge_129_restarts_timer_while_power_held() {
    let sections = para_sections("1", "yes");
    let units = vec![player_pad(1), foe(2)];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    let rules = Rules::new(&sections);
    let mut next_id = 10;

    support.sync(&b, &meta, false);
    assert!(support.view().unwrap()[0].paused);
    let before = support.view().unwrap()[0].remaining;
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert_eq!(support.view().unwrap()[0].remaining, before);

    // 129 restarts the raw countdown while still held.
    support.apply_charge_action(129, 0, 90, SIDE_PLAYER);
    let held = support.view().unwrap()[0].remaining;
    assert!(support.view().unwrap()[0].paused);
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert_eq!(support.view().unwrap()[0].remaining, held - 1);
}

#[test]
fn a_housing_reads_the_countdown_before_it_advances() {
    let mut sections = para_sections("1", "yes");
    sections
        .get_mut("GAPAD")
        .unwrap()
        .push(("ChargedAnimTime".into(), ".5".into()));
    let mut b = open_battle(vec![player_pad(1), foe(2)]);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    insert_meta(&mut meta, 3, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    // The countdown did not exist yet when the scenario placed the building.
    assert_eq!(support.housing(1, 5), Some((false, Some(5))));
    let rules = Rules::new(&sections);
    let mut next_id = 10;
    for _ in 0..450 {
        support.tick(&mut LiveBattle::new(
            &mut b,
            &rules,
            &mut meta,
            &mut next_id,
        ));
    }
    assert_eq!(support.view().unwrap()[0].remaining, 450);
    assert!(!support.housing(1, 0).unwrap().0);
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert!(support.housing(1, 0).unwrap().0);
    // A second building joins a running countdown and has nothing to close.
    let mut grown = open_battle(vec![player_pad(1), foe(2), player_pad(3)]);
    support.sync(&grown, &meta, true);
    assert_eq!(support.housing(3, 0), Some((false, None)));
    support.tick(&mut LiveBattle::new(
        &mut grown,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert_eq!(support.housing(3, 0), Some((true, Some(0))));
}

#[test]
fn override_applies_on_fresh_grant() {
    let sections = staggered_para_sections("2");
    let units = vec![player_pad(1), foe(9)];
    let b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    let mut support = Support::new(Some(&sections), 0);

    // 132 with no grant yet: store overlay only.
    support.apply_charge_action(132, 1, 4500, SIDE_PLAYER);
    assert!(support.view().is_none());

    support.sync(&b, &meta, true);
    assert_eq!(support.view().unwrap()[0].remaining, 4500);
    assert_eq!(support.view().unwrap()[0].total, 4500);
}

#[test]
fn team_charge_has_a_precise_boundary_and_does_not_consume_another_source() {
    let mut sections = iron_sections();
    let fields = sections.get_mut("IronCurtainSpecial").unwrap();
    fields[0].1 = "ChronoSphere".into();
    fields[1].1 = "4".into();
    sections.insert(
        "General".into(),
        vec![("AIMinorSuperReadyPercent".into(), ".7".into())],
    );
    let mut support = Support::new(Some(&sections), 0);
    assert!(support.gift_by_index(0, 0, true));
    assert!(support.gift_by_index(4, 0, false));
    let source = Some((0, 3, 4, 0.into()));
    support.pending_chrono = source;
    support.owned.get_mut(&(4.into(), 0)).unwrap().remaining = 1081;
    assert!(!support.team_super_gate(4, false).nearly);
    support.owned.get_mut(&(4.into(), 0)).unwrap().remaining = 1080;
    assert!(support.team_super_gate(4, false).nearly);
    assert!(support.gift_by_index(4, 0, true));
    assert_eq!(
        support.team_chronoshift(4, 1, 1, 9, 9),
        TeamSuperStep::Fired
    );
    assert_eq!(support.pending_chrono, source);
    assert!(support.team_super_gate(0, false).ready);
}

fn iron_sections() -> Sections {
    let mut sections: Sections = BTreeMap::new();
    sections.insert(
        "SuperWeaponTypes".into(),
        vec![("0".into(), "IronCurtainSpecial".into())],
    );
    sections.insert(
        "IronCurtainSpecial".into(),
        vec![
            ("Type".into(), "IronCurtain".into()),
            ("RechargeTime".into(), "0".into()),
            ("SidebarImage".into(), "IRONICON".into()),
            ("IsPowered".into(), "no".into()),
        ],
    );
    sections.insert("BuildingTypes".into(), vec![("0".into(), "NATS".into())]);
    sections.insert(
        "NATS".into(),
        vec![
            ("Strength".into(), "1000".into()),
            ("SuperWeapon".into(), "IronCurtainSpecial".into()),
        ],
    );
    sections.insert(
        "CombatDamage".into(),
        vec![("IronCurtainDuration".into(), "30".into())],
    );
    sections.insert("VehicleTypes".into(), vec![("0".into(), "HTNK".into())]);
    sections.insert(
        "HTNK".into(),
        vec![
            ("Strength".into(), "300".into()),
            ("Organic".into(), "no".into()),
        ],
    );
    sections
}

#[test]
fn enemy_grant_ready_keys_and_iron_activate_for() {
    let sections = iron_sections();
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_ENEMY,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 5,
            y: 5,
            hp: 300,
            kind: 1,
        },
        foe(9),
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "NATS");
    insert_meta(&mut meta, 2, "HTNK");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    // Player HUD empty; enemy owns the iron curtain.
    assert!(support.view().is_none());
    let rules = Rules::new(&sections);
    let mut next_id = 20;
    // Zero recharge → ready after one tick.
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    let mut keys = Vec::new();
    support.ready_keys(SIDE_ENEMY, &mut keys);
    assert_eq!(keys, vec!["IronCurtainSpecial".to_string()]);
    assert!(support.activate_for(
        SIDE_ENEMY,
        "IronCurtainSpecial",
        5,
        5,
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
    ));
    // Effect runs same tick drive.
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert!(
        matches!(b.curtain_tint(2), Some((false, _))),
        "tank under iron curtain should be shielded"
    );
    assert!(
        b.status_invulnerable(2),
        "iron curtain must arm sim invuln so projectiles skip"
    );
    assert_eq!(
        b.power_damage(2, 50, 0, SIDE_ENEMY, true),
        0,
        "shielded tank blocks power_damage"
    );
}

#[test]
fn charge_132_133_house_isolated() {
    let sections = staggered_para_sections("10");
    let units = vec![
        player_pad(1),
        Unit {
            id: 3,
            side: SIDE_ENEMY,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        foe(9),
    ];
    let b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "GAPAD");
    insert_meta(&mut meta, 3, "NAPAD");
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);

    support.apply_charge_action(132, 1, 4500, SIDE_PLAYER);
    assert_eq!(support.view().unwrap()[0].total, 4500);

    // Enemy 133 must not clear the player House overlay.
    support.apply_charge_action(133, 1, 0, SIDE_ENEMY);
    assert_eq!(support.view().unwrap()[0].total, 4500);

    support.apply_charge_action(133, 1, 0, SIDE_PLAYER);
    assert_eq!(support.view().unwrap()[0].total, 9000);
}

#[test]
fn lightning_uses_the_audio_visual_list_without_empty_entries() {
    let general = [("LightningSounds".into(), "Other".into())];
    let sounds = [("LightningSounds".into(), " A, ,B,".into())];
    let mut support = Support::default();
    let mut index = HashMap::from([("general".into(), general.as_slice())]);
    support.ingest_globals(&index);
    assert_eq!(support.globals.weather.sound_count, 0);
    index.insert("audiovisual".into(), sounds.as_slice());
    support.ingest_globals(&index);
    assert_eq!(support.globals.weather.sound_count, 2);
    assert!(support.globals.weather.print_text);
    let silent = [("LightningPrintText".into(), "no".into())];
    index.insert("general".into(), silent.as_slice());
    support.ingest_globals(&index);
    assert!(!support.globals.weather.print_text);
    assert_eq!(support.globals.weather.sound_count, 2);
}

#[test]
fn storm_outage_starts_on_manifest_and_expires_before_the_last_cloud() {
    let sections = Sections::from([
        (
            "SuperWeaponTypes".into(),
            vec![("1".into(), "Storm".into())],
        ),
        (
            "Storm".into(),
            vec![("Type".into(), "LightningStorm".into())],
        ),
    ]);
    for deferment in [0, 2] {
        let mut support = Support::new(Some(&sections), 0);
        support.globals.weather.duration = 1;
        support.globals.weather.deferment = deferment;
        support.globals.weather.hit_delay = 1;
        support.globals.weather.cloud_ticks = vec![4];
        let rules = Rules::new(&Sections::new());
        let mut battle = open_battle(vec![player_pad(1), foe(2)]);
        assert!(battle.set_free_radar(SIDE_PLAYER, true));
        let mut meta = HashMap::new();
        let mut next = 3;
        let live = &mut LiveBattle::new(&mut battle, &rules, &mut meta, &mut next);
        assert!(support.force_activate(SIDE_ENEMY, "Storm", 6, 6, live));
        assert_eq!(battle.radar_enabled(SIDE_PLAYER), deferment != 0);
        for _ in 0..deferment {
            support.tick(&mut LiveBattle::new(
                &mut battle,
                &rules,
                &mut meta,
                &mut next,
            ));
            assert!(battle.radar_enabled(SIDE_PLAYER));
            battle.tick();
        }
        support.tick(&mut LiveBattle::new(
            &mut battle,
            &rules,
            &mut meta,
            &mut next,
        ));
        assert!(!battle.radar_enabled(SIDE_PLAYER));
        assert!(matches!(support.sky_overlay(), SkyOverlay::Storm));
        battle.tick_with_environment(|b| support.discharge_clouds(b, &rules));
        support.tick(&mut LiveBattle::new(
            &mut battle,
            &rules,
            &mut meta,
            &mut next,
        ));
        assert!(battle.radar_enabled(SIDE_PLAYER));
        assert!(matches!(support.sky_overlay(), SkyOverlay::Storm));
        assert_eq!(support.powers.storm_owner(), Some(SIDE_ENEMY));
    }
}

#[test]
fn cloud_duration_and_discharge_share_the_animation_clock() {
    let mut support = Support::default();
    support.bind_power_art(&[(60, 2), (30, 1), (42, 1)], 3, 180, (0, 0), 0);
    assert_eq!(support.globals.weather.cloud_ticks, [120, 30, 42]);
    assert_eq!(support.globals.weather.strike_ticks, [62, 16, 22]);
}

#[test]
fn sky_knobs_drive_dominator_ambient_steps() {
    let mut support = Support::default();
    support.configure_sky(9, 200, 1500);
    assert_eq!(support.globals.strike.dominator_interval, 9);
    assert_eq!(support.globals.strike.ambient_step_1000, 200);
    assert_eq!(support.globals.strike.dominator_ambient_1000, 1500);
    assert!(matches!(support.sky_overlay(), SkyOverlay::None));
}

#[test]
fn force_activate_bypasses_charge() {
    let sections = iron_sections();
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_ENEMY,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 5,
            y: 5,
            hp: 300,
            kind: 1,
        },
        foe(9),
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "NATS");
    insert_meta(&mut meta, 2, "HTNK");
    let mut support = Support::new(Some(&sections), 0);
    // No sync / no ready charge — campaign force still fires.
    let rules = Rules::new(&sections);
    let mut next_id = 20;
    assert!(support.force_activate(
        SIDE_ENEMY,
        "IronCurtain",
        5,
        5,
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
    ));
    support.tick(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert!(b.status_invulnerable(2));
}
