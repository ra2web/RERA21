use super::super::{PowerCue, Support, section_index};
use super::*;
use crate::battle::live::LiveBattle;
use crate::rules::Sections;
use rera21_sim::battle::{CombatVisualKind, KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, Unit};

fn battlefield() -> (Battle, HashMap<u32, UnitMeta>, Sections) {
    let mut sections = Sections::default();
    let mut insert = |name: &str, pairs: &[(&str, &str)]| {
        sections.insert(
            name.to_owned(),
            pairs
                .iter()
                .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        );
    };
    insert("SuperWeaponTypes", &[("0", "SiloStrike")]);
    insert("BuildingTypes", &[("0", "SITE")]);
    insert(
        "SITE",
        &[
            ("NukeSilo", "yes"),
            ("SuperWeapon", "SiloStrike"),
            ("ChargedAnimTime", "1"),
        ],
    );
    insert(
        "SiloStrike",
        &[
            ("Type", "MultiMissile"),
            ("RechargeTime", "0"),
            ("WeaponType", "Carrier"),
        ],
    );
    insert(
        "Carrier",
        &[
            ("Projectile", "Ascend"),
            ("Warhead", "Split"),
            ("Damage", "23"),
        ],
    );
    insert("Split", &[("NukeMaker", "yes")]);
    insert(
        "Ascend",
        &[
            ("Vertical", "yes"),
            ("Acceleration", "1"),
            ("Image", "UP"),
            ("DetonationAltitude", "20000"),
        ],
    );
    insert(
        "NukePayload",
        &[
            ("Projectile", "Return"),
            ("Warhead", "Blast"),
            ("RadLevel", "500"),
            ("Damage", "600"),
        ],
    );
    insert(
        "Return",
        &[
            ("Vertical", "yes"),
            ("Acceleration", "1"),
            ("Image", "DOWN"),
            ("DetonationAltitude", "30000"),
        ],
    );
    insert(
        "Blast",
        &[
            ("CellSpread", "3"),
            ("PercentAtMax", "0.5"),
            (
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
            ),
        ],
    );
    let mut b = Battle::new(
        16,
        16,
        vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 1,
                y: 1,
                hp: 800,
                kind: KIND_BASE,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                x: 10,
                y: 10,
                hp: 1200,
                kind: KIND_TANK,
            },
            Unit {
                id: 3,
                side: SIDE_ENEMY,
                x: 13,
                y: 13,
                hp: 1200,
                kind: KIND_TANK,
            },
        ],
        vec![false; 256],
    );
    assert!(b.reserve_structure(1, 3, 3));
    let meta = HashMap::from([(
        1,
        UnitMeta {
            type_id: Some("Site".to_owned()),
            ..Default::default()
        },
    )]);
    (b, meta, sections)
}

#[test]
fn carrier_smoke_retires_in_visit_order_and_can_defer_the_payload_only_once() {
    let trailer = Trailer {
        takeoff: 24,
        delay: 3,
        duration: 40,
        step: 2,
    };
    let mut live = Vec::new();
    let mut skips = Vec::new();
    for tick in 47..=290 {
        let released = tick == 240;
        let shifted = trailer.visit(&mut live, released || tick == 47 + trailer.takeoff);
        if tick >= 240 && shifted {
            skips.push(tick);
        }
        if tick <= 240 && trailer.due(tick - 1) {
            live.push((0, tick as i32));
        }
        match tick {
            49 => assert_eq!(live, [(0, 49)]),
            89 => assert_eq!(live.first(), Some(&(39, 49))),
            90 => assert_eq!(live.first().unwrap().1, 52),
            277 => assert_eq!(live, [(39, 238)]),
            278 => assert!(live.is_empty()),
            _ => {}
        }
    }
    assert_eq!(skips, [278]);
    assert!(!Trailer::default().due(48));
}

