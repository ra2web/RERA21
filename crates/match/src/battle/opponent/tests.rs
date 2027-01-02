use super::*;
use rera21_sim::battle::UnitSpec;

const SIDE_PLAYER: u8 = 0;

fn sections(entries: &[(&str, &[(&str, &str)])]) -> crate::rules::Sections {
    let mut map = crate::rules::Sections::new();
    for (name, pairs) in entries {
        map.insert(
            (*name).to_string(),
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        );
    }
    map
}

fn allied_rules() -> Rules {
    Rules::new(&training_sections())
}

fn training_sections() -> crate::rules::Sections {
    sections(&[
        (
            "General",
            &[
                ("HarvesterUnit", "CMIN"),
                ("HarvestersPerRefinery", "2,2,1"),
                ("AISlaveMinerNumber", "4,3,2"),
            ],
        ),
        ("AI", &[("BuildRefinery", "GAREFN")]),
        (
            "BuildingTypes",
            &[
                ("0", "GACNST"),
                ("1", "GAPOWR"),
                ("2", "GAPILE"),
                ("3", "GAREFN"),
                ("4", "GAWEAP"),
            ],
        ),
        ("InfantryTypes", &[("0", "E1")]),
        ("VehicleTypes", &[("0", "MTNK"), ("1", "CMIN")]),
        (
            "GACNST",
            &[
                ("Strength", "1000"),
                ("Cost", "5000"),
                ("Power", "0"),
                ("Factory", "BuildingType"),
                ("ConstructionYard", "yes"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "-1"),
                ("Sight", "4"),
            ],
        ),
        (
            "GAPOWR",
            &[
                ("Strength", "750"),
                ("Cost", "800"),
                ("Power", "200"),
                ("Prerequisite", "GACNST"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "GAPILE",
            &[
                ("Strength", "500"),
                ("Cost", "500"),
                ("Power", "-20"),
                ("Prerequisite", "POWER"),
                ("Factory", "InfantryType"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "GAREFN",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-50"),
                ("Prerequisite", "POWER"),
                ("Refinery", "yes"),
                ("ResourceDestination", "yes"),
                ("FreeUnit", "CMIN"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "GAWEAP",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-30"),
                ("Prerequisite", "BARRACKS,PROC"),
                ("Factory", "UnitType"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "2"),
                ("Sight", "4"),
            ],
        ),
        (
            "TestGun",
            &[
                ("Damage", "25"),
                ("Range", "5.5"),
                ("ROF", "20"),
                ("Warhead", "TestImpact"),
            ],
        ),
        (
            "TestImpact",
            &[(
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
            )],
        ),
        (
            "E1",
            &[
                ("Primary", "TestGun"),
                ("Strength", "125"),
                ("Cost", "200"),
                ("Speed", "4"),
                ("Sight", "5"),
                ("Prerequisite", "BARRACKS"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "MTNK",
            &[
                ("Primary", "TestGun"),
                ("Strength", "300"),
                ("Cost", "700"),
                ("Speed", "6"),
                ("Sight", "6"),
                ("Prerequisite", "FACTORY"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "2"),
            ],
        ),
        (
            "CMIN",
            &[
                ("Strength", "1000"),
                ("Cost", "1400"),
                ("Speed", "4"),
                ("Sight", "4"),
                ("Harvester", "yes"),
                ("ResourceGatherer", "yes"),
                ("Prerequisite", "PROC"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
    ])
}

fn soviet_rules() -> Rules {
    Rules::new(&sections(&[
        (
            "BuildingTypes",
            &[
                ("0", "NACNST"),
                ("1", "NAPOWR"),
                ("2", "NAHAND"),
                ("3", "NAREFN"),
                ("4", "NAWEAP"),
            ],
        ),
        ("InfantryTypes", &[("0", "E2")]),
        ("VehicleTypes", &[("0", "HTNK"), ("1", "HARV")]),
        (
            "NACNST",
            &[
                ("Strength", "1000"),
                ("Cost", "5000"),
                ("Factory", "BuildingType"),
                ("ConstructionYard", "yes"),
                ("Owner", "Russians,Confederation,Africans,Arabs,Latin"),
                ("TechLevel", "-1"),
                ("Sight", "4"),
            ],
        ),
        (
            "NAPOWR",
            &[
                ("Strength", "750"),
                ("Cost", "600"),
                ("Power", "150"),
                ("Prerequisite", "NACNST"),
                ("Owner", "Russians,Confederation,Africans,Arabs,Latin"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "NAHAND",
            &[
                ("Strength", "500"),
                ("Cost", "500"),
                ("Power", "-20"),
                ("Prerequisite", "POWER"),
                ("Factory", "InfantryType"),
                ("Owner", "Russians,Confederation,Africans,Arabs,Latin"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "NAREFN",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-50"),
                ("Prerequisite", "POWER"),
                ("Refinery", "yes"),
                ("FreeUnit", "HARV"),
                ("Owner", "Russians,Confederation,Africans,Arabs,Latin"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "NAWEAP",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-30"),
                ("Prerequisite", "BARRACKS,PROC"),
                ("Factory", "UnitType"),
                ("Owner", "Russians,Confederation,Africans,Arabs,Latin"),
                ("TechLevel", "2"),
                ("Sight", "4"),
            ],
        ),
        (
            "E2",
            &[
                ("Strength", "125"),
                ("Cost", "100"),
                ("Speed", "4"),
                ("Sight", "5"),
                ("Prerequisite", "BARRACKS"),
                ("Owner", "Russians,Confederation,Africans,Arabs,Latin"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "HTNK",
            &[
                ("Strength", "400"),
                ("Cost", "900"),
                ("Speed", "4"),
                ("Sight", "6"),
                ("Prerequisite", "FACTORY"),
                ("Owner", "Russians,Confederation,Africans,Arabs,Latin"),
                ("TechLevel", "2"),
            ],
        ),
        (
            "HARV",
            &[
                ("Strength", "1000"),
                ("Cost", "1400"),
                ("Speed", "4"),
                ("Sight", "4"),
                ("Harvester", "yes"),
                ("Prerequisite", "PROC"),
                ("Owner", "Russians,Confederation,Africans,Arabs,Latin"),
                ("TechLevel", "1"),
            ],
        ),
    ]))
}

fn skirmish_with_yards(enemy_yard: &str, enemy_hp: i32) -> (Battle, HashMap<u32, UnitMeta>, u32) {
    // Distant player presence keeps the skirmish from auto-resolving.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 28,
            y: 28,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 2,
            y: 2,
            hp: enemy_hp,
            kind: KIND_BUILDING,
        },
    ];
    let mut b = Battle::new(32, 32, units, vec![false; 1024]);
    b.set_economy(10_000);
    let mut meta = HashMap::new();
    meta.insert(
        1,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    meta.insert(
        2,
        UnitMeta {
            type_id: Some(enemy_yard.into()),
            max_hp: Some(enemy_hp),
            sight: Some(4),
        },
    );
    let _ = b.reserve_structure(1, 4, 4);
    let _ = b.reserve_structure(2, 4, 4);
    (b, meta, 3)
}

fn seed_side_building(
    b: &mut Battle,
    rules: &Rules,
    meta: &mut HashMap<u32, UnitMeta>,
    next_id: &mut u32,
    tid: &str,
    (x, y): (i32, i32),
    side: u8,
) {
    let techno = rules.get(tid).unwrap();
    let (w, h) = techno_foundation(techno);
    if !advance_next_id(b, meta, next_id) {
        panic!("unit_cap");
    }
    let id = *next_id;
    let unit = Unit {
        id,
        side,
        x,
        y,
        hp: techno.strength.max(1),
        kind: KIND_BUILDING,
    };
    assert!(b.reinforce_as(unit, 0));
    assert!(b.reserve_structure(id, w, h));
    meta.insert(
        id,
        UnitMeta {
            type_id: Some(techno.id.clone()),
            max_hp: Some(techno.strength),
            sight: Some(techno.sight),
        },
    );
    let _ = configure_techno(b, id, techno);
    *next_id = next_id.saturating_add(1);
}

fn seed_enemy_building(
    b: &mut Battle,
    rules: &Rules,
    meta: &mut HashMap<u32, UnitMeta>,
    next_id: &mut u32,
    tid: &str,
    (x, y): (i32, i32),
) {
    seed_side_building(b, rules, meta, next_id, tid, (x, y), SIDE_ENEMY);
}

// Economy-only tests hold the world clock still. Give the planner a
// known rival so that an assault can actually be dispatched.
fn select_rival(ai: &mut Opponent, b: &Battle) {
    ai.threat.add_anger(SIDE_PLAYER, 5);
    ai.threat.rescan_indexed(b, ai.side, None);
    assert_eq!(ai.threat.enemy(), Some(SIDE_PLAYER));
}

fn drive(
    ai: &mut Opponent,
    b: &mut Battle,
    rules: &Rules,
    meta: &mut HashMap<u32, UnitMeta>,
    next_id: &mut u32,
    frames: u32,
) {
    for _ in 0..frames {
        ai.tick(b, rules, meta, next_id, 0);
    }
}

fn enemy_has(meta: &HashMap<u32, UnitMeta>, b: &Battle, tid: &str) -> bool {
    b.units().iter().any(|u| {
        u.side == SIDE_ENEMY
            && u.hp > 0
            && meta
                .get(&u.id)
                .and_then(|m| m.type_id.as_deref())
                .is_some_and(|t| eq_id(t, tid))
    })
}

#[test]
fn builds_core_chain_free_miner_and_spends_own_credits() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    let player_credits = b.credits();
    let mut ai = Opponent::new(10_000);

    // Enough frames for power → refinery (with free CMIN) → barracks → war factory.
    drive(&mut ai, &mut b, &rules, &mut meta, &mut next_id, 8_000);

    assert!(enemy_has(&meta, &b, "GAPOWR"));
    assert!(enemy_has(&meta, &b, "GAREFN"));
    assert!(enemy_has(&meta, &b, "GAPILE"));
    assert!(enemy_has(&meta, &b, "GAWEAP"));
    assert!(
        enemy_has(&meta, &b, "CMIN"),
        "refinery must grant the faction free miner"
    );
    let refinery = b
        .units()
        .iter()
        .find(|u| {
            u.side == ai.side
                && meta.get(&u.id).and_then(|m| m.type_id.as_deref()) == Some("GAREFN")
        })
        .unwrap();
    assert!(b.has_refinery_dock(refinery.id));
    assert_eq!(b.structure_size(refinery.id), Some((4, 3)));
    // Player ledger untouched; AI spent at least power+refinery+barracks+weap.
    assert_eq!(b.credits(), player_credits);
    assert!(ai.credits < 10_000 - 800 - 2000);
    assert_eq!(ai.faction, 0);
}

fn allied_free_unit_buildup_rules() -> Rules {
    Rules::new(&sections(&[
        (
            "General",
            &[("HarvesterUnit", "CMIN"), ("BuildupTime", ".06")],
        ),
        ("AI", &[("BuildRefinery", "GAREFN")]),
        (
            "BuildingTypes",
            &[
                ("0", "GACNST"),
                ("1", "GAPOWR"),
                ("2", "GAPILE"),
                ("3", "GAREFN"),
                ("4", "GAWEAP"),
            ],
        ),
        ("InfantryTypes", &[("0", "E1")]),
        ("VehicleTypes", &[("0", "MTNK"), ("1", "CMIN")]),
        (
            "GACNST",
            &[
                ("Strength", "1000"),
                ("Factory", "BuildingType"),
                ("ConstructionYard", "yes"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "-1"),
            ],
        ),
        (
            "GAPOWR",
            &[
                ("Strength", "750"),
                ("Cost", "800"),
                ("Power", "200"),
                ("Prerequisite", "GACNST"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "GAPILE",
            &[
                ("Strength", "500"),
                ("Cost", "500"),
                ("Prerequisite", "POWER"),
                ("Factory", "InfantryType"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "GAREFN",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Prerequisite", "POWER"),
                ("Refinery", "yes"),
                ("FreeUnit", "CMIN"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "GAWEAP",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Prerequisite", "BARRACKS,PROC"),
                ("Factory", "UnitType"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "2"),
            ],
        ),
        (
            "E1",
            &[
                ("Strength", "125"),
                ("Cost", "200"),
                ("Prerequisite", "BARRACKS"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "MTNK",
            &[
                ("Strength", "300"),
                ("Cost", "700"),
                ("Prerequisite", "FACTORY"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "2"),
            ],
        ),
        (
            "CMIN",
            &[
                ("Strength", "1000"),
                ("Cost", "1400"),
                ("Harvester", "yes"),
                ("Prerequisite", "PROC"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
    ]))
}

#[test]
fn ready_structure_waits_for_the_last_covered_mineral_to_clear() {
    let rules = allied_free_unit_buildup_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    let mut ai = Opponent::new(10_000);
    ai.refresh(&b, &rules, &meta);
    assert!(ai.try_start(&rules, "GAPOWR"));
    let job = ai.job.as_mut().unwrap();
    job.ready = true;
    job.remaining = 0;
    let (w, h) = (job.w, job.h);
    // Leave one pad on the east side of the yard, with ore on its far corner.
    for y in 0..32 {
        for x in 0..32 {
            if !(6..6 + w).contains(&x) || !(2..2 + h).contains(&y) {
                b.set_mineral_present(x, y, true);
            }
        }
    }
    b.set_mineral_present(5 + w, 1 + h, true);
    let id = next_id;
    ai.try_place(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert!(ai.job.as_ref().is_some_and(|j| j.ready));
    assert_eq!(next_id, id);
    assert!(!enemy_has(&meta, &b, "GAPOWR"));
    b.set_mineral_present(5 + w, 1 + h, false);
    ai.try_place(&mut LiveBattle::new(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
    ));
    assert!(ai.job.is_none());
    assert!(enemy_has(&meta, &b, "GAPOWR"));
    assert!(b.units().iter().any(|u| u.id == id && (u.x, u.y) == (6, 2)));
}

#[test]
fn free_unit_ai_buildup_waits_then_grants_once_with_battle_ticks() {
    let rules = allied_free_unit_buildup_rules();
    assert!(rules.buildup_ticks > 0);
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    b.set_campaign(true);
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "GAPOWR", (6, 2));
    let mut ai = Opponent::new(10_000);
    ai.refresh(&b, &rules, &meta);
    assert!(ai.try_start(&rules, "GAREFN"));
    // Same ai.tick that sets ready also try_places and clears the job — observe place.
    let place_budget = ai
        .job
        .as_ref()
        .map(|j| j.remaining.saturating_add(16))
        .unwrap_or(16);
    for _ in 0..place_budget {
        if enemy_has(&meta, &b, "GAREFN") {
            break;
        }
        b.tick();
        ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
    }
    assert!(enemy_has(&meta, &b, "GAREFN"));
    let refn = b
        .units()
        .iter()
        .find(|u| {
            u.side == SIDE_ENEMY
                && meta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "GAREFN"))
        })
        .map(|u| u.id)
        .unwrap();
    assert!(
        b.buildup(refn).is_some(),
        "new building must still be in buildup"
    );
    assert!(
        !enemy_has(&meta, &b, "CMIN"),
        "AI must not grant during buildup"
    );
    let wait = rules.buildup_ticks.saturating_add(2);
    for _ in 0..wait {
        b.tick();
        ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
    }
    assert!(enemy_has(&meta, &b, "CMIN"), "AI FreeUnit after ready");
    let miners = b
        .units()
        .iter()
        .filter(|u| {
            u.side == SIDE_ENEMY
                && meta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "CMIN"))
        })
        .count();
    assert_eq!(miners, 1);
}

#[test]
fn free_unit_ai_capture_to_player_spawns_for_player_not_ai_bag() {
    let rules = allied_free_unit_buildup_rules();
    assert!(rules.buildup_ticks > 0);
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    b.set_campaign(true);
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "GAPOWR", (6, 2));
    let mut ai = Opponent::new(10_000);
    ai.refresh(&b, &rules, &meta);
    assert!(ai.try_start(&rules, "GAREFN"));
    // Same ai.tick that sets ready also try_places and clears the job — observe place.
    let place_budget = ai
        .job
        .as_ref()
        .map(|j| j.remaining.saturating_add(16))
        .unwrap_or(16);
    for _ in 0..place_budget {
        if enemy_has(&meta, &b, "GAREFN") {
            break;
        }
        b.tick();
        ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
    }
    assert!(enemy_has(&meta, &b, "GAREFN"));
    let refn = b
        .units()
        .iter()
        .find(|u| {
            u.side == SIDE_ENEMY
                && meta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "GAREFN"))
        })
        .map(|u| u.id)
        .expect("AI refinery");
    assert!(
        b.buildup(refn).is_some(),
        "new building must still be in buildup"
    );
    assert!(
        !enemy_has(&meta, &b, "CMIN"),
        "AI must not grant during buildup"
    );
    assert!(ai.pending_free.contains(&refn));
    // Capture to player during buildup.
    assert!(b.scenario_transfer(&[refn], SIDE_PLAYER).contains(&refn));
    let player_before = b.credits();
    let ai_before = ai.credits;
    // Post-capture: session-style b.tick + sweep_pending_into only.
    // Full ai.tick would plan every PLAN_INTERVAL and re-buy the lost GAREFN.
    let wait = rules.buildup_ticks.saturating_add(2);
    let abilities = crate::battle::abilities::SessionAbilities::default();
    let mut income = [0u32; 256];
    let mut granted = false;
    for _ in 0..wait {
        if b.buildup(refn).is_some() {
            assert!(
                !b.units().iter().any(|u| {
                    meta.get(&u.id)
                        .and_then(|m| m.type_id.as_deref())
                        .is_some_and(|t| eq_id(t, "CMIN"))
                }),
                "no FreeUnit before buildup complete"
            );
            assert!(ai.pending_free.contains(&refn));
        }
        b.tick();
        ai.sweep_pending_into(
            &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
            FreeCredit::sides(&mut income, &abilities),
        );
        if !granted
            && b.units().iter().any(|u| {
                meta.get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "CMIN"))
            })
        {
            granted = true;
            assert!(b.buildup(refn).is_none(), "grant only after Ready");
        }
    }
    assert!(granted, "FreeUnit after AI→player capture");
    let miner = b
        .units()
        .iter()
        .find(|u| {
            meta.get(&u.id)
                .and_then(|m| m.type_id.as_deref())
                .is_some_and(|t| eq_id(t, "CMIN"))
        })
        .expect("FreeUnit after AI→player capture");
    assert_eq!(miner.side, SIDE_PLAYER, "spawn follows player owner");
    assert_eq!(b.credits(), player_before, "success path does not refund");
    assert_eq!(ai.credits, ai_before, "AI bag untouched on success");
    assert_eq!(
        income[usize::from(SIDE_PLAYER)],
        0,
        "player side income no refund"
    );
    assert_eq!(
        income[usize::from(SIDE_ENEMY)],
        0,
        "AI side income no refund"
    );
    assert!(ai.pending_free.is_empty());
    let miners = b
        .units()
        .iter()
        .filter(|u| {
            meta.get(&u.id)
                .and_then(|m| m.type_id.as_deref())
                .is_some_and(|t| eq_id(t, "CMIN"))
        })
        .count();
    assert_eq!(miners, 1, "transfer + complete grants once");
}

/// A starts FreeUnit buildup; ownership moves to B before Ready; sealed ring refunds
/// Soylent to B via side income. Covers receiver before/after A in the seat list,
/// no double pay on repeat sweep+tick, and A/player never receive the refund.
#[test]
fn free_unit_ai_a_to_b_blocked_refund_via_sides_order_independent() {
    const SIDE_A: u8 = 1;
    const SIDE_B: u8 = 2;
    let rules = Rules::new(&sections(&[
        ("General", &[("BuildupTime", ".06")]),
        ("Countries", &[("0", "Sender"), ("1", "Recipient")]),
        ("Sender", &[("Side", "Nod"), ("CostUnitsMult", "0.5")]),
        ("Recipient", &[("Side", "GDI"), ("CostUnitsMult", "0.875")]),
        ("BuildingTypes", &[("0", "TINY")]),
        ("VehicleTypes", &[("0", "CMIN")]),
        (
            "TINY",
            &[
                ("Strength", "800"),
                ("Cost", "100"),
                ("FreeUnit", "CMIN"),
                ("Foundation", "1x1"),
            ],
        ),
        (
            "CMIN",
            &[
                ("Strength", "240"),
                ("Cost", "1400"),
                ("Soylent", "555"),
                ("Harvester", "yes"),
            ],
        ),
    ]));
    assert!(rules.buildup_ticks > 0);

    for b_before_a in [false, true] {
        // Seal every ring cell around 1×1 at (1,1).
        let mut units = vec![Unit {
            id: 1,
            side: SIDE_A,
            x: 1,
            y: 1,
            hp: 800,
            kind: KIND_BUILDING,
        }];
        let mut uid = 2u32;
        for y in 0..3 {
            for x in 0..3 {
                if x == 1 && y == 1 {
                    continue;
                }
                units.push(Unit {
                    id: uid,
                    side: SIDE_A,
                    x,
                    y,
                    hp: 100,
                    kind: KIND_INFANTRY,
                });
                uid += 1;
            }
        }
        let mut b = Battle::new(3, 3, units, vec![false; 9]);
        b.set_economy(5_000);
        b.set_campaign(true);
        let mut meta = HashMap::new();
        meta.insert(
            1,
            UnitMeta {
                type_id: Some("TINY".into()),
                max_hp: Some(800),
                sight: Some(1),
            },
        );
        assert!(b.reserve_structure(1, 1, 1));
        assert!(b.begin_buildup(1, rules.buildup_ticks));

        let mut a = Opponent::for_side(1_000, SIDE_A, 2);
        let mut c = Opponent::for_side(2_000, SIDE_B, 2);
        a.pending_free.push(1);
        // Ownership flips to B while still in A's pending queue.
        assert!(b.scenario_transfer(&[1], SIDE_B).contains(&1));
        assert_eq!(live_unit(&b, 1).map(|u| u.side), Some(SIDE_B));

        let player_before = b.credits();
        let a_before = a.credits;
        let b_before = c.credits;
        let mut next_id = uid;
        let wait = rules.buildup_ticks.saturating_add(2);
        for _ in 0..wait {
            b.tick();
        }
        assert!(b.buildup(1).is_none(), "buildup must finish");

        // Session order: sweep every pending queue into side income, then claim+tick.
        let mut abilities = crate::battle::abilities::SessionAbilities::default();
        abilities.set_seat_countries(&[(SIDE_A, "Sender".into()), (SIDE_B, "Recipient".into())]);
        let mut income = [0u32; 256];
        if b_before_a {
            c.sweep_pending_into(
                &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
                FreeCredit::sides(&mut income, &abilities),
            );
            a.sweep_pending_into(
                &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
                FreeCredit::sides(&mut income, &abilities),
            );
        } else {
            a.sweep_pending_into(
                &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
                FreeCredit::sides(&mut income, &abilities),
            );
            c.sweep_pending_into(
                &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
                FreeCredit::sides(&mut income, &abilities),
            );
        }
        assert_eq!(income[usize::from(SIDE_B)], 485, "refund follows B owner");
        assert_eq!(income[usize::from(SIDE_A)], 0, "A must not receive");
        assert_eq!(b.credits(), player_before, "player ledger untouched");

        if b_before_a {
            let gained_b = income[usize::from(SIDE_B)];
            c.tick(&mut b, &rules, &mut meta, &mut next_id, gained_b);
            let gained_a = income[usize::from(SIDE_A)];
            a.tick(&mut b, &rules, &mut meta, &mut next_id, gained_a);
        } else {
            let gained_a = income[usize::from(SIDE_A)];
            a.tick(&mut b, &rules, &mut meta, &mut next_id, gained_a);
            let gained_b = income[usize::from(SIDE_B)];
            c.tick(&mut b, &rules, &mut meta, &mut next_id, gained_b);
        }
        assert_eq!(a.credits, a_before, "original holder must not gain");
        assert_eq!(c.credits, b_before + 485, "B receives its own country rate");
        assert_eq!(b.credits(), player_before);
        assert!(a.pending_free.is_empty());

        // Repeat sweep+tick: no second refund.
        let mut income2 = [0u32; 256];
        a.sweep_pending_into(
            &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
            FreeCredit::sides(&mut income2, &abilities),
        );
        c.sweep_pending_into(
            &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
            FreeCredit::sides(&mut income2, &abilities),
        );
        assert_eq!(income2[usize::from(SIDE_B)], 0);
        assert_eq!(income2[usize::from(SIDE_A)], 0);
        let a_mid = a.credits;
        let b_mid = c.credits;
        a.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
        c.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
        assert_eq!(a.credits, a_mid);
        assert_eq!(c.credits, b_mid);
        assert_eq!(b.credits(), player_before);
    }
}

/// Original holder skipped (defeated seat): pending still on A, owner is B —
/// session-style sides sweep still pays B without ticking A.
#[test]
fn free_unit_ai_a_defeated_pending_refunds_b_via_sides_without_a_tick() {
    const SIDE_A: u8 = 1;
    const SIDE_B: u8 = 2;
    let rules = Rules::new(&sections(&[
        ("BuildingTypes", &[("0", "TINY")]),
        ("VehicleTypes", &[("0", "CMIN")]),
        (
            "TINY",
            &[
                ("Strength", "800"),
                ("Cost", "100"),
                ("FreeUnit", "CMIN"),
                ("Foundation", "1x1"),
            ],
        ),
        (
            "CMIN",
            &[
                ("Strength", "240"),
                ("Cost", "1400"),
                ("Soylent", "321"),
                ("Harvester", "yes"),
            ],
        ),
    ]));
    let mut units = vec![Unit {
        id: 1,
        side: SIDE_A,
        x: 1,
        y: 1,
        hp: 800,
        kind: KIND_BUILDING,
    }];
    let mut uid = 2u32;
    for y in 0..3 {
        for x in 0..3 {
            if x == 1 && y == 1 {
                continue;
            }
            units.push(Unit {
                id: uid,
                side: SIDE_A,
                x,
                y,
                hp: 100,
                kind: KIND_INFANTRY,
            });
            uid += 1;
        }
    }
    let mut b = Battle::new(3, 3, units, vec![false; 9]);
    b.set_economy(4_000);
    b.set_campaign(true);
    let mut meta = HashMap::new();
    meta.insert(
        1,
        UnitMeta {
            type_id: Some("TINY".into()),
            max_hp: Some(800),
            sight: Some(1),
        },
    );
    assert!(b.reserve_structure(1, 1, 1));
    let mut a = Opponent::for_side(500, SIDE_A, 2);
    let mut c = Opponent::for_side(800, SIDE_B, 2);
    a.pending_free.push(1);
    assert!(b.scenario_transfer(&[1], SIDE_B).contains(&1));
    let player_before = b.credits();
    let a_before = a.credits;
    let mut next_id = uid;
    let abilities = crate::battle::abilities::SessionAbilities::default();
    let mut income = [0u32; 256];
    // Defeated A is not ticked; only its pending queue is swept.
    a.sweep_pending_into(
        &mut LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id),
        FreeCredit::sides(&mut income, &abilities),
    );
    assert_eq!(income[usize::from(SIDE_B)], 321);
    assert_eq!(income[usize::from(SIDE_A)], 0);
    c.tick(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
        income[usize::from(SIDE_B)],
    );
    assert_eq!(a.credits, a_before, "defeated A bag untouched");
    assert_eq!(c.credits, 800 + 321);
    assert_eq!(b.credits(), player_before);
    assert!(a.pending_free.is_empty());
}

#[test]
fn repairs_missing_barracks_before_army_and_rejects_ghost_without_yard() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    // Seed power + refinery + war factory; barracks deliberately missing.
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "GAPOWR", (6, 2));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "GAREFN", (6, 5));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "GAWEAP", (10, 2));

    let mut ai = Opponent::new(5_000);
    drive(&mut ai, &mut b, &rules, &mut meta, &mut next_id, 2_000);
    assert!(
        enemy_has(&meta, &b, "GAPILE"),
        "missing barracks must be rebuilt before army spam"
    );

    // Ghost path: no construction yard and no BuildingType factory → no new structures.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 20,
            y: 20,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 2,
            y: 2,
            hp: 500,
            kind: KIND_BUILDING,
        },
    ];
    let mut ghost = Battle::new(24, 24, units, vec![false; 576]);
    ghost.set_economy(10_000);
    let mut gmeta = HashMap::new();
    gmeta.insert(
        1,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    // Enemy building is a barracks only — not a construction yard.
    gmeta.insert(
        2,
        UnitMeta {
            type_id: Some("GAPILE".into()),
            max_hp: Some(500),
            sight: Some(4),
        },
    );
    let _ = ghost.reserve_structure(1, 4, 4);
    let _ = ghost.reserve_structure(2, 2, 2);
    let before = ghost
        .units()
        .iter()
        .filter(|u| u.side == SIDE_ENEMY)
        .count();
    let mut gai = Opponent::new(10_000);
    let mut gid = 3u32;
    drive(&mut gai, &mut ghost, &rules, &mut gmeta, &mut gid, 500);
    let after = ghost
        .units()
        .iter()
        .filter(|u| u.side == SIDE_ENEMY)
        .count();
    assert_eq!(
        before, after,
        "without a yard, AI must not ghost-produce structures"
    );
    assert_eq!(
        gai.credits, 10_000,
        "no spend without a legal structure job"
    );
    assert!(gai.job.is_none());
}

// Run the movement clock as well as factory accounting. Hold the
// opposing yard for the duration so production is measured in isolation.
fn train_wave(
    ai: &mut Opponent,
    b: &mut Battle,
    rules: &Rules,
    meta: &mut HashMap<u32, UnitMeta>,
    next_id: &mut u32,
    frames: u32,
    income: u32,
) {
    // One controller owns each seat. The independent hunter would
    // otherwise divert recruits before the team can be dispatched.
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
    b.set_base_ai(true);
    assert!(b.status_set_invulnerable(1, frames + 1));
    let _ = configure_techno(b, 1, rules.get("GACNST").unwrap());
    for _ in 0..frames {
        b.tick();
        ai.tick(b, rules, meta, next_id, income);
    }
}

fn seed_allied_army_base(
    b: &mut Battle,
    rules: &Rules,
    meta: &mut HashMap<u32, UnitMeta>,
    next_id: &mut u32,
) {
    seed_enemy_building(b, rules, meta, next_id, "GAPOWR", (6, 2));
    seed_enemy_building(b, rules, meta, next_id, "GAREFN", (6, 5));
    seed_enemy_building(b, rules, meta, next_id, "GAPILE", (10, 2));
    seed_enemy_building(b, rules, meta, next_id, "GAWEAP", (10, 5));
}

#[test]
fn configured_team_uses_the_country_and_live_condition_past_the_first_48_rows() {
    let mut input = training_sections();
    let mut triggers = Vec::new();
    for i in 0..60 {
        let country = if i == 59 { "British" } else { "French" };
        let condition = format!("0100000003000000{}", "00".repeat(24));
        triggers.push((
            format!("trigger{i}"),
            format!("Patrol,Alpha,{country},1,1,GAPILE,{condition},70,1,100,1,0,1,0,<none>,0,1,0"),
        ));
    }
    triggers.push(("extra".into(), triggers.last().unwrap().1.clone()));
    input.insert("AITriggerTypes".into(), triggers);
    input.insert(
        "Alpha".into(),
        vec![
            ("TaskForce".into(), "Crew".into()),
            ("Max".into(), "1".into()),
        ],
    );
    input.insert("Crew".into(), vec![("0".into(), "2,E1".into())]);
    let rules = Rules::new(&input);
    assert_eq!(rules.skirmish_teams.len(), 61);
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    let mut ai = Opponent::new(10_000);
    ai.set_country("British");
    ai.refresh(&b, &rules, &meta);
    select_rival(&mut ai, &b);
    ai.advance_triggers(&mut b, &rules, &meta);
    assert!(ai.triggers.is_authored());
    assert_eq!(ai.triggers.active_desired(), None);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    ai.ai_clock += 5000;
    ai.refresh(&b, &rules, &meta);
    ai.advance_triggers(&mut b, &rules, &meta);
    assert_eq!(ai.triggers.active_desired(), Some(2));
    let mut other = Opponent::new(10_000);
    other.set_country("Germans");
    other.refresh(&b, &rules, &meta);
    select_rival(&mut other, &b);
    other.advance_triggers(&mut b, &rules, &meta);
    assert_eq!(other.triggers.active_desired(), None);

    let guard = spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next,
        "E1",
        (9, 10),
        SIDE_ENEMY,
    )
    .unwrap();
    let first = spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next,
        "E1",
        (10, 12),
        SIDE_ENEMY,
    )
    .unwrap();
    let second = spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next,
        "E1",
        (11, 12),
        SIDE_ENEMY,
    )
    .unwrap();
    ai.triggers.accept_delivery("E1", false, first);
    ai.triggers.accept_delivery("E1", false, first);
    assert_eq!(ai.triggers.active_produced(), 1);
    ai.triggers.accept_delivery("E1", false, second);
    assert!(!ai.triggers.eligible_for_assault(guard));
    assert!(b.power_damage(second, 1000, 1, SIDE_PLAYER, true) > 0);
    ai.advance_triggers(&mut b, &rules, &meta);
    assert_eq!(ai.triggers.active_produced(), 1);
    assert!(!ai.triggers.team_ready_to_attack(2));
    let replacement = spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next,
        "E1",
        (12, 13),
        SIDE_ENEMY,
    )
    .unwrap();
    ai.triggers.accept_delivery("E1", false, replacement);
    let mut share = StrategyShare::default();
    Opponent::prepare_strategy_share(&mut share, &b);
    assert!(ai.release_assault(&mut b, &rules, &meta, &share));
    assert!(b.order_idle(guard));
    assert!(!b.order_idle(first));
    assert!(!b.order_idle(replacement));
    ai.ai_clock += 5000;
    ai.advance_triggers(&mut b, &rules, &meta);
    assert_eq!(
        ai.triggers.active_desired(),
        None,
        "live team counts toward its Max"
    );
    for lost in [first, replacement] {
        assert!(b.power_damage(lost, 1000, 1, SIDE_PLAYER, true) > 0);
    }
    ai.ai_clock += 5000;
    ai.advance_triggers(&mut b, &rules, &meta);
    assert_eq!(ai.triggers.active_desired(), Some(2));
}

#[test]
fn radar_progression_obeys_country_restrictions_and_does_not_duplicate_buildup() {
    let mut input = training_sections();
    input.insert("AITriggerTypes".into(), Vec::new());
    input
        .get_mut("General")
        .unwrap()
        .push(("PrerequisiteRadar".into(), "GAAIRC,AMRADR".into()));
    for (id, slot, gate) in [
        ("GAAIRC", "5", "ForbiddenHouses"),
        ("AMRADR", "6", "RequiredHouses"),
    ] {
        input
            .get_mut("BuildingTypes")
            .unwrap()
            .push((slot.into(), id.into()));
        input.insert(
            id.into(),
            vec![
                ("Cost".into(), "1000".into()),
                ("TechLevel".into(), "3".into()),
                ("Prerequisite".into(), "GAREFN,GACNST".into()),
                ("Owner".into(), "British,French,Americans".into()),
                ("Strength".into(), "500".into()),
                (gate.into(), "Americans".into()),
            ],
        );
    }
    let rules = Rules::new(&input);
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    for (country, expected) in [("Americans", "AMRADR"), ("British", "GAAIRC")] {
        let mut ai = Opponent::new(3_000);
        ai.set_country(country);
        ai.refresh(&b, &rules, &meta);
        ai.expanding.push(expected.into());
        assert!(ai.expand_technology(&rules));
        assert!(ai.job.is_none());
        ai.expanding.clear();
        assert!(ai.expand_technology(&rules));
        assert_eq!(ai.job.as_ref().unwrap().type_id, expected);
    }
}

#[test]
fn empty_authored_table_does_not_create_a_default_wave() {
    let mut input = training_sections();
    input.insert("AITriggerTypes".into(), Vec::new());
    let rules = Rules::new(&input);
    let (mut b, meta, _) = skirmish_with_yards("GACNST", 1000);
    let mut ai = Opponent::new(10_000);
    ai.advance_triggers(&mut b, &rules, &meta);
    assert!(ai.triggers.is_authored());
    assert!(!ai.triggers.has_catalog());
    assert!(ai.triggers.active_desired().is_none());
}

#[test]
fn mixed_team_dispatches_its_manual_weapons_without_recruiting_idle_guards() {
    let mut input = training_sections();
    input
        .get_mut("E1")
        .unwrap()
        .push(("CanPassiveAcquire".into(), "no".into()));
    let condition = format!("0100000003000000{}", "00".repeat(24));
    input.insert(
        "AITriggerTypes".into(),
        vec![(
            "patrol".into(),
            format!("Patrol,Alpha,British,1,1,GAPILE,{condition},70,1,100,1,0,1,0,<none>,0,1,0"),
        )],
    );
    input.insert("Alpha".into(), vec![("TaskForce".into(), "Crew".into())]);
    input.insert(
        "Crew".into(),
        vec![("0".into(), "2,MTNK".into()), ("1".into(), "3,E1".into())],
    );
    let rules = Rules::new(&input);
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    let mut ai = Opponent::new(2000);
    ai.set_country("British");
    ai.refresh(&b, &rules, &meta);
    select_rival(&mut ai, &b);
    ai.advance_triggers(&mut b, &rules, &meta);
    assert!(ai.triggers.is_authored());
    let reserve = spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next,
        "E1",
        (13, 9),
        SIDE_ENEMY,
    )
    .unwrap();
    let mut team = vec![];
    for tid in ["MTNK", "MTNK", "E1", "E1", "E1"] {
        let id = spawn_named_near(
            &mut b,
            &rules,
            &mut meta,
            &mut next,
            tid,
            (13, 12),
            SIDE_ENEMY,
        )
        .unwrap();
        ai.triggers.accept_delivery(tid, false, id);
        team.push(id);
    }
    assert!(ai.triggers.team_ready_to_attack(5));
    let mut share = StrategyShare::default();
    Opponent::prepare_strategy_share(&mut share, &b);
    assert!(ai.release_assault(&mut b, &rules, &meta, &share));
    assert!(b.order_idle(reserve));
    assert!(team.iter().all(|&id| !b.order_idle(id)));
    for &id in &team[2..] {
        assert!(b.ai_team_attacking(SIDE_ENEMY, id, 1));
    }
}

#[test]
fn mixed_recruit_spends_exact_budget_on_the_requested_types() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next_id);
    let mut ai = Opponent::new(2_000);
    ai.refresh(&b, &rules, &meta);
    ai.advance_triggers(&mut b, &rules, &meta);
    for (index, expected) in ["MTNK", "MTNK", "E1", "E1", "E1"].into_iter().enumerate() {
        assert!(ai.try_queue_squad(&mut b, &rules, &meta, index as u32));
        let job = ai.job.as_ref().expect("queued a member");
        assert_eq!(job.type_id, expected);
        let frames = job.remaining;
        for _ in 0..frames {
            b.tick();
            ai.progress_job(&mut LiveBattle::new(
                &mut b,
                &rules,
                &mut meta,
                &mut next_id,
            ));
        }
        assert!(ai.job.is_none());
        assert_eq!(ai.triggers.active_produced(), index as u32 + 1);
        assert_eq!(ai.squad.need_len(), 0);
    }
    assert_eq!(ai.credits, 0);
    assert_eq!((ai.produced_inf, ai.produced_veh), (3, 2));
    assert!(ai.triggers.team_ready_to_attack(5));
    assert!(!ai.try_queue_squad(&mut b, &rules, &meta, 5));
}

#[test]
fn plan_nodes_and_lost_buildings_retain_the_first_and_last() {
    let mut ai = Opponent::new(1_000);
    for id in 1..=96 {
        ai.remember_plan_id(id);
        ai.threat.note_lost_building(id, 4, 1, 2);
    }
    assert_eq!(ai.plan_ids.len(), 96);
    assert_eq!((ai.plan_ids[0], ai.plan_ids[95]), (1, 96));
    for id in 1..=96 {
        assert_eq!(ai.threat.lost_building(), Some((id, 4, 1, 2)));
        ai.threat.clear_lost_building(id);
    }
}

#[test]
fn continues_waves_after_first_batch_and_replaces_lost_miner() {
    let mut rules = allied_rules();
    // Same one-miner budget as the single-seat production scenario.
    rules.harvesters_per_refinery = [1; 3];
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next_id);
    let mut ai = Opponent::new(12_000);
    select_rival(&mut ai, &b);
    train_wave(&mut ai, &mut b, &rules, &mut meta, &mut next_id, 6_000, 0);

    let combat = count_army(&b, &rules, &meta, SIDE_ENEMY);
    assert!(
        combat > WAVE_INF + WAVE_VEH,
        "after one 3+2 wave, counters must reset so later batches keep growing (got {combat}); \
             pending={:?}, wallet={}, units={:?}",
        ai.job.as_ref().map(|j| (&j.type_id, j.ready)),
        ai.credits,
        b.units()
    );
    assert!(
        enemy_has(&meta, &b, "CMIN"),
        "missing miner must be rebuilt from the war factory when affordable"
    );
    assert!(combat * 200 <= 12_000 - ai.credits);
    assert!(ai.credits < 12_000);
}