#[test]
fn silo_flight_uses_both_projectiles_and_waits_for_intro_before_the_single_damage_and_radiation_visit()
 {
    let (mut b, mut meta, sections) = battlefield();
    let rules = Rules::new(&sections);
    let mut support = Support::new(Some(&sections), 0);
    support.warhead_intro_ticks = 21;
    support.sync(&b, &meta, true);
    let mut next = 4;
    support.tick(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    assert_eq!(support.housing(1, 0), Some((true, None)));
    assert!(support.activate(
        "SiloStrike",
        10,
        10,
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next)
    ));
    assert!(
        support
            .cues
            .contains(&PowerCue::MissileWarning { x: 10, y: 10 })
    );
    support.cues.clear();
    for visit in 1..=420 {
        support.tick(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
        let sample = support.powers.nuclear_samples().next();
        match visit {
            1..=194 => {
                let missile = sample.unwrap();
                assert_eq!(missile.image, "UP");
                assert_eq!(&missile.position[..2], &[2, 2]);
            }
            195..=398 => {
                let missile = sample.unwrap();
                assert_eq!(missile.image, "DOWN");
                assert_eq!(&missile.position[..2], &[10, 10]);
            }
            _ => assert!(sample.is_none()),
        }
        if visit < 420 {
            assert_eq!(b.units()[1].hp, 1200);
            assert!(!b.radiation_active());
        }
    }
    assert_eq!(b.units()[1].hp, 600);
    assert_eq!(b.units()[2].hp, 1200, "outside circular spread");
    assert!(b.radiation_active());
    assert!(
        !support
            .cues
            .iter()
            .any(|c| matches!(c, PowerCue::MissileWarning { .. }))
    );
    let phases = b
        .combat_visuals()
        .iter()
        .filter_map(|v| match v.kind {
            CombatVisualKind::Power(phase) => Some((phase, v.x, v.y)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        phases,
        [
            (PowerPhase::MissileLaunch, 2, 2),
            (PowerPhase::WarheadIntro, 10, 10),
            (PowerPhase::Warhead, 10, 10),
        ]
    );
    support.tick(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    assert_eq!(b.units()[1].hp, 600);
}

#[test]
fn direct_missile_warns_once_at_the_hidden_target_without_showing_the_flight() {
    let (mut b, mut meta, sections) = battlefield();
    let rules = Rules::new(&sections);
    let mut support = Support::new(Some(&sections), 0);
    let mut next = 4;
    let mut live = LiveBattle::new(&mut b, &rules, &mut meta, &mut next);
    assert!(support.force_activate((SIDE_ENEMY, Some(4)), "SiloStrike", 7, 8, &mut live));
    let warning = PowerCue::MissileWarning { x: 7, y: 8 };
    assert_eq!(support.cues, [warning]);
    support.tick(&mut live);
    support.tick(&mut live);
    assert!(live.battle.combat_visuals().is_empty());
    let missile = support.powers.nuclear_samples().next().unwrap();
    assert_eq!(missile.image, "DOWN");
    assert_eq!(missile.house, Some(4));

    let mut session = BattleSession::new();
    session.battle = Some(b);
    session.support = support;
    session.rules = Some(rules);
    session.vision = Some(crate::battle::VisionState::new(16, 16));
    session.collect_tick_fx(&mut Vec::new(), &mut Vec::new());
    assert_eq!(session.nuclear_samples().count(), 0);
    assert!(session.drain_combat_visuals().next().is_none());
    assert_eq!(session.drain_power_cues().collect::<Vec<_>>(), [warning]);
    assert_eq!(session.drain_power_cues().count(), 0);
}

#[test]
fn malformed_carrier_and_missing_payload_cannot_create_an_instant_blast() {
    let (mut b, mut meta, mut sections) = battlefield();
    sections.remove("Split");
    let rules = Rules::new(&sections);
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    let mut next = 4;
    support.tick(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    assert!(!support.activate(
        "SiloStrike",
        10,
        10,
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next)
    ));
    support.tick(&mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next));
    assert!(b.combat_visuals().is_empty());
    assert!(
        !support
            .cues
            .iter()
            .any(|c| matches!(c, PowerCue::MissileWarning { .. }))
    );
    assert_eq!(b.units()[1].hp, 1200);
    assert!(support.view().unwrap()[0].ready);
    sections.remove("NukePayload");
    let index = section_index(&sections);
    assert!(MissileRules::read(&index, index["silostrike"]).is_none());
}

#[test]
fn launch_to_contact_is_measured_in_world_height_and_intro_follows_on_the_next_visit() {
    let mut ascent = Flight {
        cell: (2, 2),
        floor: 208,
        z: 208,
        speed: 10 << 16,
        age: 0,
    };
    while ascent.z <= 20_000 {
        ascent.advance(1, 1);
    }
    assert_eq!(ascent.age, 194);
    let mut descent = Flight {
        cell: (10, 10),
        floor: 208,
        z: 20_208,
        speed: 1 << 16,
        age: 0,
    };
    while descent.z >= descent.floor {
        descent.advance(1, -1);
    }
    assert_eq!(descent.age, 204);
}

#[test]
fn campaign_nuclear_launch_needs_an_enemy_and_uses_the_charged_houses_own_silo() {
    let (template, mut meta, mut sections) = battlefield();
    sections.get_mut("SiloStrike").unwrap()[1].1 = "10".to_owned();
    let mut units = template.units().to_vec();
    units[0].side = SIDE_ENEMY;
    units[1].side = SIDE_PLAYER;
    units[2] = Unit {
        id: 3,
        x: 9,
        ..units[0]
    };
    meta.insert(3, meta[&1].clone());
    let mut b = Battle::new(16, 16, units, vec![false; 256]);
    b.set_campaign(true);
    b.configure_mission_houses(Some(0), [(5, 0), (5, 4)]);
    for (id, house) in [(1, 4), (2, 0), (3, 5)] {
        b.assign_mission_house(id, house);
    }
    assert!(b.reserve_structure(1, 3, 3));
    assert!(b.reserve_structure(3, 3, 3));
    let rules = Rules::new(&sections);
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    let owner = (SIDE_ENEMY, Some(5));
    let target = |enemy| crate::mission::PowerTarget {
        preferred: None,
        quarry: 1,
        enemy,
        rally: (0, 0),
    };
    support.apply_charge_action(129, 0, 100, owner);
    support.apply_charge_action(132, 0, 4500, owner);
    let mut next = 4;
    let mut live = LiveBattle::new(&mut b, &rules, &mut meta, &mut next);
    support.tick(&mut live);
    support.fire_campaign_strategy(&mut live, SIDE_ENEMY, 5, target(None), 1);
    assert!(support.powers.nuclear_samples().next().is_none());
    support.fire_campaign_strategy(&mut live, SIDE_ENEMY, 5, target(Some(0)), 1);
    assert_eq!(support.owned[&(owner.into(), 0)].remaining, 4500);
    assert_eq!(
        support.owned[&((SIDE_ENEMY, Some(4)).into(), 0)].remaining,
        8999
    );
    support.tick(&mut live);
    let missile = support.powers.nuclear_samples().next().unwrap();
    assert_eq!(&missile.position[..2], &[10, 2]);
    assert_eq!(missile.house, Some(5));
    for _ in 1..420 {
        support.tick(&mut live);
    }
    assert_eq!(live.battle.units()[1].hp, 600);
    assert_eq!(live.battle.units()[0].hp, 800);
    assert_eq!(live.battle.units()[2].hp, 800);
}

#[test]
fn icbm_pickup_grants_a_single_ready_payload_to_the_collector() {
    use crate::battle::support::PowerKind;
    use rera21_sim::battle::{KIND_INFANTRY, PowerupKind};

    let (mut b, _, mut sections) = battlefield();
    sections.insert(
        "SuperWeaponTypes".into(),
        ["Unknown", "Screen", "SiloStrike", "SecondStrike"]
            .map(|name| (String::new(), name.into()))
            .into(),
    );
    sections.insert("Screen".into(), vec![("Type".into(), "IronCurtain".into())]);
    let missile = sections.get_mut("SiloStrike").unwrap();
    missile.push(("SidebarImage".into(), "GiftIcon".into()));
    missile.push(("ShowTimer".into(), "yes".into()));
    sections.insert("SecondStrike".into(), sections["SiloStrike"].clone());
    sections.insert(
        "Powerups".into(),
        vec![("ICBM".into(), "0,Flash,yes".into())],
    );
    let mut session = BattleSession::new();
    session.support = Support::new(Some(&sections), 0);
    session.rules = Some(Rules::new(&sections));
    assert!(b.reinforce(Unit {
        id: 4,
        side: SIDE_PLAYER,
        x: 5,
        y: 5,
        hp: 100,
        kind: KIND_INFANTRY,
    }));
    session.next_id = 5;
    session.bindings.open_with_context(
        &mut b,
        session.rules.as_ref(),
        &session.unit_meta,
        Default::default(),
        Default::default(),
        Default::default(),
    );
    session.battle = Some(b);
    let pickup = |s: &mut BattleSession, id, x, y| {
        let b = s.battle.as_mut().unwrap();
        assert!(b.field_seed_crate(x, y, Some(PowerupKind::Icbm), false, None));
        assert_eq!(b.field_pickup_crate(id), Some(PowerupKind::Icbm));
        s.tick_session_bindings();
        s.drive_support();
    };
    pickup(&mut session, 2, 10, 10);
    assert!(session.support.view().is_none());
    assert_eq!(session.drain_power_cues().count(), 0);
    pickup(&mut session, 4, 5, 5);
    pickup(&mut session, 4, 5, 5);
    let battle = session.battle.as_ref().unwrap();
    session
        .support
        .sync_grid(battle, &session.unit_meta, |_| false);
    let view = session.support.view().unwrap();
    assert_eq!(view.len(), 1);
    let item = &view[0];
    assert_eq!(item.key, "SiloStrike");
    assert_eq!(item.icon, "GiftIcon");
    assert_eq!(item.kind, "nuke");
    assert!(item.ready && !item.paused && item.remaining == 0);
    assert_eq!(
        session.drain_power_cues().collect::<Vec<_>>(),
        [PowerCue::Ready(PowerKind::MultiMissile)]
    );
    assert_eq!(session.tactical_clocks().count(), 2);
    let mut live = LiveBattle::new(
        session.battle.as_mut().unwrap(),
        session.rules.as_ref().unwrap(),
        &mut session.unit_meta,
        &mut session.next_id,
    );
    assert!(!session.support.activate("SecondStrike", 10, 10, &mut live));
    assert!(session.support.activate(&item.key, 10, 10, &mut live));
    assert!(!session.support.activate(&item.key, 10, 10, &mut live));
    session.drive_support();
    assert_eq!(session.nuclear_samples().next().unwrap().image, "DOWN");
    assert!(session.support.view().is_none());
    assert_eq!(session.tactical_clocks().next().unwrap().side, SIDE_ENEMY);
}

#[test]
fn icbm_preserves_silo_charge_and_normal_launch() {
    let (mut b, mut meta, mut sections) = battlefield();
    sections
        .get_mut("SiloStrike")
        .unwrap()
        .push(("RechargeTime".into(), "0.1".into()));
    let rules = Rules::new(&sections);
    let mut support = Support::new(Some(&sections), 0);
    support.sync(&b, &meta, true);
    let mut next = 4;
    let mut live = LiveBattle::new(&mut b, &rules, &mut meta, &mut next);
    support.tick(&mut live);
    let before = support.view().unwrap();
    assert!(before[0].remaining > 0);
    support.gift_icbm_missile(SIDE_PLAYER);
    assert_eq!(support.view().unwrap(), before);
    for _ in 0..before[0].remaining {
        support.tick(&mut live);
    }
    support.gift_icbm_missile(SIDE_PLAYER);
    assert!(support.activate("SiloStrike", 10, 10, &mut live));
    let after = support.view().unwrap();
    assert!(!after[0].ready);
    assert_eq!(after[0].remaining, before[0].total);
    support.tick(&mut live);
    assert_eq!(support.powers.nuclear_samples().next().unwrap().image, "UP");
}

#[test]
fn icbm_skips_missing_types_and_leaves_other_grants_alone() {
    let (_, _, mut sections) = battlefield();
    sections.insert("Screen".into(), vec![("Type".into(), "IronCurtain".into())]);
    sections.insert(
        "SuperWeaponTypes".into(),
        vec![("1".into(), "Screen".into())],
    );
    let mut support = Support::new(Some(&sections), 0);
    support.gift_icbm_missile(SIDE_PLAYER);
    assert!(support.view().is_none());

    sections
        .get_mut("SuperWeaponTypes")
        .unwrap()
        .push(("2".into(), "SiloStrike".into()));
    let mut support = Support::new(Some(&sections), 0);
    assert!(support.gift_by_index(SIDE_PLAYER, 0, false));
    let screen = support.view().unwrap();
    support.gift_icbm_missile(SIDE_PLAYER);
    let both = support.view().unwrap();
    assert_eq!(both.len(), 2);
    assert_eq!(both[0], screen[0]);
    assert!(both[1].ready);
}

#[test]
fn missile_pickups_do_not_merge_campaign_houses_on_the_same_side() {
    let (_, _, sections) = battlefield();
    let mut support = Support::new(Some(&sections), 0);
    for house in [4, 5, 4] {
        support.gift_icbm_missile((SIDE_ENEMY, Some(house)));
    }
    assert_eq!(support.owned.len(), 2);
    assert!(support.view().is_none());
    for house in [4, 5] {
        let owner = (SIDE_ENEMY, Some(house)).into();
        assert!(support.owned[&(owner, 0)].ready);
        assert_eq!(support.gifts.get(&(owner, 0)), Some(&true));
    }
}

#[test]
fn waypoint_strike_follows_the_drop_vector_and_arms_on_approach() {
    for (speed, acceleration, intro) in [("10", "1", 21), ("100", "2", 21), ("1", "0", 0)] {
        let (mut b, mut meta, mut sections) = battlefield();
        sections
            .get_mut("NukePayload")
            .unwrap()
            .push(("Speed".into(), speed.into()));
        let rows = sections.get_mut("Return").unwrap();
        rows.iter_mut()
            .find(|(k, _)| k == "Acceleration")
            .unwrap()
            .1 = acceleration.into();
        let rules = Rules::new(&sections);
        let mut support = Support::new(Some(&sections), 0);
        support.warhead_intro_ticks = intro;
        let mut next = 4;
        let mut live = LiveBattle::new(&mut b, &rules, &mut meta, &mut next);
        assert!(support.force_activate(SIDE_PLAYER, "SiloStrike", 10, 10, &mut live));
        for elapsed in 0..=198 + intro {
            support.tick(&mut live);
            let sample = support.powers.nuclear_samples().next();
            if elapsed < 198 {
                let shot = sample.unwrap();
                assert_eq!(shot.image, "DOWN");
                assert_eq!(shot.position[2], 20_000 - (elapsed as i32 + 1) * 100);
            } else {
                assert!(sample.is_none());
            }
            let detonated = elapsed == 198 + intro;
            assert_eq!(
                live.battle.units()[1].hp,
                if detonated { 600 } else { 1200 }
            );
            assert_eq!(live.battle.radiation_active(), detonated);
        }
        support.tick(&mut live);
        assert_eq!(live.battle.units()[1].hp, 600);
    }
}