#[test]
fn income_funds_past_first_wave_dry_budget_does_not_overspend() {
    let mut rules = allied_rules();
    rules.harvesters_per_refinery = [1; 3];
    // One full batch: 3×E1(200) + 2×MTNK(700). Dry start covers that only.
    let wave_cost = WAVE_INF * 200 + WAVE_VEH * 700;
    let frames = 6_000u32;

    // Dry: no ore income — field at most the opening 3+2, never invent credits.
    let (mut dry_b, mut dry_meta, mut dry_id) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut dry_b, &rules, &mut dry_meta, &mut dry_id);
    let dry_hid = spawn_named_near(
        &mut dry_b,
        &rules,
        &mut dry_meta,
        &mut dry_id,
        "CMIN",
        (6, 5),
        SIDE_ENEMY,
    )
    .expect("miner");
    dry_b.set_worker(dry_hid, true);
    let mut dry_ai = Opponent::new(wave_cost);
    select_rival(&mut dry_ai, &dry_b);
    train_wave(
        &mut dry_ai,
        &mut dry_b,
        &rules,
        &mut dry_meta,
        &mut dry_id,
        frames,
        0,
    );
    let dry_combat = count_army(&dry_b, &rules, &dry_meta, SIDE_ENEMY);
    assert!(
        dry_combat <= WAVE_INF + WAVE_VEH,
        "without income must not exceed one 3+2 wave (got {dry_combat})"
    );
    assert_eq!(
        dry_combat,
        WAVE_INF + WAVE_VEH,
        "exact wave budget should complete the first batch"
    );
    assert!(
        dry_ai.credits <= wave_cost,
        "dry opponent must not invent credits"
    );
    assert_eq!(
        dry_b.credits(),
        10_000,
        "player ledger untouched on dry path"
    );

    // Wet: same opening funds plus a steady income drip (sufficient ore unload).
    let (mut wet_b, mut wet_meta, mut wet_id) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut wet_b, &rules, &mut wet_meta, &mut wet_id);
    let wet_hid = spawn_named_near(
        &mut wet_b,
        &rules,
        &mut wet_meta,
        &mut wet_id,
        "CMIN",
        (6, 5),
        SIDE_ENEMY,
    )
    .expect("miner");
    wet_b.set_worker(wet_hid, true);
    let mut wet_ai = Opponent::new(wave_cost);
    select_rival(&mut wet_ai, &wet_b);
    train_wave(
        &mut wet_ai,
        &mut wet_b,
        &rules,
        &mut wet_meta,
        &mut wet_id,
        frames,
        1,
    );
    let wet_combat = count_army(&wet_b, &rules, &wet_meta, SIDE_ENEMY);
    assert!(
        wet_combat > WAVE_INF + WAVE_VEH,
        "with income must continue past the first 3 infantry + 2 vehicles (got {wet_combat})"
    );
    assert!(wet_combat * 200 <= wave_cost + frames - wet_ai.credits);
    assert_eq!(
        wet_b.credits(),
        10_000,
        "player ledger untouched on wet path"
    );
    assert!(
        wet_ai.credits < wave_cost.saturating_add(frames),
        "income is spent on production rather than hoarded unused"
    );
}

#[test]
fn broke_budget_sends_partial_wave_without_inventing_credits() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next_id);
    // Seed a miner so production skips replenishment and burns the tiny budget on E1.
    let hid = spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next_id,
        "CMIN",
        (6, 5),
        SIDE_ENEMY,
    )
    .expect("miner");
    b.set_worker(hid, true);

    // Two riflemen only (200 each); cannot afford a third E1 or any MTNK.
    let start = 400u32;
    let mut ai = Opponent::new(start);
    select_rival(&mut ai, &b);
    train_wave(&mut ai, &mut b, &rules, &mut meta, &mut next_id, 3_000, 0);

    let e1 = b
        .units()
        .iter()
        .filter(|u| {
            u.side == SIDE_ENEMY
                && u.hp > 0
                && meta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "E1"))
        })
        .count();
    let tanks = b
        .units()
        .iter()
        .filter(|u| {
            u.side == SIDE_ENEMY
                && u.hp > 0
                && meta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "MTNK"))
        })
        .count();
    assert!(
        e1 >= 1,
        "partial infantry wave must still train while funded"
    );
    assert!(e1 <= 2, "must not overspend beyond the broke budget");
    assert_eq!(tanks, 0, "no tanks without ore / extra credits");
    assert!(
        ai.credits <= start,
        "opponent must never invent credits (start={start}, now={})",
        ai.credits
    );
    assert_eq!(
        b.credits(),
        10_000,
        "player ledger stays untouched under a broke enemy"
    );
    // Counters reset after the partial send so a later income drip can start a fresh batch.
    assert_eq!(ai.produced_inf, 0);
    assert_eq!(ai.produced_veh, 0);
    assert!(ai.job.is_none());
}

#[test]
fn soviet_yard_selects_faction_and_cancels_orphaned_structure_job() {
    let rules = soviet_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("NACNST", 1000);
    let mut ai = Opponent::new(10_000);
    // First plan should detect Soviet from NACNST and start NAPOWR.
    ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
    assert_eq!(ai.faction, 1);
    assert_eq!(ai.job.as_ref().map(|j| j.type_id.as_str()), Some("NAPOWR"));
    let job_cost = ai.job.as_ref().unwrap().cost;
    let credits_after_start = ai.credits;

    // Kill the yard with a scripted player shot so BuildingType disappears.
    let aid = next_id;
    let attacker = Unit {
        id: aid,
        side: SIDE_PLAYER,
        x: 6,
        y: 2,
        hp: 500,
        kind: KIND_VEHICLE,
    };
    assert!(b.reinforce_as(attacker, 0));
    next_id = next_id.saturating_add(1);
    meta.insert(
        aid,
        UnitMeta {
            type_id: Some("MTNK".into()),
            max_hp: Some(500),
            sight: Some(6),
        },
    );
    let _ = b.configure(
        aid,
        UnitSpec {
            max_hp: 500,
            range_256: 50_000,
            damage: 5_000,
            rof: 1,
            speed: 0,
            armor: 0,
            verses: [1000; 11],
            targets: 3,
            secondary: None,
        },
    );
    b.attack(&[aid], 2);
    for _ in 0..30 {
        b.tick();
        if b.units()
            .iter()
            .find(|u| u.id == 2)
            .map(|u| u.hp)
            .unwrap_or(0)
            <= 0
        {
            break;
        }
    }
    assert!(
        b.units()
            .iter()
            .find(|u| u.id == 2)
            .map(|u| u.hp <= 0)
            .unwrap_or(true),
        "yard must be destroyed for orphan test"
    );

    // Next AI tick must refund the orphaned structure job (no ghost completion).
    ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
    assert!(ai.job.is_none());
    assert_eq!(ai.credits, credits_after_start.saturating_add(job_cost));
    assert!(!enemy_has(&meta, &b, "NAPOWR"));
}

fn side_has(meta: &HashMap<u32, UnitMeta>, b: &Battle, side: u8, tid: &str) -> bool {
    b.units().iter().any(|u| {
        u.side == side
            && u.hp > 0
            && meta
                .get(&u.id)
                .and_then(|m| m.type_id.as_deref())
                .is_some_and(|t| eq_id(t, tid))
    })
}

fn dual_ai_field(
    allied: &Rules,
    soviet: &Rules,
) -> (Battle, HashMap<u32, UnitMeta>, u32, Opponent, Opponent) {
    const SIDE_B: u8 = 4;
    // Player + two CPU yards far apart so both can expand without auto-resolving.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 30,
            y: 30,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 2,
            y: 2,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 3,
            side: SIDE_B,
            x: 18,
            y: 2,
            hp: 1000,
            kind: KIND_BUILDING,
        },
    ];
    let mut b = Battle::new(32, 32, units, vec![false; 1024]);
    b.set_economy(10_000);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0), (SIDE_B, 0)]));
    let mut meta = HashMap::new();
    meta.insert(
        1,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    meta.insert(
        2,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    meta.insert(
        3,
        UnitMeta {
            type_id: Some("NACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    let _ = b.reserve_structure(1, 4, 4);
    let _ = b.reserve_structure(2, 4, 4);
    let _ = b.reserve_structure(3, 4, 4);
    let mut next_id = 4u32;
    // Side 1: full allied production base (no barracks → must rebuild own, not borrow #4).
    seed_side_building(&mut b, allied, &mut meta, &mut next_id, "GAPOWR", (6, 2), 1);
    seed_side_building(&mut b, allied, &mut meta, &mut next_id, "GAREFN", (6, 5), 1);
    seed_side_building(
        &mut b,
        allied,
        &mut meta,
        &mut next_id,
        "GAWEAP",
        (10, 2),
        1,
    );
    // Side 4: soviet power + barracks only — war factory belongs to the other AI.
    seed_side_building(
        &mut b,
        soviet,
        &mut meta,
        &mut next_id,
        "NAPOWR",
        (22, 2),
        SIDE_B,
    );
    seed_side_building(
        &mut b,
        soviet,
        &mut meta,
        &mut next_id,
        "NAHAND",
        (22, 5),
        SIDE_B,
    );

    let a = Opponent::for_side(5_000, 1, 2);
    let c = Opponent::for_side(5_000, SIDE_B, 2);
    (b, meta, next_id, a, c)
}

#[test]
fn for_side_matches_new_and_reports_side() {
    let legacy = Opponent::new(1_234);
    let wrapped = Opponent::for_side(1_234, SIDE_ENEMY, 2);
    assert_eq!(legacy.side(), SIDE_ENEMY);
    assert_eq!(wrapped.side(), SIDE_ENEMY);
    assert_eq!(legacy.credits, wrapped.credits);
    assert_eq!(legacy.level, wrapped.level);
    assert_eq!(legacy.ticks_since_plan, wrapped.ticks_since_plan);
    assert_eq!(Opponent::for_side(0, 4, 1).side(), 4);
    assert_eq!(Opponent::for_side(0, 4, 1).level, 1);
    assert_eq!(Opponent::for_side(0, 4, 9).level, 2);
}

/// Unset MultiplayerAICM → 0 grant; explicit percent applies once on pre-income wallet.
#[test]
fn opening_grant_default_zero_and_explicit_before_income() {
    let (mut b0, mut m0, mut n0) = skirmish_with_yards("GACNST", 1000);
    let (mut b1, mut m1, mut n1) = skirmish_with_yards("GACNST", 1000);
    let (mut b2, mut m2, mut n2) = skirmish_with_yards("GACNST", 1000);

    let rules_default = allied_rules();
    assert_eq!(
        rules_default.general.multiplayer_aicm,
        [0, 0, 0],
        "allied fixture must not invent a fixed AICM subsidy"
    );
    let mut rules_explicit = allied_rules();
    rules_explicit.general.multiplayer_aicm = [10, 0, 0];

    // Hard seat + unset AICM: no opening subsidy.
    let mut none = Opponent::for_side(10_000, SIDE_ENEMY, 3);
    none.tick(&mut b0, &rules_default, &mut m0, &mut n0, 0);
    assert!(none.strategy.opening_applied);

    // Hard seat + 10% AICM, no income.
    let mut granted = Opponent::for_side(10_000, SIDE_ENEMY, 3);
    granted.tick(&mut b1, &rules_explicit, &mut m1, &mut n1, 0);
    assert!(granted.strategy.opening_applied);
    assert_eq!(
        granted.credits().saturating_sub(none.credits()),
        1_000,
        "explicit 10% of opening 10000 must land once; production spend must match"
    );

    // Same explicit AICM but +5000 income on the grant tick: grant still on 10000.
    let mut with_income = Opponent::for_side(10_000, SIDE_ENEMY, 3);
    with_income.tick(&mut b2, &rules_explicit, &mut m2, &mut n2, 5_000);
    assert_eq!(
        with_income.credits().saturating_sub(granted.credits()),
        5_000,
        "income must not inflate the opening grant base"
    );

    // Repeat tick: no second grant.
    let mid = with_income.credits();
    with_income.tick(&mut b2, &rules_explicit, &mut m2, &mut n2, 0);
    assert!(
        with_income.credits() <= mid,
        "opening grant must not re-apply on later ticks"
    );
}

#[test]
fn two_ais_separate_budgets_and_cannot_borrow_foreign_factory() {
    let allied = allied_rules();
    let soviet = soviet_rules();
    let (mut b, mut meta, mut next_id, mut a, mut c) = dual_ai_field(&allied, &soviet);
    let start_a = a.credits;
    let start_c = c.credits;

    // Side 1 has weap but no barracks → rebuilds GAPILE from own yard, not side 4 barracks.
    drive(&mut a, &mut b, &allied, &mut meta, &mut next_id, 2_500);
    assert!(
        side_has(&meta, &b, 1, "GAPILE"),
        "side 1 must rebuild its own barracks"
    );
    assert!(
        !side_has(&meta, &b, 4, "GAPILE"),
        "allied barracks must not appear under the soviet seat"
    );
    assert!(a.credits < start_a);
    // Separate ledgers: A spend never moves C credits (assert before C spends its own).
    assert_eq!(c.credits, start_c);

    // A and C may both reach 0 after their own spends — compare ledgers across drives,
    // not final equality. Record A before C runs; C must not touch A's balance.
    let a_before_c = a.credits;
    let side4_htnk = |meta: &HashMap<u32, UnitMeta>, b: &Battle| {
        b.units()
            .iter()
            .filter(|u| {
                u.side == 4
                    && u.hp > 0
                    && meta
                        .get(&u.id)
                        .and_then(|m| m.type_id.as_deref())
                        .is_some_and(|t| eq_id(t, "HTNK"))
            })
            .count()
    };
    // Side 4 has barracks but no war factory — reject HTNK while lacking own NAWEAP.
    for _ in 0..2_500 {
        let tanks_before = side4_htnk(&meta, &b);
        c.tick(&mut b, &soviet, &mut meta, &mut next_id, 0);
        if !side_has(&meta, &b, 4, "NAWEAP") {
            assert_eq!(
                tanks_before,
                side4_htnk(&meta, &b),
                "side 4 must not borrow the other AI war factory"
            );
        }
    }
    assert_eq!(
        a.credits, a_before_c,
        "driving C must leave A's ledger unchanged"
    );
    assert!(c.credits < start_c, "side 4 must spend from its own ledger");
}

#[test]
fn two_ais_same_or_different_faction_and_spawn_own_side() {
    let allied = allied_rules();
    let soviet = soviet_rules();
    // Different countries via yards in dual_ai_field.
    let (mut b, mut meta, mut next_id, mut a, mut c) = dual_ai_field(&allied, &soviet);
    a.tick(&mut b, &allied, &mut meta, &mut next_id, 0);
    c.tick(&mut b, &soviet, &mut meta, &mut next_id, 0);
    assert_eq!(a.faction, 0, "GACNST → allied");
    assert_eq!(c.faction, 1, "NACNST → soviet");

    // Same country: second CPU also uses an allied yard.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 28,
            y: 28,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 2,
            side: 1,
            x: 2,
            y: 2,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 3,
            side: 4,
            x: 16,
            y: 2,
            hp: 1000,
            kind: KIND_BUILDING,
        },
    ];
    let mut same = Battle::new(32, 32, units, vec![false; 1024]);
    same.set_economy(10_000);
    assert!(same.set_skirmish_teams(&[(0, 0), (1, 0), (4, 0)]));
    let mut smeta = HashMap::new();
    smeta.insert(
        1,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    smeta.insert(
        2,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    smeta.insert(
        3,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    let _ = same.reserve_structure(1, 4, 4);
    let _ = same.reserve_structure(2, 4, 4);
    let _ = same.reserve_structure(3, 4, 4);
    let mut sid = 4u32;
    seed_side_building(
        &mut same,
        &allied,
        &mut smeta,
        &mut sid,
        "GAPOWR",
        (6, 2),
        1,
    );
    seed_side_building(
        &mut same,
        &allied,
        &mut smeta,
        &mut sid,
        "GAREFN",
        (6, 5),
        1,
    );
    seed_side_building(
        &mut same,
        &allied,
        &mut smeta,
        &mut sid,
        "GAPILE",
        (10, 2),
        1,
    );
    seed_side_building(
        &mut same,
        &allied,
        &mut smeta,
        &mut sid,
        "GAWEAP",
        (10, 5),
        1,
    );
    seed_side_building(
        &mut same,
        &allied,
        &mut smeta,
        &mut sid,
        "GAPOWR",
        (20, 2),
        4,
    );
    seed_side_building(
        &mut same,
        &allied,
        &mut smeta,
        &mut sid,
        "GAREFN",
        (20, 5),
        4,
    );
    seed_side_building(
        &mut same,
        &allied,
        &mut smeta,
        &mut sid,
        "GAPILE",
        (24, 2),
        4,
    );
    seed_side_building(
        &mut same,
        &allied,
        &mut smeta,
        &mut sid,
        "GAWEAP",
        (24, 5),
        4,
    );
    let hid1 = spawn_named_near(&mut same, &allied, &mut smeta, &mut sid, "CMIN", (6, 5), 1)
        .expect("miner1");
    let hid4 = spawn_named_near(&mut same, &allied, &mut smeta, &mut sid, "CMIN", (20, 5), 4)
        .expect("miner4");
    same.set_worker(hid1, true);
    same.set_worker(hid4, true);

    let mut a2 = Opponent::for_side(4_000, 1, 2);
    let mut c2 = Opponent::for_side(4_000, 4, 2);
    a2.tick(&mut same, &allied, &mut smeta, &mut sid, 0);
    c2.tick(&mut same, &allied, &mut smeta, &mut sid, 0);
    assert_eq!(a2.faction, 0);
    assert_eq!(c2.faction, 0);

    drive(&mut a2, &mut same, &allied, &mut smeta, &mut sid, 3_000);
    drive(&mut c2, &mut same, &allied, &mut smeta, &mut sid, 3_000);
    let e1_side1 = same
        .units()
        .iter()
        .filter(|u| {
            u.side == 1
                && u.hp > 0
                && smeta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "E1"))
        })
        .count();
    let e1_side4 = same
        .units()
        .iter()
        .filter(|u| {
            u.side == 4
                && u.hp > 0
                && smeta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "E1"))
        })
        .count();
    assert!(e1_side1 >= 1, "side 1 must own its trained infantry");
    assert!(e1_side4 >= 1, "side 4 must own its trained infantry");
    assert!(
        !same.units().iter().any(|u| {
            u.hp > 0
                && smeta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "E1"))
                && u.side != 1
                && u.side != 4
                && u.side != SIDE_PLAYER
        }),
        "new infantry must not leak onto foreign sides"
    );
}

fn recover(
    ai: &mut Opponent,
    b: &mut Battle,
    rules: &Rules,
    meta: &mut HashMap<u32, UnitMeta>,
) -> bool {
    let economy = ai.economy(rules, ore_fleet(b, rules, meta, ai.side));
    ai.recover_economy_sales(economy, b, rules, meta)
}

#[test]
fn miner_recovery_accounts_for_refunds_only_after_selling() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    let mut ai = Opponent::for_side(1_400, SIDE_ENEMY, 2);
    ai.refresh(&b, &rules, &meta);
    ai.plan_ids = (3..next).collect();
    assert!(ai.try_start(&rules, "E1"));
    // Reproduce a progressive production charge with the last miner lost.
    ai.job.as_mut().unwrap().paid = 130;
    ai.credits = 1_270;
    assert!(!ai.economy_viable(
        &b,
        &rules,
        ai.economy(&rules, ore_fleet(&b, &rules, &meta, ai.side))
    ));
    recover(&mut ai, &mut b, &rules, &mut meta);
    assert!(meta.contains_key(&2), "the construction yard was sold");
    assert_eq!(ai.job.as_ref().unwrap().type_id, "CMIN");
    assert_eq!(ai.credits + ai.job.as_ref().unwrap().paid, 1_900);
    assert_eq!(ai.plan_ids, [3, 4, 6]);
    ai.job.as_mut().unwrap().remaining = 12;
    recover(&mut ai, &mut b, &rules, &mut meta);
    assert_eq!(ai.job.as_ref().unwrap().remaining, 12);
    assert_eq!(ai.plan_ids, [3, 4, 6]);
}

#[test]
fn miner_recovery_preserves_an_unplanned_yard_and_the_only_factory() {
    for (initial, wallet, plan, started, hunt) in [
        (0, 1300, vec![4, 6], false, true),
        (900, 1400, vec![3, 4, 6], true, false),
        (1000, 1500, vec![3, 4, 6], true, false),
        (1400, 1400, vec![3, 4, 6, 5], false, false),
    ] {
        let rules = allied_rules();
        let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
        seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
        let mut ai = Opponent::for_side(initial, SIDE_ENEMY, 2);
        ai.refresh(&b, &rules, &meta);
        ai.plan_ids = vec![3, 4, 6, 5];
        assert_eq!(recover(&mut ai, &mut b, &rules, &mut meta), hunt);
        assert!(meta.contains_key(&2) && meta.contains_key(&4) && meta.contains_key(&6));
        assert_eq!(ai.plan_ids, plan);
        assert_eq!(
            ai.job.as_ref().map(|j| j.type_id.as_str()),
            started.then_some("CMIN")
        );
        assert_eq!(ai.credits + ai.job.as_ref().map_or(0, |j| j.paid), wallet);
    }
}

#[test]
fn recovery_preserves_a_miner_when_the_remaining_balance_is_funded() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    let mut ai = Opponent::for_side(1_400, SIDE_ENEMY, 2);
    ai.refresh(&b, &rules, &meta);
    ai.plan_ids = (3..next).collect();
    assert!(ai.try_start(&rules, "CMIN"));
    let job = ai.job.as_mut().unwrap();
    job.paid = 900;
    job.remaining = 45;
    ai.credits = 500;
    recover(&mut ai, &mut b, &rules, &mut meta);
    assert_eq!(ai.credits, 500);
    assert_eq!(ai.plan_ids, [3, 4, 5, 6]);
    let job = ai.job.unwrap();
    assert_eq!((job.paid, job.remaining), (900, 45));
}

#[test]
fn planted_charge_rejects_liquidation_until_disarmed() {
    let rules = allied_rules();
    let (mut b, meta, next) = skirmish_with_yards("GACNST", 1000);
    let planter = Unit {
        id: next,
        side: SIDE_PLAYER,
        kind: KIND_INFANTRY,
        hp: 100,
        x: 1,
        y: 2,
    };
    assert!(b.reinforce_as(planter, 0));
    assert!(b.configure_c4(next, Some(10), false));
    assert!(b.configure_c4(2, None, true));
    b.attack(&[next], 2);
    b.tick();
    assert!(b.charged(2));
    let mut ai = Opponent::for_side(0, SIDE_ENEMY, 2);
    ai.liquidate_buildings(&mut b, &rules, &meta);
    assert!(ai.liquidation_sales.is_empty());
    assert!(b.buildup(2).is_none());
    assert!(b.clear_charge(2));
    ai.liquidate_buildings(&mut b, &rules, &meta);
    ai.liquidate_buildings(&mut b, &rules, &meta);
    assert_eq!(ai.liquidation_sales.len(), 1);
    assert_eq!(ai.liquidation_sales[0].id, 2);
}

#[test]
fn recovery_waits_for_a_free_miner_and_preserves_liquidation() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    let mut ai = Opponent::for_side(1_000, SIDE_ENEMY, 2);
    ai.refresh(&b, &rules, &meta);
    ai.plan_ids = (3..next).collect();
    ai.pending_free.push(4);
    recover(&mut ai, &mut b, &rules, &mut meta);
    assert_eq!(ai.credits, 1_000);
    assert!(ai.job.is_none());
    assert_eq!(ai.plan_ids, [3, 4, 5, 6]);
    ai.liquidate_buildings(&mut b, &rules, &meta);
    assert!(ai.liquidation_sales.iter().map(|sale| sale.id).eq(2..next));
    assert!((2..next).all(|id| meta.contains_key(&id) && b.buildup(id).is_some()));
    assert_eq!(ai.credits, 1_000);
}

#[test]
fn recovery_keeps_the_last_prerequisite() {
    let mut input = training_sections();
    input
        .get_mut("CMIN")
        .unwrap()
        .push(("Prerequisite".into(), "GAPILE".into()));
    let rules = Rules::new(&input);
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    let mut ai = Opponent::for_side(1_000, SIDE_ENEMY, 2);
    ai.refresh(&b, &rules, &meta);
    ai.plan_ids = vec![5];
    recover(&mut ai, &mut b, &rules, &mut meta);
    assert!(meta.contains_key(&5));
    assert_eq!(ai.credits, 1_000);
    assert!(ai.job.is_none());
}

#[test]
fn emergency_recovery_does_not_use_normal_harvester_quotas() {
    for (level, quota) in [(1, "2"), (2, "0")] {
        let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
        assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
        seed_allied_army_base(&mut b, &allied_rules(), &mut meta, &mut next);
        let mut input = training_sections();
        input.insert("IQ".into(), vec![("Harvester".into(), "2".into())]);
        input
            .get_mut("General")
            .unwrap()
            .push(("HarvestersPerRefinery".into(), quota.into()));
        let rules = Rules::new(&input);
        let mut ai = Opponent::for_side(1_000, SIDE_ENEMY, level);
        ai.bind_rules(&rules);
        ai.refresh(&b, &rules, &meta);
        ai.plan_ids = (3..next).collect();
        recover(&mut ai, &mut b, &rules, &mut meta);
        assert_eq!(ai.plan_ids, [3, 4, 6]);
        assert_eq!(ai.job.as_ref().unwrap().type_id, "CMIN");
    }
}

#[test]
fn production_capacity_matches_individual_checks_across_ownership_changes() {
    let mut input = training_sections();
    input
        .get_mut("BuildingTypes")
        .unwrap()
        .extend([("5".into(), "PORT".into()), ("6".into(), "AIRFIELD".into())]);
    input.insert(
        "PORT".into(),
        vec![
            ("Factory".into(), "UnitType".into()),
            ("WaterBound".into(), "yes".into()),
        ],
    );
    input.insert(
        "AIRFIELD".into(),
        vec![("Factory".into(), "AircraftType".into())],
    );
    for planned in [false, true] {
        if planned {
            input
                .get_mut("AI")
                .unwrap()
                .push(("BuildConst".into(), "GACNST".into()));
        }
        let rules = Rules::new(&input);
        assert_eq!(rules.ai_plan.is_some(), planned);
        let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
        b.set_campaign(true);
        seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
        seed_enemy_building(&mut b, &rules, &mut meta, &mut next, "GAWEAP", (18, 12));
        seed_enemy_building(&mut b, &rules, &mut meta, &mut next, "PORT", (22, 12));
        seed_enemy_building(&mut b, &rules, &mut meta, &mut next, "AIRFIELD", (18, 18));
        let mut ai = Opponent::new(10_000);
        let mut check = |b: &Battle| {
            ai.refresh(b, &rules, &meta);
            // Recount each class from the live roster. Without a build plan
            // each owned type contributes once, even for duplicate plants.
            let mut rows: Vec<_> = b
                .units()
                .iter()
                .filter(|u| u.hp > 0 && u.kind == KIND_BUILDING && u.side == SIDE_ENEMY)
                .filter_map(|u| rules.get(meta[&u.id].type_id.as_deref()?))
                .collect();
            if !planned {
                rows.sort_unstable_by_key(|t| t.index);
                rows.dedup_by_key(|t| t.index);
            }
            for slot in [P_BUILDING, P_INFANTRY, P_WAR, P_SHIP, P_AIR] {
                let count = rows
                    .iter()
                    .filter(|t| producer_slot(t) == Some(slot))
                    .count();
                assert_eq!(ai.factory_count(slot), count as u32);
            }
            let land = |kind: &str| {
                rows.iter()
                    .any(|t| !t.water_bound && eq_id(&t.factory, kind))
            };
            assert_eq!(ai.capacity.building, land("BuildingType"));
            assert_eq!(ai.capacity.infantry, land("InfantryType"));
            assert_eq!(ai.capacity.vehicle, land("UnitType"));
            assert_eq!(ai.capacity.yard, rows.iter().any(|t| t.construction_yard));
        };
        check(&b);
        // Losing both ground factories must not promote a shipyard to one.
        let lost = [2, 5, 6, 7];
        assert_eq!(b.scenario_transfer(&lost, SIDE_PLAYER), lost);
        check(&b);
        assert_eq!(b.scenario_transfer(&lost, SIDE_ENEMY), lost);
        check(&b);
    }
}

#[test]
fn recovery_can_sell_a_redundant_producer_but_not_the_last_one() {
    let mut input = training_sections();
    input.get_mut("AI").unwrap().extend([
        ("BuildConst".into(), "GACNST".into()),
        ("BuildPower".into(), "GAPOWR".into()),
        ("BuildWeapons".into(), "GAWEAP".into()),
        ("BuildBarracks".into(), "GAPILE".into()),
    ]);
    let rules = Rules::new(&input);
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next, "GAWEAP", (18, 12));
    let mut ai = Opponent::for_side(0, SIDE_ENEMY, 2);
    ai.refresh(&b, &rules, &meta);
    ai.plan_ids = (3..next).collect();
    assert_eq!(ai.factory_count(P_WAR), 2);
    recover(&mut ai, &mut b, &rules, &mut meta);
    assert_eq!(ai.factory_count(P_WAR), 1);
    assert_eq!(ai.plan_ids, [3, 4, 5, 6]);
    assert_eq!(ai.credits, 600);
    assert_eq!(
        ai.mobiles[usize::from(KIND_VEHICLE)]
            .as_ref()
            .unwrap()
            .type_id,
        "CMIN"
    );
}

#[test]
fn recovery_refunds_all_factories_after_the_sale() {
    let mut input = training_sections();
    input.get_mut("AI").unwrap().extend([
        ("BuildConst".into(), "GACNST".into()),
        ("BuildPower".into(), "GAPOWR".into()),
        ("BuildWeapons".into(), "GAWEAP".into()),
        ("BuildBarracks".into(), "GAPILE".into()),
    ]);
    let rules = Rules::new(&input);
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    let mut ai = Opponent::for_side(2_400, SIDE_ENEMY, 2);
    ai.refresh(&b, &rules, &meta);
    ai.plan_ids = (3..next).collect();
    assert!(production::separate_lanes(&rules));
    assert!(ai.try_start(&rules, "GAPOWR"));
    assert!(ai.try_start(&rules, "E1"));
    assert!(ai.try_start(&rules, "MTNK"));
    assert_eq!(ai.credits, 700);
    recover(&mut ai, &mut b, &rules, &mut meta);
    assert_eq!(ai.credits, 2_300);
    assert_eq!(ai.plan_ids, [4, 6]);
    assert!(ai.job.is_none());
    assert!(ai.mobiles[usize::from(KIND_INFANTRY)].is_none());
    let replacement = ai.mobiles[usize::from(KIND_VEHICLE)].as_mut().unwrap();
    assert_eq!(replacement.type_id, "CMIN");
    replacement.remaining = 12;
    recover(&mut ai, &mut b, &rules, &mut meta);
    assert_eq!(
        ai.mobiles[usize::from(KIND_VEHICLE)]
            .as_ref()
            .unwrap()
            .remaining,
        12
    );
    assert_eq!(ai.credits, 2_300);
}

#[test]
fn ra2_scalar_quota_replaces_and_tops_up_while_other_miners_work() {
    let mut input = training_sections();
    let general = input.get_mut("General").unwrap();
    general
        .iter_mut()
        .find(|(k, _)| k == "HarvestersPerRefinery")
        .unwrap()
        .1 = "2".into();
    input.insert("IQ".into(), vec![("Harvester".into(), "2".into())]);
    let rules = Rules::new(&input);
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    let can_queue = |b: &Battle, meta: &HashMap<u32, UnitMeta>, level| {
        let mut ai = Opponent::for_side(5_000, SIDE_ENEMY, level);
        ai.bind_rules(&rules);
        ai.refresh(b, &rules, meta);
        ai.try_queue_economy_harvester(&rules, ore_fleet(b, &rules, meta, ai.side))
    };
    assert!(can_queue(&b, &meta, 2), "replace a destroyed miner");
    let first = spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next,
        "CMIN",
        (14, 8),
        SIDE_ENEMY,
    )
    .unwrap();
    for level in 1..=3 {
        assert!(
            can_queue(&b, &meta, level),
            "one free miner does not fill the quota"
        );
    }
    b.ai_move_for(SIDE_ENEMY, &[first], 20, 8);
    assert!(can_queue(&b, &meta, 2), "a working miner changes nothing");
    spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next,
        "CMIN",
        (14, 9),
        SIDE_ENEMY,
    )
    .unwrap();
    assert!(!can_queue(&b, &meta, 2), "two already serve this refinery");
}

#[test]
fn configured_skirmish_queues_harvesters_to_difficulty_quota() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next_id);
    // One living resource destination, hard row → want 2 gatherers; none present yet.
    let fleet = ore_fleet(&b, &rules, &meta, SIDE_ENEMY);
    assert_eq!((fleet.refineries, fleet.gatherers), (1, 0));

    let mut ai = Opponent::for_side(5_000, SIDE_ENEMY, 3);
    ai.refresh(&b, &rules, &meta);
    assert_eq!(ai.faction, 0);
    assert!(rules.standard_miner_for(ai.faction).is_some());
    assert!(rules.buildable_refinery_for(ai.faction).is_some());
    assert!(ai.can_afford(&rules, "CMIN"));
    assert!(ai.try_queue_economy_harvester(&rules, ore_fleet(&b, &rules, &meta, ai.side)));
    assert_eq!(ai.job.as_ref().map(|j| j.type_id.as_str()), Some("CMIN"));

    // One search in vain ends the replacements for good.
    let mut ai = Opponent::for_side(5_000, SIDE_ENEMY, 3);
    ai.refresh(&b, &rules, &meta);
    ai.note_ore_shortage(&b, &rules, &meta);
    assert!(!ai.try_queue_economy_harvester(&rules, ore_fleet(&b, &rules, &meta, ai.side)));
}

#[test]
fn gatherer_order_waits_for_a_war_factory_and_survives_the_free_harvester() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next, "GAREFN", (6, 5));
    // The quota of an easy opponent is one harvester for one refinery.
    let mut ai = Opponent::for_side(5_000, SIDE_ENEMY, 1);
    ai.refresh(&b, &rules, &meta);
    assert!(!ai.try_queue_economy_harvester(&rules, ore_fleet(&b, &rules, &meta, ai.side)));
    spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next,
        "CMIN",
        (14, 8),
        SIDE_ENEMY,
    )
    .unwrap();
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next, "GAPILE", (10, 2));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next, "GAWEAP", (10, 5));
    ai.refresh(&b, &rules, &meta);
    assert!(ai.try_queue_economy_harvester(&rules, ore_fleet(&b, &rules, &meta, ai.side)));
    assert_eq!(ai.job.take().unwrap().type_id, "CMIN");
    assert!(!ai.try_queue_economy_harvester(&rules, ore_fleet(&b, &rules, &meta, ai.side)));
}

#[test]
fn try_start_debits_full_cost_once_at_queue() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next_id);
    let start = 1_000u32;
    let mut ai = Opponent::new(start);
    ai.refresh(&b, &rules, &meta);
    assert!(ai.try_start(&rules, "E1"));
    // Temporary one-shot debit: full Techno.cost leaves the ledger immediately.
    assert_eq!(ai.credits, start - 200);
    assert_eq!(ai.job.as_ref().map(|j| j.cost), Some(200));
    assert_eq!(ai.job.as_ref().map(|j| j.type_id.as_str()), Some("E1"));
    // Second start blocked while the job is open — credits stay at the post-debit balance.
    assert!(!ai.try_start(&rules, "E1"));
    assert_eq!(ai.credits, start - 200);
}

#[test]
fn issue_attack_follows_selected_enemy_not_nearest_any_hostile() {
    let rules = allied_rules();
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 28,
            y: 28,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 2,
            side: 1,
            x: 2,
            y: 2,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 3,
            side: 4,
            x: 8,
            y: 2,
            hp: 500,
            kind: KIND_VEHICLE,
        },
        Unit {
            id: 4,
            side: 1,
            x: 4,
            y: 2,
            hp: 300,
            kind: KIND_VEHICLE,
        },
    ];
    let mut b = Battle::new(32, 32, units, vec![false; 1024]);
    b.set_economy(10_000);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0), (4, 0)]));
    assert!(b.hostile(1, 4));
    assert!(b.hostile(1, 0));
    let mut meta = HashMap::new();
    meta.insert(
        1,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    meta.insert(
        2,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    meta.insert(
        3,
        UnitMeta {
            type_id: Some("MTNK".into()),
            max_hp: Some(500),
            sight: Some(6),
        },
    );
    meta.insert(
        4,
        UnitMeta {
            type_id: Some("MTNK".into()),
            max_hp: Some(300),
            sight: Some(6),
        },
    );
    let _ = b.reserve_structure(1, 4, 4);
    let _ = b.reserve_structure(2, 4, 4);
    let _ = b.configure(
        3,
        UnitSpec {
            max_hp: 500,
            range_256: 1,
            damage: 1,
            rof: 30,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            targets: 3,
            secondary: None,
        },
    );
    let _ = b.configure(
        4,
        UnitSpec {
            max_hp: 300,
            range_256: 1,
            damage: 1,
            rof: 30,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            targets: 3,
            secondary: None,
        },
    );
    assert!(b.order_idle(4), "attacker must start idle");

    let mut ai = Opponent::for_side(0, 1, 2);
    let mut share = StrategyShare::default();
    Opponent::prepare_strategy_share(&mut share, &b);
    // No rival yet → no nearest-any-side rush.
    ai.produced_veh = 1;
    assert!(!ai.release_assault(&mut b, &rules, &meta, &share));
    assert_eq!(ai.produced_veh, 1);
    assert!(
        b.order_idle(4),
        "idle army must hold without a selected enemy"
    );

    // Anger toward the nearer AI seat → wave targets that house only.
    ai.threat.add_anger(4, 5);
    ai.threat.rescan_indexed(&b, 1, None);
    assert_eq!(ai.threat.enemy(), Some(4));
    assert!(ai.release_assault(&mut b, &rules, &meta, &share));
    assert_eq!(ai.produced_veh, 0);
    assert!(
        !b.order_idle(4),
        "wave move must commit toward the selected enemy seat"
    );
}

#[test]
fn busy_factory_keeps_producing_while_a_guard_defends_an_outlying_refinery() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next);
    let refinery = next;
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next, "GAREFN", (18, 14));
    let mut tank = |side, cell, range| {
        let id =
            spawn_named_near(&mut b, &rules, &mut meta, &mut next, "MTNK", cell, side).unwrap();
        assert!(b.configure(
            id,
            UnitSpec {
                max_hp: 300,
                range_256: range * 256,
                damage: 1,
                rof: 30,
                speed: 4,
                armor: 0,
                verses: [1000; 11],
                targets: 1,
                secondary: None,
            }
        ));
        id
    };
    let guard = tank(SIDE_ENEMY, (15, 13), 1);
    let air = tank(SIDE_PLAYER, (19, 12), 7);
    let raider = tank(SIDE_PLAYER, (23, 13), 7);
    assert!(b.set_mobility(air, rera21_sim::battle::MOBILITY_FLY));
    assert!(b.set_air_height(air, 512));
    assert_eq!(b.response_distance(SIDE_ENEMY, guard, air), None);
    let mut ai = Opponent::new(5000);
    ai.refresh(&b, &rules, &meta);
    assert!(ai.try_start(&rules, "MTNK"));
    let remaining = ai.job.as_ref().unwrap().remaining;
    b.attack(&[air, raider], refinery);
    let mut fired = [false; 2];
    for _ in 0..90 {
        b.tick();
        for &(victim, _, _, source, _, damage) in b.settled_wounds() {
            if victim == refinery && damage > 0 {
                fired[0] |= source == air;
                fired[1] |= source == raider;
            }
        }
        ai.tick(&mut b, &rules, &mut meta, &mut next, 0);
        if fired == [true, true] {
            break;
        }
    }
    assert_eq!(fired, [true, true]);
    assert!(b.ai_team_attacking(SIDE_ENEMY, guard, raider));
    let job = ai.job.as_ref().unwrap();
    assert_eq!(job.type_id, "MTNK");
    assert!(job.remaining < remaining);
}

#[test]
fn base_defense_tracks_the_actual_firer_independently_of_wave_planning() {
    let rules = allied_rules();
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 20,
            y: 20,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 2,
            side: 1,
            x: 4,
            y: 4,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 10,
            y: 4,
            hp: 400,
            kind: KIND_VEHICLE,
        },
        Unit {
            id: 4,
            side: 1,
            x: 3,
            y: 4,
            hp: 300,
            kind: KIND_VEHICLE,
        },
    ];
    let mut b = Battle::new(32, 32, units, vec![false; 1024]);
    b.set_economy(10_000);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
    let mut meta = HashMap::new();
    for (id, tid, hp) in [
        (1u32, "GACNST", 1000),
        (2, "GACNST", 1000),
        (3, "MTNK", 400),
        (4, "MTNK", 300),
    ] {
        meta.insert(
            id,
            UnitMeta {
                type_id: Some(tid.into()),
                max_hp: Some(hp),
                sight: Some(4),
            },
        );
    }
    let _ = b.configure(
        3,
        UnitSpec {
            max_hp: 400,
            range_256: 7 * 256,
            damage: 1,
            rof: 30,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            targets: 3,
            secondary: None,
        },
    );
    let _ = b.configure(
        4,
        UnitSpec {
            max_hp: 300,
            range_256: 256,
            damage: 1,
            rof: 30,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            targets: 3,
            secondary: None,
        },
    );
    assert!(b.order_idle(4));
    let mut ai = Opponent::for_side(0, 1, 2);
    let mut share = StrategyShare::default();
    Opponent::prepare_strategy_share(&mut share, &b);
    assert!(ai.threat.enemy().is_none());
    ai.issue_attack(&mut b, &rules, &meta, &share);
    assert!(b.order_idle(4), "proximity alone does not call for rescue");
    b.attack(&[3], 2);
    let mut next_id = 5;
    for _ in 0..90 {
        b.tick();
        let hit = b
            .settled_wounds()
            .iter()
            .any(|&(victim, side, kind, firer, _, damage)| {
                (victim, side, kind, firer) == (2, 1, KIND_BUILDING, 3) && damage > 0
            });
        assert!(
            b.order_idle(4),
            "a distant guard should not anticipate the hit"
        );
        ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
        if hit {
            break;
        }
    }
    assert!(
        live_unit(&b, 2).unwrap().hp < 1000,
        "the building must actually take damage"
    );
    assert!(
        b.ai_team_attacking(1, 4, 3),
        "damage must dispatch a defender even without an assault"
    );
}

#[test]
fn combat_wounds_drive_anger_and_building_attack_latch() {
    let rules = allied_rules();
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 10,
            y: 10,
            hp: 500,
            kind: KIND_VEHICLE,
        },
        Unit {
            id: 2,
            side: 1,
            x: 2,
            y: 2,
            hp: 1000,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 3,
            side: 4,
            x: 8,
            y: 2,
            hp: 400,
            kind: KIND_VEHICLE,
        },
    ];
    let mut b = Battle::new(32, 32, units, vec![false; 1024]);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0), (4, 0)]));
    let mut meta = HashMap::new();
    meta.insert(
        2,
        UnitMeta {
            type_id: Some("GACNST".into()),
            max_hp: Some(1000),
            sight: Some(4),
        },
    );
    // Synthetic wound packet path: note_damage + building latch mirror apply_combat_wounds.
    let mut ai = Opponent::for_side(5_000, 1, 2);
    ai.note_damage(4, 200, 1000, 3000);
    ai.strategy.note_building_attack(b.tick_count(), 4);
    ai.threat.rescan_indexed(&b, 1, None);
    assert_eq!(ai.threat.enemy(), Some(4));
    assert_eq!(ai.strategy.last_attacker_side, 4);
    assert!(ai.threat.anger_of(4) > 0);
    let _ = (rules, meta);
}

#[test]
fn production_mode_flips_after_building_exit() {
    let mut ai = Opponent::for_side(5_000, 1, 2);
    assert!(!ai.strategy.production.prioritize_units());
    // Below cutoff + building exit → units-first.
    ai.credits = 100;
    let (mut b, _, _) = skirmish_with_yards("GACNST", 1000);
    ai.note_production_exit(&mut b, true);
    assert!(ai.strategy.production.prioritize_units());
}

#[test]
fn reusable_ownership_names_keep_sort_and_case_semantics() {
    let mut names = Vec::new();
    for ids in [
        &["GAWEAP", "GACNST", "GACNST", "GAPOWR", "gapowr", "GAPOWR"][..],
        &["GACNST", "GACNST", "gacnst", "GAPILE"],
        &["GAPILE"],
        &[],
    ] {
        let mut expected = ids.to_vec();
        expected.sort();
        expected.dedup_by(|a, b| eq_id(a, b));
        for _ in 0..2 {
            let mut used = 0;
            for id in ids {
                record_name(&mut names, &mut used, id);
            }
            names.truncate(used);
            names.dedup_by(|a, b| eq_id(a, b));
            assert_eq!(names, expected);
        }
    }
}

#[test]
fn planning_balances_large_rosters_without_delaying_the_opening_or_changing_small_games() {
    use rera21_profiles::seats::{
        CLASSIC_MAX_SEATS, ONLINE_INITIAL_SEATS, SOLO_MAX_SEATS, side_for_row,
    };

    for seats in [
        CLASSIC_MAX_SEATS,
        CLASSIC_MAX_SEATS + 1,
        ONLINE_INITIAL_SEATS,
        SOLO_MAX_SEATS,
    ] {
        let mut ais: Vec<_> = (1..seats)
            .rev()
            .map(|row| Opponent::for_side(10_000, side_for_row(row).unwrap(), 2))
            .collect();
        Opponent::set_plan_order(&mut ais, seats);
        assert!(ais.windows(2).all(|w| w[0].side < w[1].side));
        for ai in &ais {
            for tick in 1..2 * SKIRMISH_PLAN_MOD {
                assert_eq!(ai.planning_due(tick), tick == SKIRMISH_PLAN_MOD);
            }
        }
        let period = rera21_sim::battle::TICKS_PER_SECOND;
        let revisits: Vec<_> = (0..period)
            .map(|t| ais.iter().filter(|ai| ai.mission_refresh_due(t)).count())
            .collect();
        assert_eq!(revisits.iter().sum::<usize>(), seats - 1);
        if seats <= CLASSIC_MAX_SEATS {
            assert_eq!(revisits[0], seats - 1);
        } else {
            assert!(revisits.iter().max().unwrap() - revisits.iter().min().unwrap() <= 1);
        }
        for ai in &ais {
            let slots: Vec<_> = (0..3 * period)
                .filter(|&t| ai.mission_refresh_due(t))
                .collect();
            assert_eq!(slots.len(), 3);
            assert_eq!(slots[1] - slots[0], period);
            assert_eq!(slots[2] - slots[1], period);
        }
        let window = 2 * SKIRMISH_PLAN_MOD..3 * SKIRMISH_PLAN_MOD;
        for ai in &ais {
            assert_eq!(window.clone().filter(|&t| ai.planning_due(t)).count(), 1);
            for t in window.clone() {
                assert_eq!(ai.planning_due(t), ai.planning_due(t + SKIRMISH_PLAN_MOD));
            }
        }
        let loads: Vec<_> = window
            .map(|t| ais.iter().filter(|ai| ai.planning_due(t)).count())
            .collect();
        assert_eq!(loads.iter().sum::<usize>(), seats - 1);
        if seats <= CLASSIC_MAX_SEATS {
            assert_eq!(loads[0], seats - 1);
        } else {
            assert!(loads.iter().max().unwrap() - loads.iter().min().unwrap() <= 1);
        }
    }
}

#[test]
fn indexed_many_house_plans_and_random_stream_match_direct_scans() {
    use rera21_profiles::seats::{ONLINE_INITIAL_SEATS, SOLO_MAX_SEATS, side_for_row};

    // Keep the strategy sample fixed during each tick. Compare live queries from
    // two simulations through the opening and two complete distributed windows.
    let run = |count: usize, humans: usize, indexed: bool| {
        let rules = allied_rules();
        let mut units = Vec::new();
        let mut meta = HashMap::new();
        let mut seats = Vec::new();
        let mut controllers = Vec::new();
        let mut next_id = 1;
        for row in 0..count {
            let side = side_for_row(row).unwrap();
            let computer = row >= humans;
            seats.push((side, (row / 4 + 1) as u8, computer));
            if computer {
                let mut ai = Opponent::for_side(10_000, side, (row % 3 + 1) as u8);
                let rival = side_for_row((row + 4) % count).unwrap();
                ai.note_damage(rival, 200, 1000, 3000);
                controllers.push(ai);
            }
            for (kind, name, offset, hp) in [
                (KIND_BUILDING, "GACNST", 0, 1000),
                (KIND_VEHICLE, "CMIN", 4, 600),
            ] {
                units.push(Unit {
                    id: next_id,
                    side,
                    x: 2 + (row % 16) as i32 * 10 + offset,
                    y: 2 + (row / 16) as i32 * 10,
                    kind,
                    hp,
                });
                meta.insert(
                    next_id,
                    UnitMeta {
                        type_id: Some(name.into()),
                        max_hp: Some(hp),
                        sight: Some(4),
                    },
                );
                next_id += 1;
            }
        }
        let mut b = Battle::new(160, 100, units, vec![false; 16000]);
        b.seed_scenario(741);
        b.set_economy(10_000);
        if !indexed {
            seats.reverse();
            controllers.reverse();
        }
        assert!(b.set_skirmish_seats(seats));
        Opponent::set_plan_order(&mut controllers, count);
        let mut share = StrategyShare::default();
        let mut support = crate::battle::support::Support::default();
        let factory = crate::battle::factory::Factory::default();
        let mut trace = Vec::new();
        for tick in 0..4 * SKIRMISH_PLAN_MOD {
            Opponent::prepare_team_strategy(
                &mut share,
                &controllers,
                &b,
                &[tick; 256],
                &factory,
                &support,
            );
            if controllers.iter().any(|ai| ai.planning_due(tick)) {
                for ai in &controllers {
                    assert_eq!(
                        share.houses[usize::from(ai.side)].credits,
                        ai.credits + tick
                    );
                }
            }
            for ai in &mut controllers {
                let mut live = LiveBattle::new(&mut b, &rules, &mut meta, &mut next_id);
                if indexed {
                    ai.tick_with_share(&mut live, tick, &share, &mut support);
                } else {
                    ai.settle_base(live.battle, &rules, live.meta);
                    ai.act(&mut live, tick, &share, &mut support);
                    ai.settle_base(live.battle, &rules, live.meta);
                }
            }
            b.tick();
            let plans: Vec<_> = controllers
                .iter()
                .map(|ai| {
                    (
                        ai.side(),
                        ai.credits(),
                        ai.threat.enemy(),
                        ai.threat.next_strategy_tick(),
                        ai.job
                            .as_ref()
                            .map(|job| (job.type_id.clone(), job.paid, job.remaining)),
                        ai.owned.clone(),
                    )
                })
                .collect();
            trace.push((b.save_stamp(), plans));
        }
        assert_eq!(controllers.len(), count - humans);
        assert!(controllers.iter().all(|ai| ai.owns("GACNST")));
        assert!(controllers.iter().any(|ai| ai.threat.enemy().is_some()));
        (trace, b.next_ai_choice(0..=65535))
    };

    for (count, humans) in [(ONLINE_INITIAL_SEATS, 2), (SOLO_MAX_SEATS, 1)] {
        assert_eq!(run(count, humans, true), run(count, humans, false));
    }
}

#[test]
fn strategy_draws_once_per_due_visit_from_the_scenario_stream() {
    for seed in [3, 21, 741] {
        let make = || {
            let mut b = Battle::new(
                8,
                8,
                vec![
                    Unit {
                        id: 1,
                        kind: KIND_BUILDING,
                        side: 0,
                        x: 1,
                        y: 1,
                        hp: 100,
                    },
                    Unit {
                        id: 2,
                        kind: KIND_BUILDING,
                        side: 1,
                        x: 5,
                        y: 5,
                        hp: 100,
                    },
                ],
                vec![false; 64],
            );
            assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
            b.seed_scenario(seed);
            b
        };
        let mut expected = make();
        let mut b = make();
        let mut ai = Opponent::for_side(8000, 1, 2);
        ai.advance_threat(&mut b);
        let due = 105 + expected.next_ai_choice(1..=7);
        assert_eq!(ai.threat.next_strategy_tick(), due);
        ai.advance_threat(&mut b);
        assert_eq!(
            b.next_ai_choice(0..=65535),
            expected.next_ai_choice(0..=65535)
        );
    }
}

#[test]
fn threat_advance_on_tick_is_repeatable_and_clears_gone_rival() {
    let rules = allied_rules();
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 20,
            y: 20,
            hp: 500,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 2,
            side: 1,
            x: 2,
            y: 2,
            hp: 500,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 3,
            side: 4,
            x: 8,
            y: 2,
            hp: 500,
            kind: KIND_BUILDING,
        },
    ];
    let mut b = Battle::new(32, 32, units, vec![false; 1024]);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0), (4, 0)]));
    let mut meta = HashMap::new();
    let mut next_id = 10;
    let mut ai = Opponent::for_side(8_000, 1, 2);
    // Damage packet must raise anger the same way as a direct add.
    ai.note_damage(4, 100, 100, 400);
    ai.threat.rescan_indexed(&b, 1, None);
    assert_eq!(ai.threat.enemy(), Some(4));
    assert!(ai.threat.anger_of(4) > 0);

    // First strategy step on tick 0 arms the next gate; enemy kept.
    ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
    assert_eq!(ai.threat.enemy(), Some(4));
    let gate = ai.threat.next_strategy_tick();
    assert!(gate > 0);

    // Same-tick re-entry must not re-roll the strategy gap.
    ai.advance_threat(&mut b);
    assert_eq!(ai.threat.next_strategy_tick(), gate);

    // Rival wiped → next strategy clears seat 4.
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 20,
            y: 20,
            hp: 500,
            kind: KIND_BUILDING,
        },
        Unit {
            id: 2,
            side: 1,
            x: 2,
            y: 2,
            hp: 500,
            kind: KIND_BUILDING,
        },
    ];
    let mut b2 = Battle::new(32, 32, units, vec![false; 1024]);
    assert!(b2.set_skirmish_teams(&[(0, 0), (1, 0), (4, 0)]));
    ai.threat.set_next_strategy_tick(0);
    ai.advance_threat(&mut b2);
    assert_ne!(ai.threat.enemy(), Some(4));
}

fn allied_buildup_rules() -> Rules {
    let mut map = sections(&[
        (
            "BuildingTypes",
            &[
                ("0", "GACNST"),
                ("1", "GAPOWR"),
                ("2", "GAPILE"),
                ("3", "GAREFN"),
                ("4", "GAWEAP"),
            ],
        ),
        ("InfantryTypes", &[("0", "E1")]),
        ("VehicleTypes", &[("0", "MTNK"), ("1", "CMIN")]),
        (
            "GACNST",
            &[
                ("Strength", "1000"),
                ("Cost", "5000"),
                ("Power", "0"),
                ("Factory", "BuildingType"),
                ("ConstructionYard", "yes"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "-1"),
                ("Sight", "4"),
            ],
        ),
        (
            "GAPOWR",
            &[
                ("Strength", "750"),
                ("Cost", "800"),
                ("Power", "200"),
                ("Prerequisite", "GACNST"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
                ("Sight", "4"),
                ("BuildCat", "Power"),
            ],
        ),
        (
            "GAPILE",
            &[
                ("Strength", "500"),
                ("Cost", "500"),
                ("Power", "-20"),
                ("Prerequisite", "POWER"),
                ("Factory", "InfantryType"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "GAREFN",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-50"),
                ("Prerequisite", "POWER"),
                ("Refinery", "yes"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "GAWEAP",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-30"),
                ("Prerequisite", "BARRACKS,PROC"),
                ("Factory", "UnitType"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "2"),
                ("Sight", "4"),
            ],
        ),
        (
            "E1",
            &[
                ("Strength", "125"),
                ("Cost", "200"),
                ("Speed", "4"),
                ("Sight", "5"),
                ("Prerequisite", "BARRACKS"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "MTNK",
            &[
                ("Strength", "300"),
                ("Cost", "700"),
                ("Speed", "6"),
                ("Sight", "6"),
                ("Prerequisite", "FACTORY"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "2"),
            ],
        ),
        (
            "CMIN",
            &[
                ("Strength", "1000"),
                ("Cost", "1400"),
                ("Speed", "4"),
                ("Sight", "4"),
                ("Harvester", "yes"),
                ("Prerequisite", "PROC"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
    ]);
    map.insert("General".into(), vec![("BuildupTime".into(), ".06".into())]);
    Rules::new(&map)
}

#[test]
fn an_idle_house_recovers_power_and_a_recast_refreshes_the_timer() {
    let mut ai = Opponent::new(1000);
    ai.power_out = 100;
    ai.apply_power_blackout(6);
    assert!(ai.grid_online(), "zero output still covers an empty grid");
    ai.power_drain = 10;
    assert!(!ai.grid_online());
    ai.decay_blackout();
    ai.apply_power_blackout(3);
    for expected in [3, 2] {
        assert_eq!(ai.blackout_frames(), expected);
        assert!(!ai.grid_online());
        ai.decay_blackout();
    }
    assert_eq!(ai.blackout_frames(), 0);
    assert!(ai.grid_online());
}

#[test]
fn ai_placement_acquires_prerequisites_and_power_while_expanding() {
    let rules = allied_buildup_rules();
    assert_eq!(rules.buildup_ticks, 54);
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    let mut ai = Opponent::new(10_000);

    let mut power_id = None;
    for _ in 0..4_000 {
        // Real sim clock each frame — AI-only spinning never advances buildup.
        b.tick();
        ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
        if let Some(id) = b.units().iter().find_map(|u| {
            if u.side != SIDE_ENEMY || u.hp <= 0 {
                return None;
            }
            let tid = meta.get(&u.id).and_then(|m| m.type_id.as_deref())?;
            if eq_id(tid, "GAPOWR") {
                Some(u.id)
            } else {
                None
            }
        }) {
            power_id = Some(id);
            break;
        }
    }
    let power_id = power_id.expect("AI should place GAPOWR");
    assert_eq!(b.buildup(power_id), Some((0, 54)));
    assert!(b.structure_size(power_id).is_some(), "footprint retained");

    assert!(ai.owns("GAPOWR"));
    assert_eq!(ai.power_out, 200);
    assert!(ai.can_afford(&rules, "GAPILE"));
    while b.buildup(power_id).is_some() {
        b.tick();
        ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
    }
    assert_eq!(b.buildup(power_id), None);

    // The production chain must still progress after acquiring the generator.
    for _ in 0..2_000 {
        b.tick();
        ai.tick(&mut b, &rules, &mut meta, &mut next_id, 0);
        if enemy_has(&meta, &b, "GAPILE") {
            break;
        }
    }
    assert!(
        enemy_has(&meta, &b, "GAPILE"),
        "AI can continue through to barracks"
    );
}

#[test]
fn seed_preset_building_skips_buildup() {
    let rules = allied_buildup_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "GAPOWR", (6, 2));
    let id = b
        .units()
        .iter()
        .find(|u| {
            u.side == SIDE_ENEMY
                && meta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|t| eq_id(t, "GAPOWR"))
        })
        .map(|u| u.id)
        .expect("seeded power");
    assert!(
        b.buildup(id).is_none(),
        "preset / campaign seed must not enter buildup"
    );
}

fn custom_economy_rules() -> Rules {
    Rules::new(&sections(&[
        (
            "General",
            &[
                ("HarvesterUnit", "SKIPMINE,CUSTMINE"),
                ("HarvestersPerRefinery", "2,2,1"),
                ("AISlaveMinerNumber", "4,3,2"),
            ],
        ),
        ("AI", &[("BuildRefinery", "SKIPPAD,CUSTPAD")]),
        (
            "BuildingTypes",
            &[
                ("0", "GACNST"),
                ("1", "GAPOWR"),
                ("2", "GAPILE"),
                ("3", "SKIPPAD"),
                ("4", "CUSTPAD"),
                ("5", "GAWEAP"),
            ],
        ),
        ("InfantryTypes", &[("0", "E1")]),
        (
            "VehicleTypes",
            &[("0", "MTNK"), ("1", "SKIPMINE"), ("2", "CUSTMINE")],
        ),
        (
            "GACNST",
            &[
                ("Strength", "1000"),
                ("Cost", "5000"),
                ("Factory", "BuildingType"),
                ("ConstructionYard", "yes"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "-1"),
                ("Sight", "4"),
            ],
        ),
        (
            "GAPOWR",
            &[
                ("Strength", "750"),
                ("Cost", "800"),
                ("Power", "200"),
                ("Prerequisite", "GACNST"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "GAPILE",
            &[
                ("Strength", "500"),
                ("Cost", "500"),
                ("Power", "-20"),
                ("Prerequisite", "POWER"),
                ("Factory", "InfantryType"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "SKIPPAD",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-50"),
                ("Prerequisite", "POWER"),
                ("ResourceDestination", "yes"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "1"),
                ("Sight", "4"),
                ("UndeploysInto", "SKIPMINE"),
            ],
        ),
        (
            "CUSTPAD",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-50"),
                ("Prerequisite", "POWER"),
                ("ResourceDestination", "yes"),
                ("ResourceGatherer", "yes"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
                ("Sight", "4"),
                ("UndeploysInto", "CUSTMINE"),
            ],
        ),
        (
            "GAWEAP",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-30"),
                ("Prerequisite", "BARRACKS,PROC"),
                ("Factory", "UnitType"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "2"),
                ("Sight", "4"),
            ],
        ),
        (
            "E1",
            &[
                ("Strength", "125"),
                ("Cost", "200"),
                ("Speed", "4"),
                ("Sight", "5"),
                ("Prerequisite", "BARRACKS"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "MTNK",
            &[
                ("Strength", "300"),
                ("Cost", "700"),
                ("Speed", "6"),
                ("Sight", "6"),
                ("Prerequisite", "FACTORY"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "2"),
            ],
        ),
        (
            "SKIPMINE",
            &[
                ("Strength", "1000"),
                ("Cost", "1400"),
                ("Speed", "4"),
                ("Sight", "4"),
                ("ResourceGatherer", "yes"),
                ("Prerequisite", "PROC"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "CUSTMINE",
            &[
                ("Strength", "1000"),
                ("Cost", "1400"),
                ("Speed", "4"),
                ("Sight", "4"),
                ("Harvester", "yes"),
                ("ResourceGatherer", "yes"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
    ]))
}

fn yuri_slave_rules() -> Rules {
    Rules::new(&sections(&[
        (
            "General",
            &[
                ("HarvesterUnit", "CMIN"),
                ("HarvestersPerRefinery", "2,2,1"),
                ("AISlaveMinerNumber", "4,3,2"),
            ],
        ),
        ("AI", &[("BuildRefinery", "YAREFN")]),
        (
            "BuildingTypes",
            &[
                ("0", "YACNST"),
                ("1", "YAPOWR"),
                ("2", "YABRCK"),
                ("3", "YAREFN"),
                ("4", "YAWEAP"),
            ],
        ),
        ("InfantryTypes", &[("0", "INIT")]),
        (
            "VehicleTypes",
            &[("0", "LTNK"), ("1", "CMIN"), ("2", "SMIN")],
        ),
        (
            "YACNST",
            &[
                ("Strength", "1000"),
                ("Cost", "5000"),
                ("Factory", "BuildingType"),
                ("ConstructionYard", "yes"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "-1"),
                ("Sight", "4"),
            ],
        ),
        (
            "YAPOWR",
            &[
                ("Strength", "750"),
                ("Cost", "600"),
                ("Power", "150"),
                ("Prerequisite", "YACNST"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "YABRCK",
            &[
                ("Strength", "500"),
                ("Cost", "500"),
                ("Power", "-20"),
                ("Prerequisite", "POWER"),
                ("Factory", "InfantryType"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "YAREFN",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-50"),
                ("Prerequisite", "POWER"),
                ("Refinery", "yes"),
                ("ResourceDestination", "yes"),
                ("UndeploysInto", "SMIN"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "1"),
                ("Sight", "4"),
            ],
        ),
        (
            "YAWEAP",
            &[
                ("Strength", "1000"),
                ("Cost", "2000"),
                ("Power", "-30"),
                ("Prerequisite", "BARRACKS,PROC"),
                ("Factory", "UnitType"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "2"),
                ("Sight", "4"),
            ],
        ),
        (
            "INIT",
            &[
                ("Strength", "125"),
                ("Cost", "200"),
                ("Speed", "4"),
                ("Sight", "5"),
                ("Prerequisite", "BARRACKS"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "LTNK",
            &[
                ("Strength", "300"),
                ("Cost", "700"),
                ("Speed", "6"),
                ("Sight", "6"),
                ("Prerequisite", "FACTORY"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "2"),
            ],
        ),
        (
            "CMIN",
            &[
                ("Strength", "1000"),
                ("Cost", "1400"),
                ("Speed", "4"),
                ("Sight", "4"),
                ("Harvester", "yes"),
                ("ResourceGatherer", "yes"),
                ("Prerequisite", "PROC"),
                ("Owner", "British,French,Germans,Americans,Alliance"),
                ("TechLevel", "1"),
            ],
        ),
        (
            "SMIN",
            &[
                ("Strength", "1000"),
                ("Cost", "1400"),
                ("Speed", "4"),
                ("Sight", "4"),
                ("Harvester", "yes"),
                ("ResourceGatherer", "yes"),
                ("Prerequisite", "PROC"),
                ("Owner", "YuriCountry,Yuri"),
                ("TechLevel", "1"),
            ],
        ),
    ]))
}

#[test]
fn configured_custom_types_count_resource_marks_and_follow_list_order() {
    let rules = custom_economy_rules();
    assert!(eq_id(
        rules.standard_miner_for(0).unwrap().id.as_str(),
        "CUSTMINE"
    ));
    assert!(eq_id(
        rules.buildable_refinery_for(0).unwrap().id.as_str(),
        "CUSTPAD"
    ));

    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "GAPOWR", (6, 2));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "CUSTPAD", (6, 5));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "GAPILE", (10, 2));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "GAWEAP", (10, 5));

    // CUSTPAD carries both resource flags → one destination and one gatherer.
    let fleet = ore_fleet(&b, &rules, &meta, SIDE_ENEMY);
    assert_eq!((fleet.refineries, fleet.gatherers), (1, 1));

    let mut ai = Opponent::for_side(5_000, SIDE_ENEMY, 3);
    ai.refresh(&b, &rules, &meta);
    // Hard row, both candidates present: want 2; already 1 gatherer → still queues.
    assert!(ai.try_queue_economy_harvester(&rules, ore_fleet(&b, &rules, &meta, ai.side)));
    assert_eq!(
        ai.job.as_ref().map(|j| j.type_id.as_str()),
        Some("CUSTMINE")
    );
    // Open vehicle job blocks a second economy order.
    assert!(!ai.try_queue_economy_harvester(&rules, ore_fleet(&b, &rules, &meta, ai.side)));
}

#[test]
fn configured_slave_miner_uses_undeploys_into_and_slave_quota() {
    let rules = yuri_slave_rules();
    assert!(rules.standard_miner_for(2).is_none());
    assert!(eq_id(
        rules.buildable_refinery_for(2).unwrap().id.as_str(),
        "YAREFN"
    ));

    let (mut b, mut meta, mut next_id) = skirmish_with_yards("YACNST", 1000);
    assert!(b.set_skirmish_teams(&[(0, 0), (1, 0)]));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "YAPOWR", (6, 2));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "YAREFN", (6, 5));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "YABRCK", (10, 2));
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next_id, "YAWEAP", (10, 5));

    let fleet = ore_fleet(&b, &rules, &meta, SIDE_ENEMY);
    assert_eq!((fleet.refineries, fleet.gatherers), (1, 0));

    let mut ai = Opponent::for_side(5_000, SIDE_ENEMY, 3);
    ai.refresh(&b, &rules, &meta);
    assert_eq!(ai.faction, 2);
    assert!(ai.try_queue_economy_harvester(&rules, ore_fleet(&b, &rules, &meta, ai.side)));
    assert_eq!(ai.job.as_ref().map(|j| j.type_id.as_str()), Some("SMIN"));
}

#[test]
fn unconfigured_skirmish_keeps_legacy_single_miner_path() {
    let rules = allied_rules();
    let (mut b, mut meta, mut next_id) = skirmish_with_yards("GACNST", 1000);
    // No set_skirmish_teams → unconfigured legacy cadence / single-miner top-up.
    assert!(!b.skirmish_configured());
    seed_allied_army_base(&mut b, &rules, &mut meta, &mut next_id);

    let mut ai = Opponent::new(5_000);
    ai.refresh(&b, &rules, &meta);
    assert_eq!(ai.faction, 0);
    assert!(!has_harvester(&b, &rules, &meta, SIDE_ENEMY));
    // Legacy path queues faction miner once; does not use slave quota math.
    let mut share = StrategyShare::default();
    Opponent::prepare_strategy_share(&mut share, &b);
    ai.plan(&mut b, &rules, &mut meta, &share);
    assert_eq!(ai.job.as_ref().map(|j| j.type_id.as_str()), Some("CMIN"));
}

#[test]
fn planning_resources_follow_same_tick_ownership_and_both_resource_flags() {
    let rules = custom_economy_rules();
    let (mut b, mut meta, mut next) = skirmish_with_yards("GACNST", 1000);
    seed_enemy_building(&mut b, &rules, &mut meta, &mut next, "CUSTPAD", (6, 5));
    let miner = spawn_named_near(
        &mut b,
        &rules,
        &mut meta,
        &mut next,
        "CUSTMINE",
        (14, 8),
        SIDE_ENEMY,
    )
    .unwrap();
    let mut ai = Opponent::for_side(5000, SIDE_ENEMY, 2);
    b.set_campaign(true);
    let tick = b.tick_count();
    for (owner, count) in [(SIDE_ENEMY, 2), (SIDE_PLAYER, 1), (SIDE_ENEMY, 2)] {
        if b.units().iter().find(|u| u.id == miner).unwrap().side != owner {
            assert!(b.scenario_transfer(&[miner], owner).contains(&miner));
        }
        b.prepare_side_rows();
        let actual = ai.refresh_for_plan(&mut b, &rules, &meta);
        assert_eq!(
            actual,
            OreFleet::of(&b, &rules, &meta, |unit| unit.side == SIDE_ENEMY)
        );
        assert_eq!((actual.refineries, actual.gatherers), (1, count));
        assert_eq!(b.tick_count(), tick);
    }
}
