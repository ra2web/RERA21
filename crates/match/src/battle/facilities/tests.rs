use super::*;
use rera21_sim::battle::{SIDE_ALLY, Unit, UnitSpec};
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

fn open_skirmish(units: Vec<Unit>, seats: &[(u8, u8)]) -> Battle {
    let w = 12;
    let h = 12;
    let blocked = vec![false; (w * h) as usize];
    let mut battle = Battle::new(w, h, units, blocked);
    assert!(battle.set_skirmish_teams(seats));
    battle.set_economy(1000);
    battle
}

fn mobile_spec(max_hp: i32) -> UnitSpec {
    UnitSpec {
        max_hp,
        targets: 1,
        range_256: 256,
        damage: 0,
        rof: 1,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

/// Hospital / heal building: legal unarmed bind so ownership transfer cannot fire.
fn hospital_spec() -> UnitSpec {
    UnitSpec {
        max_hp: 800,
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 0,
        speed: 0,
        armor: 0,
        verses: [0; 11],
        secondary: None,
    }
}

/// Heal buildings only — no ProduceCash* — so `any_cash` stays false.
fn heal_only_sections() -> Sections {
    let mut sections: Sections = BTreeMap::new();
    sections.insert(
        "BuildingTypes".into(),
        vec![("0".into(), "HOSP".into()), ("1".into(), "FIX".into())],
    );
    sections.insert(
        "HOSP".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("InfantryGainSelfHeal".into(), "1".into()),
        ],
    );
    sections.insert(
        "FIX".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("UnitsGainSelfHeal".into(), "1".into()),
        ],
    );
    sections.insert(
        "VehicleTypes".into(),
        vec![("0".into(), "MTNK".into()), ("1".into(), "DOGGIE".into())],
    );
    sections.insert("MTNK".into(), vec![("Strength".into(), "240".into())]);
    sections.insert(
        "DOGGIE".into(),
        vec![
            ("Strength".into(), "240".into()),
            ("Organic".into(), "yes".into()),
        ],
    );
    sections.insert("AircraftTypes".into(), vec![("0".into(), "ORCA".into())]);
    sections.insert("ORCA".into(), vec![("Strength".into(), "240".into())]);
    sections.insert(
        "General".into(),
        vec![
            ("SelfHealInfantryFrames".into(), "2".into()),
            ("SelfHealInfantryAmount".into(), "3".into()),
            ("SelfHealUnitFrames".into(), "2".into()),
            ("SelfHealUnitAmount".into(), "5".into()),
        ],
    );
    sections
}

fn cash_sections(delay: &str, amount: &str, startup: &str) -> Sections {
    let mut sections: Sections = BTreeMap::new();
    sections.insert(
        "BuildingTypes".into(),
        vec![
            ("0".into(), "OILX".into()),
            ("1".into(), "HOSP".into()),
            ("2".into(), "FIX".into()),
        ],
    );
    sections.insert(
        "OILX".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("ProduceCashStartup".into(), startup.into()),
            ("ProduceCashAmount".into(), amount.into()),
            ("ProduceCashDelay".into(), delay.into()),
        ],
    );
    sections.insert(
        "HOSP".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("InfantryGainSelfHeal".into(), "1".into()),
        ],
    );
    sections.insert(
        "FIX".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("UnitsGainSelfHeal".into(), "1".into()),
        ],
    );
    sections.insert(
        "VehicleTypes".into(),
        vec![("0".into(), "MTNK".into()), ("1".into(), "DOGGIE".into())],
    );
    sections.insert("MTNK".into(), vec![("Strength".into(), "240".into())]);
    sections.insert(
        "DOGGIE".into(),
        vec![
            ("Strength".into(), "240".into()),
            ("Organic".into(), "yes".into()),
        ],
    );
    sections.insert("AircraftTypes".into(), vec![("0".into(), "ORCA".into())]);
    sections.insert("ORCA".into(), vec![("Strength".into(), "240".into())]);
    sections.insert(
        "General".into(),
        vec![
            ("SelfHealInfantryFrames".into(), "2".into()),
            ("SelfHealInfantryAmount".into(), "3".into()),
            ("SelfHealUnitFrames".into(), "2".into()),
            ("SelfHealUnitAmount".into(), "5".into()),
        ],
    );
    sections
}

fn heal_sections(inf_frames: &str, unit_frames: &str) -> Sections {
    let mut sections = cash_sections("99", "0", "0");
    sections.insert(
        "General".into(),
        vec![
            ("SelfHealInfantryFrames".into(), inf_frames.into()),
            ("SelfHealInfantryAmount".into(), "3".into()),
            ("SelfHealUnitFrames".into(), unit_frames.into()),
            ("SelfHealUnitAmount".into(), "5".into()),
        ],
    );
    sections
}

fn hp_of(b: &Battle, id: u32) -> i32 {
    b.units().iter().find(|u| u.id == id).unwrap().hp
}

#[test]
fn empty_sections_fast_path_returns_zero() {
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 5,
            y: 5,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let meta = HashMap::new();
    let mut fac = Facilities::new(None, &b, &meta);
    assert_eq!(fac.tick(&mut b, &meta), 0);
    assert_eq!(b.credits(), 1000);
}

#[test]
fn owned_oil_cycles_before_first_amount_without_startup() {
    let sections = cash_sections("5", "75", "1000");
    let units = vec![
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
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "OILX");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let enemy = fac.tick(&mut b, &meta);
    assert_eq!(enemy, 0);
    assert_eq!(b.credits(), 1000);
    for tick in 2..=8 {
        b.tick();
        fac.tick(&mut b, &meta);
        assert_eq!(b.credits(), 1000 + tick / 4 * 75);
    }
}

#[test]
fn preplaced_owner_requires_commissioning_and_cannot_bank_missed_income() {
    let mut sections = cash_sections("4", "75", "500");
    sections
        .get_mut("OILX")
        .unwrap()
        .push(("NeedsEngineer".into(), "yes".into()));
    let mut b = open_battle(vec![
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
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "OILX");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    for _ in 0..9 {
        b.tick();
        fac.tick(&mut b, &meta);
    }
    assert_eq!(b.credits(), 1000);
    assert_eq!(b.building_operational(1, true), Some(false));
    b.tick();
    assert!(!b.scenario_transfer(&[1], SIDE_ENEMY).is_empty());
    assert_eq!(b.building_operational(1, true), Some(true));
    // The transfer step commissions the well without spending its first interval.
    assert_eq!(fac.tick(&mut b, &meta), 0);
    for tick in 1..=3 {
        b.tick();
        let income = fac.tick(&mut b, &meta);
        assert_eq!(income, if tick == 3 { 75 } else { 0 });
        assert_eq!(b.credits(), 1000);
    }
}

#[test]
fn enemy_oil_returns_income_without_player_grant() {
    let sections = cash_sections("2", "40", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 2, "OILX");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let enemy = fac.tick(&mut b, &meta);
    assert_eq!(enemy, 40);
    assert_eq!(b.credits(), 1000);
}

#[test]
fn illegal_delay_does_not_spam_amount() {
    let sections = cash_sections("0", "90", "0");
    let units = vec![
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
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "OILX");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    for _ in 0..4 {
        b.tick();
        let _ = fac.tick(&mut b, &meta);
    }
    assert_eq!(b.credits(), 1000, "delay 0 must not repeat amount");
}

#[test]
fn neutral_capture_pays_startup_then_amount_when_one_step_remains() {
    let sections = cash_sections("3", "50", "200");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_NEUTRAL,
            x: 2,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    // The built-in neutral side stays passive even with a registered map owner.
    b.assign_mission_house(2, 91);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 2, "OILX");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    assert_eq!(fac.tick(&mut b, &meta), 0);
    assert_eq!(b.credits(), 1000, "neutral well pays nothing");

    assert!(!b.scenario_transfer(&[2], SIDE_PLAYER).is_empty());
    b.tick();
    assert_eq!(fac.tick(&mut b, &meta), 0);
    assert_eq!(b.credits(), 1200, "startup on capture");

    for step in 0..2 {
        b.tick();
        let _ = fac.tick(&mut b, &meta);
        if step == 0 {
            assert_eq!(b.credits(), 1200, "no early payment");
        } else {
            assert_eq!(b.credits(), 1250, "amount on timer reaching one");
        }
    }
}

#[test]
fn campaign_oil_uses_previous_house_for_startup_and_period() {
    let sections = cash_sections("100", "20", "1000");
    for (passive, same_side) in [(true, false), (false, false), (true, true)] {
        let mut battle = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 1,
                y: 1,
                hp: 100,
                kind: KIND_INFANTRY,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                x: 2,
                y: 2,
                hp: 800,
                kind: KIND_BASE,
            },
            Unit {
                id: 3,
                side: SIDE_ENEMY,
                x: 8,
                y: 8,
                hp: 100,
                kind: KIND_INFANTRY,
            },
        ]);
        battle.configure_mission_sight(false, passive.then_some(21));
        battle.assign_mission_house(2, 21);
        let meta = HashMap::from([meta_entry(2, "OILX")]);
        let mut facilities = Facilities::new(Some(&sections), &battle, &meta);
        for _ in 0..if passive { 131 } else { 32 } {
            battle.tick();
            assert_eq!(facilities.tick(&mut battle, &meta), 0);
        }
        if !same_side {
            assert_eq!(battle.scenario_transfer(&[2], SIDE_PLAYER), [2]);
        }
        battle.assign_mission_house(2, 22);
        let mut enemy = 0;
        let first_payment = 99;
        for elapsed in 0..=first_payment + 99 {
            battle.tick();
            enemy += facilities.tick(&mut battle, &meta);
            let grant = if passive { 1000 } else { 0 };
            let expected = grant
                + u32::from(elapsed >= first_payment) * 20
                + u32::from(elapsed >= first_payment + 99) * 20;
            if same_side {
                assert_eq!((battle.credits(), enemy), (1000, expected));
            } else {
                assert_eq!((battle.credits(), enemy), (1000 + expected, 0));
            }
        }
    }
}

#[test]
fn destroy_stops_oil_income() {
    let sections = cash_sections("2", "30", "0");
    let units = vec![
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
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "OILX");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(b.credits(), 1030);
    b.scenario_destroy(&[1]);
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(b.credits(), 1030, "dead well stops");
}

#[test]
fn transfer_to_ally_stops_rewards() {
    let sections = cash_sections("2", "25", "0");
    let units = vec![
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
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "OILX");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    let after_pay = b.credits();
    assert!(after_pay > 1000);
    assert!(!b.scenario_transfer(&[1], SIDE_ALLY).is_empty());
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(b.credits(), after_pay, "ally owner stops oil");
}

#[test]
fn new_building_mid_fight_starts_oil() {
    let sections = cash_sections("4", "15", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    assert_eq!(fac.tick(&mut b, &meta), 0);
    assert_eq!(b.credits(), 1000);

    assert!(b.reinforce(Unit {
        id: 3,
        side: SIDE_PLAYER,
        x: 2,
        y: 2,
        hp: 800,
        kind: KIND_BASE,
    }));
    insert_meta(&mut meta, 3, "OILX");
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(b.credits(), 1000);
    for _ in 0..2 {
        b.tick();
        fac.tick(&mut b, &meta);
    }
    assert_eq!(b.credits(), 1015);
}

#[test]
fn self_heal_stacks_and_skips_neutral() {
    let sections = cash_sections("99", "0", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 5,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    insert_meta(&mut meta, 2, "HOSP");
    assert!(b.configure(3, mobile_spec(100)));
    assert!(b.configure(4, mobile_spec(100)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick(); // tick=1 — not due
    let _ = fac.tick(&mut b, &meta);
    let hp_before = b.units().iter().find(|u| u.id == 3).unwrap().hp;
    b.tick(); // tick=2 — due
    let _ = fac.tick(&mut b, &meta);
    let hp_after = b.units().iter().find(|u| u.id == 3).unwrap().hp;
    assert!(hp_after > hp_before, "stacked infantry heal");
    assert_eq!(hp_after - hp_before, 6, "amount 3 × gain 2");
    let neutral_hp = b.units().iter().find(|u| u.id == 4).unwrap().hp;
    assert_eq!(neutral_hp, 40, "side 3 not healed");
}

#[test]
fn heal_not_due_fast_path_with_only_heal_types() {
    let mut sections = cash_sections("99", "0", "0");
    sections.insert("OILX".into(), vec![("Strength".into(), "800".into())]);
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick(); // tick=1, frames=2 → not due
    assert_eq!(fac.tick(&mut b, &meta), 0);
}

#[test]
fn multi_ai_oil_credits_raw_sides_independently() {
    let sections = cash_sections("2", "40", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 3,
            y: 3,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: 4,
            x: 6,
            y: 6,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 4,
            side: 4,
            x: 7,
            y: 6,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_skirmish(units, &[(0, 0), (1, 0), (4, 0)]);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 2, "OILX");
    insert_meta(&mut meta, 3, "OILX");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    let mut income = [0u32; 256];
    b.tick();
    fac.tick_by_side(&mut b, &meta, &mut income);
    assert_eq!(b.credits(), 1000, "AI oil must not grant the player");
    assert_eq!(income[1], 40);
    assert_eq!(income[4], 40);
    assert_eq!(income[0], 0);
}

#[test]
fn multi_ai_heal_stacks_only_own_side() {
    let sections = cash_sections("99", "0", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: 4,
            x: 2,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: 4,
            x: 3,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 8,
            y: 8,
            hp: 40,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_skirmish(units, &[(0, 0), (1, 0), (4, 0)]);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 2, "HOSP");
    assert!(b.configure(3, mobile_spec(100)));
    assert!(b.configure(4, mobile_spec(100)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    let mut income = [0u32; 256];
    b.tick(); // tick=1 — not due
    fac.tick_by_side(&mut b, &meta, &mut income);
    let side4_before = b.units().iter().find(|u| u.id == 3).unwrap().hp;
    let side1_before = b.units().iter().find(|u| u.id == 4).unwrap().hp;
    b.tick(); // tick=2 — due
    fac.tick_by_side(&mut b, &meta, &mut income);
    let side4_after = b.units().iter().find(|u| u.id == 3).unwrap().hp;
    let side1_after = b.units().iter().find(|u| u.id == 4).unwrap().hp;
    assert_eq!(
        side4_after - side4_before,
        3,
        "side-4 hospital heals side-4 only"
    );
    assert_eq!(side1_after, side1_before, "side-1 gains no foreign heal");
}

#[test]
fn multi_ai_transfer_keeps_oil_for_new_combatant() {
    // Explicit seats reject campaign scenario_transfer; share one Facilities
    // across two reachable frames that keep oil id=2 with a real new owner.
    let sections = cash_sections("2", "25", "0");
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 2, "OILX");
    let seats = [(0, 0), (1, 0), (4, 0)];

    let units_old = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: 4,
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b_old = open_skirmish(units_old, &seats);
    let mut fac = Facilities::new(Some(&sections), &b_old, &meta);
    let mut income = [0u32; 256];
    b_old.tick();
    fac.tick_by_side(&mut b_old, &meta, &mut income);
    assert_eq!(income[1], 25);
    assert_eq!(income[4], 0);

    let units_new = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: 4,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: 4,
            x: 8,
            y: 8,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 6,
            y: 6,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b_new = open_skirmish(units_new, &seats);
    income = [0u32; 256];
    b_new.tick();
    fac.tick_by_side(&mut b_new, &meta, &mut income);
    assert_eq!(income[1], 0, "former owner stops receiving");
    assert_eq!(
        income[4], 0,
        "a zero grant still restarts the income period"
    );
    b_new.tick();
    fac.tick_by_side(&mut b_new, &meta, &mut income);
    assert_eq!(income[4], 25, "transfer keeps producing for side 4");
    assert_eq!(b_new.credits(), 1000);
}

#[test]
fn heal_ignores_buildup_until_ready_then_heals() {
    let sections = cash_sections("99", "0", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 2,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    assert!(b.configure(2, mobile_spec(100)));
    assert!(b.begin_buildup(1, 3));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);

    // Frames=2: due on tick 2 while hospital still expanding → no heal.
    b.tick(); // 1
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // 2
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 2), 40, "buildup hospital must not contribute");
    assert!(b.buildup(1).is_some());

    // Advance past buildup window (start T0 total 3 → ready after tick where elapsed>3).
    b.tick(); // 3, elapsed=3 still waiting
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // 4, elapsed=4 > 3 → Ready; frames=2 due
    let _ = fac.tick(&mut b, &meta);
    assert!(b.buildup(1).is_none(), "hospital ready");
    assert_eq!(
        hp_of(&b, 2),
        43,
        "ready hospital heals on infantry interval"
    );
}

#[test]
fn heal_follows_ownership_transfer_and_skips_foreign() {
    let sections = cash_sections("99", "0", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_ENEMY,
            x: 8,
            y: 8,
            hp: 40,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    assert!(b.configure(1, hospital_spec()), "unarmed hospital bind");
    assert!(b.configure(2, mobile_spec(100)));
    assert!(b.configure(3, mobile_spec(100)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick(); // 1
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // 2 due
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(fac.healing_period(SIDE_PLAYER, true), Some(2));
    assert_eq!(fac.healing_period(SIDE_PLAYER, false), None);
    assert_eq!(fac.healing_period(SIDE_ENEMY, true), None);
    assert_eq!(hp_of(&b, 2), 43, "own infantry healed");
    assert_eq!(hp_of(&b, 3), 40, "foreign infantry untouched");

    assert!(!b.scenario_transfer(&[1], SIDE_ENEMY).is_empty());
    b.tick(); // 3
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(fac.healing_period(SIDE_PLAYER, true), None);
    assert_eq!(fac.healing_period(SIDE_ENEMY, true), Some(2));
    b.tick(); // 4 due
    let _ = fac.tick(&mut b, &meta);
    assert!(b.shots().is_empty(), "unarmed hospital must not fire");
    assert_eq!(hp_of(&b, 2), 43, "after transfer former owner stops");
    assert_eq!(hp_of(&b, 3), 43, "new owner infantry receives heal");
}

#[test]
fn heal_skips_full_hp_and_stops_when_facility_dies() {
    let sections = cash_sections("99", "0", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    assert!(b.configure(2, mobile_spec(100)));
    assert!(b.configure(3, mobile_spec(100)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // due
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 2), 100, "full HP is a no-op");
    assert_eq!(hp_of(&b, 3), 43, "damaged still heals");

    b.scenario_destroy(&[1]);
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // would be due
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 3), 43, "dead hospital stops stacking heal");
}

#[test]
fn heal_infantry_and_unit_intervals_independent() {
    let sections = heal_sections("2", "3");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_PLAYER,
            x: 3,
            y: 0,
            hp: 40,
            kind: KIND_TANK,
        },
        Unit {
            id: 5,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    insert_meta(&mut meta, 2, "FIX");
    insert_meta(&mut meta, 4, "MTNK");
    assert!(b.configure(3, mobile_spec(100)));
    assert!(b.configure(4, mobile_spec(240)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);

    // tick 1: neither due
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 3), 40);
    assert_eq!(hp_of(&b, 4), 40);

    // tick 2: infantry due only
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 3), 43, "infantry interval 2");
    assert_eq!(hp_of(&b, 4), 40, "unit interval 3 not due");

    // tick 3: unit due only
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 3), 43, "infantry not due on 3");
    assert_eq!(hp_of(&b, 4), 45, "unit amount 5 × gain 1");
}

#[test]
fn organic_vehicle_uses_infantry_arm_not_units() {
    let sections = heal_sections("2", "99");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 0,
            hp: 40,
            kind: KIND_TANK,
        },
        Unit {
            id: 4,
            side: SIDE_PLAYER,
            x: 3,
            y: 0,
            hp: 40,
            kind: KIND_TANK,
        },
        Unit {
            id: 5,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    insert_meta(&mut meta, 2, "FIX");
    insert_meta(&mut meta, 3, "DOGGIE");
    insert_meta(&mut meta, 4, "MTNK");
    assert!(b.configure(3, mobile_spec(240)));
    assert!(b.configure(4, mobile_spec(240)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // infantry due; unit frames=99 not due
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 3), 43, "Organic tank uses infantry amount×gain");
    assert_eq!(hp_of(&b, 4), 40, "normal tank waits for unit interval");
}

#[test]
fn aircraft_type_excluded_from_house_heal() {
    let sections = heal_sections("2", "2");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 40,
            kind: KIND_TANK,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 0,
            hp: 40,
            kind: KIND_TANK,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "FIX");
    insert_meta(&mut meta, 2, "ORCA");
    insert_meta(&mut meta, 3, "MTNK");
    assert!(b.configure(2, mobile_spec(240)));
    assert!(b.configure(3, mobile_spec(240)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // both intervals due
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 2), 40, "AircraftTypes never house-heal");
    assert_eq!(hp_of(&b, 3), 45, "ordinary vehicle still healed");
}

/// Absolute HP step — same delta under different Strength caps.
#[test]
fn heal_applies_absolute_hp_not_percent_of_max() {
    let sections = cash_sections("99", "0", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    assert!(b.configure(1, hospital_spec()));
    assert!(b.configure(2, mobile_spec(100)));
    assert!(b.configure(3, mobile_spec(200)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // due: amount 3 × gain 1
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 2), 43, "max 100 gains absolute +3");
    assert_eq!(hp_of(&b, 3), 43, "max 200 gains the same absolute +3");
}

/// Same unit id morph must drop stale bonus / mobile traits (deploy keeps id).
#[test]
fn resolve_invalidates_cache_when_type_id_morphs() {
    let sections = heal_sections("2", "2");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 0,
            hp: 40,
            kind: KIND_TANK,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    insert_meta(&mut meta, 2, "FIX");
    insert_meta(&mut meta, 3, "MTNK");
    assert!(b.configure(1, hospital_spec()));
    assert!(b.configure(2, hospital_spec()));
    assert!(b.configure(3, mobile_spec(240)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // both arms due
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 3), 45, "MTNK uses units arm (+5)");

    // Same id → Organic vehicle: infantry arm only (+3), not stale units traits.
    insert_meta(&mut meta, 3, "DOGGIE");
    b.tick(); // 3 — neither interval? frames=2 due on even
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // 4 due
    let before = hp_of(&b, 3);
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(
        hp_of(&b, 3) - before,
        3,
        "morphed DOGGIE must use infantry amount, not cached MTNK units arm"
    );
}

/// Heal-only economies must not retain traits for a vanished unit.
#[test]
fn heal_only_refreshes_mobile_traits_when_unit_disappears() {
    let sections = heal_only_sections();
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 40,
            kind: KIND_TANK,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "FIX");
    insert_meta(&mut meta, 4, "ORCA");
    assert!(b.configure(1, hospital_spec()));
    assert!(b.configure(4, mobile_spec(240)));
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    assert!(!fac.any_cash, "fixture must exercise heal-only prune");
    b.tick();
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // due — aircraft is not eligible
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 4), 40, "aircraft excluded");
    b.scenario_destroy(&[4]);
    meta.remove(&4);
    for _ in 0..2 {
        b.tick();
        let _ = fac.tick(&mut b, &meta);
        assert_eq!(fac.healing_period(SIDE_PLAYER, false), Some(2));
        assert!(fac.blocks.iter().all(|block| block.providers.is_empty()));
    }

    // Reuse max id 4 as an ordinary tank, without the old aircraft flag.
    assert!(b.reinforce(Unit {
        id: 4,
        side: SIDE_PLAYER,
        x: 1,
        y: 0,
        hp: 40,
        kind: KIND_TANK,
    }));
    insert_meta(&mut meta, 4, "MTNK");
    assert!(b.configure(4, mobile_spec(240)));
    b.tick(); // 5 not due
    let _ = fac.tick(&mut b, &meta);
    b.tick(); // 6 due
    let _ = fac.tick(&mut b, &meta);
    assert_eq!(hp_of(&b, 4), 45, "reused id heals as MTNK after prune");
}

#[test]
fn bridge_facilities_bind_by_rule_not_type_name() {
    let mut sections: Sections = BTreeMap::new();
    sections.insert("BuildingTypes".into(), vec![("0".into(), "POST".into())]);
    sections.insert("POST".into(), vec![("Repairable".into(), "yes".into())]);
    sections.insert("VehicleTypes".into(), vec![("0".into(), "SHIP".into())]);
    sections.insert(
        "SHIP".into(),
        vec![("TooBigToFitUnderBridge".into(), "true".into())],
    );
    let mut b = open_battle(vec![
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
            side: SIDE_PLAYER,
            x: 2,
            y: 1,
            hp: 200,
            kind: KIND_TANK,
        },
    ]);
    let mut meta = HashMap::new();
    // The initial type binding has already parsed the hut rule.
    assert!(b.configure_quarters(
        1,
        Quarters {
            bridge_repair_hut: true,
            ..Default::default()
        }
    ));
    insert_meta(&mut meta, 1, "POST");
    insert_meta(&mut meta, 2, "SHIP");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    fac.bind_quarters(&mut b, &meta);
    assert!(b.quarters(1).unwrap().bridge_repair_hut);
    assert!(b.quarters(2).unwrap().too_big_to_fit_under_bridge);
}

#[test]
fn repeated_facility_types_keep_live_bindings_and_observe_changes() {
    let mut battle = open_battle(
        (1..=5)
            .map(|id| Unit {
                id,
                side: SIDE_PLAYER,
                x: id as i32,
                y: 1,
                hp: 100,
                kind: KIND_BASE,
            })
            .collect(),
    );
    let mut meta = HashMap::new();
    for (id, name) in [(1, "A"), (2, "A"), (3, "OTHER"), (4, "OTHER"), (5, "a")] {
        insert_meta(&mut meta, id, name);
    }
    let mut fac = Facilities::new(None, &battle, &meta);
    fac.any_facility = true;
    fac.facilities.insert(
        "a".into(),
        FacilityMarks {
            hospital: true,
            ..Default::default()
        },
    );
    fac.facilities.insert("b".into(), FacilityMarks::default());
    let live = Quarters {
        claim_side: SIDE_ENEMY,
        evac_at: Some(21),
        capacity: 4,
        ..Default::default()
    };
    assert!(battle.configure_quarters(2, live));
    for _ in 0..2 {
        fac.bind_quarters(&mut battle, &meta);
        assert!(battle.quarters(1).unwrap().hospital);
        assert!(battle.quarters(5).unwrap().hospital);
        assert!(battle.quarters(3).is_none() && battle.quarters(4).is_none());
        assert_eq!(
            battle.quarters(2),
            Some(Quarters {
                hospital: true,
                ..live
            })
        );
    }
    insert_meta(&mut meta, 2, "B");
    insert_meta(&mut meta, 3, "B");
    assert!(battle.configure_quarters(1, Quarters::default()));
    fac.bind_quarters(&mut battle, &meta);
    assert!(battle.quarters(1).unwrap().hospital);
    assert_eq!(battle.quarters(2), Some(live));
    assert_eq!(battle.quarters(3), Some(Quarters::default()));
}

#[test]
fn quarters_bind_from_rules_marks_hospital_and_spy() {
    let mut sections: Sections = BTreeMap::new();
    sections.insert(
        "BuildingTypes".into(),
        vec![("0".into(), "HOSP".into()), ("1".into(), "GATECH".into())],
    );
    sections.insert(
        "HOSP".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("Hospital".into(), "yes".into()),
        ],
    );
    sections.insert(
        "GATECH".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("Spyable".into(), "yes".into()),
            ("Repairable".into(), "yes".into()),
            ("Radar".into(), "yes".into()),
        ],
    );
    sections.insert("InfantryTypes".into(), vec![("0".into(), "SPY".into())]);
    sections.insert(
        "SPY".into(),
        vec![
            ("Strength".into(), "100".into()),
            ("Infiltrate".into(), "yes".into()),
            ("Cost".into(), "1000".into()),
        ],
    );
    sections.insert(
        "General".into(),
        vec![("RefundPercent".into(), "0.5".into())],
    );
    let units = vec![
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
            x: 5,
            y: 5,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 1,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "HOSP");
    insert_meta(&mut meta, 2, "GATECH");
    insert_meta(&mut meta, 3, "SPY");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    let mut income = [0u32; 256];
    b.tick();
    fac.tick_by_side(&mut b, &meta, &mut income);
    let hosp = b.quarters(1).expect("hospital quarters");
    assert!(hosp.hospital, "Hospital=yes bound into Quarters");
    let lab = b.quarters(2).expect("lab quarters");
    assert!(lab.spyable && lab.repairable);
    let spy = b.quarters(3).expect("spy quarters");
    assert!(spy.infiltrate);
    assert_eq!(spy.refund, 500, "Cost×RefundPercent");
}

#[test]
fn infiltrate_pulse_queues_power_blackout() {
    let mut sections: Sections = BTreeMap::new();
    sections.insert("BuildingTypes".into(), vec![("0".into(), "NAPOWR".into())]);
    sections.insert(
        "NAPOWR".into(),
        vec![
            ("Strength".into(), "800".into()),
            ("Spyable".into(), "yes".into()),
            ("Power".into(), "200".into()),
        ],
    );
    sections.insert("InfantryTypes".into(), vec![("0".into(), "SPY".into())]);
    sections.insert(
        "SPY".into(),
        vec![
            ("Strength".into(), "100".into()),
            ("Infiltrate".into(), "yes".into()),
        ],
    );
    sections.insert(
        "General".into(),
        vec![
            ("SpyPowerBlackout".into(), "120".into()),
            ("SpyMoneyStealPercent".into(), "0".into()),
        ],
    );
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 2,
            y: 1,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 3,
            y: 1,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    b.set_economy(1000);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "SPY");
    insert_meta(&mut meta, 2, "NAPOWR");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    // Bind Quarters from rules before the spy order.
    let mut income = [0u32; 256];
    fac.tick_by_side(&mut b, &meta, &mut income);
    assert!(b.infiltrate(1, 2), "spy order admitted after Quarters bind");
    b.tick(); // tick_engineers consumes spy → Infiltrated pulse
    fac.tick_by_side(&mut b, &meta, &mut income);
    let effects = fac.take_infiltrate_effects();
    assert_eq!(effects.power_blackout, &[(SIDE_ENEMY.into(), 120)]);
    assert_eq!(
        effects.cues,
        [InfiltrationCue {
            tick: b.tick_count(),
            x: 3,
            y: 1,
            spy: SIDE_PLAYER,
            victim: SIDE_ENEMY,
            victim_house: None,
            kind: InfiltrationKind::Power,
        }]
    );
    assert!(b.building_pulses().is_empty());
    fac.tick_by_side(&mut b, &meta, &mut income);
    assert!(fac.take_infiltrate_effects().cues.is_empty());
}

#[test]
fn scripted_spies_obey_treaties_between_houses_sharing_a_side() {
    let sections: Sections = serde_json::from_value(serde_json::json!({
        "BuildingTypes":[["0","PLANT"]],
        "InfantryTypes":[["0","AGENT"]],
        "PLANT":[["Strength","800"],["Power","150"],["Spyable","yes"]],
        "AGENT":[["Strength","100"],["Infiltrate","yes"]],
        "General":[["SpyPowerBlackout","6"]]
    }))
    .unwrap();
    let mut battle = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_ENEMY,
            x: 2,
            y: 1,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 3,
            y: 1,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    battle.assign_mission_house(1, 3);
    battle.assign_mission_house(2, 4);
    let meta = HashMap::from([meta_entry(1, "AGENT"), meta_entry(2, "PLANT")]);
    let mut fac = Facilities::new(Some(&sections), &battle, &meta);
    let mut income = [0u32; 256];
    fac.tick_by_side(&mut battle, &meta, &mut income);
    battle.set_house_alliance(3, 4, true);
    assert!(!battle.script_engage_structure(SIDE_ENEMY, &[1], 2));
    battle.set_house_alliance(3, 4, false);
    assert!(battle.script_engage_structure(SIDE_ENEMY, &[1], 2));
    battle.tick();
    fac.tick_by_side(&mut battle, &meta, &mut income);
    let effects = fac.take_infiltrate_effects();
    assert_eq!(effects.power_blackout, [((SIDE_ENEMY, Some(4)).into(), 6)]);
}

#[test]
fn loaded_reactor_powers_only_its_own_side() {
    // EnterBioReactor script opcode value (sim scenario FACILITY_BIO_REACTOR).
    const BIO: u8 = 62;
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 2,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 3,
            y: 2,
            hp: 200,
            kind: KIND_TANK,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 9,
            y: 9,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 5,
            side: SIDE_ENEMY,
            x: 8,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    assert!(b.configure_lift(1, 4, 2, 1));
    assert!(b.configure_lift(2, 0, 1, 1));
    assert!(b.configure_lift(3, 0, 1, 1));
    // bit2|bit3 = infantry + unit absorb marks for script facility enter.
    let marks = 4 | 8;
    assert!(b.script_facility_enter(SIDE_PLAYER, 2, 1, BIO, marks));
    assert!(b.script_facility_enter(SIDE_PLAYER, 3, 1, BIO, marks));
    assert!(b.is_carried(2));
    assert!(b.is_carried(3));
    let sections = Sections::from([
        ("BuildingTypes".into(), vec![("0".into(), "REACTOR".into())]),
        (
            "REACTOR".into(),
            vec![
                ("Strength".into(), "800".into()),
                ("InfantryAbsorb".into(), "yes".into()),
                ("UnitAbsorb".into(), "yes".into()),
                ("ExtraPower".into(), "50".into()),
            ],
        ),
    ]);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 1, "REACTOR");
    insert_meta(&mut meta, 5, "REACTOR");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    fac.tick_by_side(&mut b, &meta, &mut [0; 256]);
    assert_eq!(fac.extra_power(SIDE_PLAYER), 100, "infantry and vehicle");
    assert_eq!(fac.extra_power(SIDE_ENEMY), 0, "empty reactor");
}

/// Legacy `tick` adapter matches `tick_by_side` side-1 slot (test-only path).
#[test]
fn legacy_tick_matches_side1_income_slot() {
    let sections = cash_sections("2", "40", "0");
    let units = vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
    ];
    let mut b = open_battle(units);
    let mut meta = HashMap::new();
    insert_meta(&mut meta, 2, "OILX");
    let mut fac = Facilities::new(Some(&sections), &b, &meta);
    b.tick();
    let via_legacy = fac.tick(&mut b, &meta);

    let mut b2 = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
    ]);
    let mut fac2 = Facilities::new(Some(&sections), &b2, &meta);
    let mut income = [0u32; 256];
    b2.tick();
    fac2.tick_by_side(&mut b2, &meta, &mut income);
    assert_eq!(via_legacy, income[usize::from(SIDE_ENEMY)]);
    assert_eq!(via_legacy, 40);
    assert_eq!(b.credits(), 1000);
    assert_eq!(b2.credits(), 1000);
}

#[test]
fn armory_binds_overrides_and_consumed_charges_survive_refresh() {
    use rera21_sim::battle::BuildingUse;
    for (ammo, expected) in [(None, 1), (Some("0"), 0), (Some("6"), 6)] {
        let mut sections: Sections = BTreeMap::new();
        sections.insert("BuildingTypes".into(), vec![("0".into(), "School".into())]);
        sections.insert(
            "General".into(),
            vec![("IRepairRate".into(), ".001".into())],
        );
        sections.insert(
            "Repair".into(),
            vec![("Rate".into(), ".08".into()), ("Rate".into(), ".02".into())],
        );
        let mut keys = vec![
            ("Strength".into(), "500".into()),
            ("Armory".into(), "no".into()),
            ("Armory".into(), "yes".into()),
            ("Reload".into(), "1".into()),
        ];
        if let Some(v) = ammo {
            keys.push(("Ammo".into(), v.into()));
        }
        sections.insert("School".into(), keys);
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 4,
                y: 4,
                hp: 500,
                kind: KIND_BASE,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                x: 4,
                y: 3,
                hp: 100,
                kind: KIND_INFANTRY,
            },
            Unit {
                id: 3,
                side: SIDE_ENEMY,
                x: 11,
                y: 11,
                hp: 500,
                kind: KIND_BASE,
            },
        ]);
        let rules = crate::rules::Rules::new(&sections);
        let q = rules.get("School").unwrap().quarters;
        assert!(b.configure_quarters(1, q));
        assert_eq!(q.armory, Some(expected));
        assert_eq!(q.course_ticks, 17);
        assert_eq!(b.enter(&[2], 1, BuildingUse::Armory), expected > 0);
        assert!(b.configure_quarters(1, q));
        assert_eq!(b.quarters(1).unwrap().courses_used, u32::from(expected > 0));
    }
}

/// Serial reference: observe and bind one row at a time.
fn bind_direct(facilities: &Facilities, battle: &mut Battle, meta: &HashMap<u32, UnitMeta>) {
    for i in 0..battle.units().len() {
        let unit = battle.units()[i];
        if unit.hp <= 0 {
            continue;
        }
        let Some(marks) = meta
            .get(&unit.id)
            .and_then(|m| m.type_id.as_deref())
            .and_then(|name| facilities.lookup_facility(name))
        else {
            continue;
        };
        let old = battle.quarters(unit.id);
        let mut q = old.unwrap_or_default();
        apply_marks_to_quarters(&mut q, marks);
        if old != Some(q) {
            assert!(battle.configure_quarters(unit.id, q));
        }
    }
}

/// Production visit order. `save_stamp` does not cover this list.
fn cloning_order(battle: &Battle) -> Vec<u32> {
    let mut cursor = 0;
    std::iter::from_fn(|| {
        battle
            .next_cloning_site(SIDE_PLAYER, &mut cursor)
            .map(|u| u.id)
    })
    .collect()
}

fn admission_rules() -> Facilities {
    Facilities {
        any_facility: true,
        facilities: HashMap::from([
            (
                "lab".into(),
                FacilityMarks {
                    cloning: true,
                    spyable: true,
                    ..Default::default()
                },
            ),
            (
                "clinic".into(),
                FacilityMarks {
                    hospital: true,
                    repairable: Some(false),
                    ..Default::default()
                },
            ),
            (
                "crew".into(),
                FacilityMarks {
                    infiltrate: true,
                    refund: 70,
                    ..Default::default()
                },
            ),
        ]),
        ..Default::default()
    }
}

#[test]
fn every_admission_partition_commits_in_roster_order() {
    let rows = [
        Some("Lab"),
        Some("Lab"),
        Some("LAB"),
        Some("Crew"),
        Some("Lab"), // dead
        None,
        Some("Clinic"),
        Some("Lab"),
        Some("Lab"),
    ];
    let id = |i: usize| (i as u32 + 1) * 10;
    let units: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, name)| Unit {
            id: id(i),
            side: SIDE_PLAYER,
            x: i as i32,
            y: 0,
            hp: if i == 4 { 0 } else { 100 },
            kind: if *name == Some("Crew") {
                KIND_INFANTRY
            } else {
                KIND_BASE
            },
        })
        .collect();
    let mut fac = admission_rules();
    fac.ingest(&cash_sections("3", "10", "0"));
    fac.types.insert("lab".into(), fac.types["oilx"]);
    fac.types.insert("clinic".into(), fac.types["fix"]);
    // The same buffers serve every partition, so the block count also shrinks.
    for cuts in 0u32..1 << (rows.len() - 1) {
        let mut blocks = Vec::new();
        let mut start = 0;
        for end in 1..=rows.len() {
            if end == rows.len() || cuts & (1 << (end - 1)) != 0 {
                blocks.push(start..end);
                start = end;
            }
        }
        fac.blocks.resize_with(blocks.len(), FacilityBlock::default);

        let mut meta = HashMap::new();
        for (i, name) in rows.iter().enumerate() {
            if let Some(name) = name {
                insert_meta(&mut meta, id(i), name);
            }
        }
        let mut direct = Battle::new(12, 12, units.clone(), Vec::new());
        let mut split = Battle::new(12, 12, units.clone(), Vec::new());
        // Two labs leave the list and come back. They rejoin at its end.
        for (name, expected) in [
            ("Lab", vec![10, 20, 30, 80, 90]),
            ("Clinic", vec![10, 30, 90]),
            ("Lab", vec![10, 30, 90, 20, 80]),
        ] {
            insert_meta(&mut meta, 20, name);
            insert_meta(&mut meta, 80, name);
            bind_direct(&fac, &mut direct, &meta);
            // Later blocks may finish first.
            for (rows, changed) in blocks.iter().cloned().zip(&mut fac.blocks).rev() {
                Facilities::observe_admission(
                    &split,
                    &meta,
                    &fac.facilities,
                    &fac.types,
                    rows,
                    changed,
                );
            }
            Facilities::commit_admission(&mut split, &mut fac.blocks);
            fac.sync_wells(&split);
            let mut wells = expected.clone();
            wells.sort_unstable();
            assert!(fac.wells.keys().copied().eq(wells));
            let clinics = if name == "Clinic" { 3 } else { 1 };
            assert_eq!(fac.healing[usize::from(SIDE_PLAYER)], [0, clinics]);
            assert_eq!(cloning_order(&direct), expected);
            assert_eq!(cloning_order(&split), expected, "cuts {cuts:#b}");
            for i in 0..rows.len() {
                assert_eq!(
                    direct.quarters_at(i),
                    split.quarters_at(i),
                    "cuts {cuts:#b}, row {i}"
                );
            }
            assert!(
                fac.blocks
                    .iter()
                    .all(|block| block.changes.is_empty() && block.providers.is_empty())
            );
        }
    }
}

#[test]
fn reused_id_takes_only_its_new_admission() {
    let base = |id: u32| Unit {
        id,
        side: SIDE_PLAYER,
        x: id as i32 * 2,
        y: 2,
        hp: 800,
        kind: KIND_BASE,
    };
    let mut battle = open_battle(vec![
        base(1),
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 10,
            y: 10,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        base(3),
        base(4),
    ]);
    let mut fac = admission_rules();
    let mut meta = HashMap::new();
    for id in [1, 3, 4] {
        insert_meta(&mut meta, id, "Lab");
    }
    assert!(battle.configure_quarters(
        4,
        Quarters {
            capacity: 5,
            claim_side: SIDE_ENEMY,
            ..Default::default()
        }
    ));
    fac.bind_quarters(&mut battle, &meta);
    assert_eq!(cloning_order(&battle), [1, 3, 4]);

    for (name, marks, sites) in [
        (
            "Clinic",
            Quarters {
                hospital: true,
                ..Default::default()
            },
            vec![1, 3],
        ),
        (
            "Lab",
            Quarters {
                cloning: true,
                spyable: true,
                ..Default::default()
            },
            vec![1, 3, 4],
        ),
    ] {
        battle.scenario_destroy(&[4]);
        meta.remove(&4);
        battle.tick();
        fac.bind_quarters(&mut battle, &meta);
        assert!(battle.quarters(4).is_none());
        assert_eq!(cloning_order(&battle), [1, 3]);

        assert!(battle.reinforce(base(4)));
        insert_meta(&mut meta, 4, name);
        fac.bind_quarters(&mut battle, &meta);
        assert_eq!(battle.quarters(4), Some(marks), "{name}");
        assert_eq!(cloning_order(&battle), sites, "{name}");
    }
}

#[test]
fn split_admission_matches_direct_binding_and_cloning_order() {
    let mut fac = admission_rules();
    // Grow, empty and shrink the roster on the same buffers.
    for count in [1usize, 4097, 0, 2, 2047, 2048, 2049] {
        let id = |i: usize| (i * 3 + 7) as u32;
        let mut meta = HashMap::new();
        let units: Vec<_> = (0..count)
            .map(|i| {
                let name = match i % 4 {
                    0 => "Lab",
                    1 => "Crew",
                    2 => "Clinic",
                    _ => "Other",
                };
                if i % 7 != 5 {
                    insert_meta(&mut meta, id(i), name);
                }
                Unit {
                    id: id(i),
                    side: SIDE_PLAYER,
                    x: (i % 64) as i32,
                    y: (i / 64) as i32,
                    hp: if i % 31 == 7 { 0 } else { 100 },
                    kind: if name == "Crew" {
                        KIND_INFANTRY
                    } else {
                        KIND_BASE
                    },
                }
            })
            .collect();
        let mut direct = Battle::new(64, 65, units.clone(), Vec::new());
        let mut split = Battle::new(64, 65, units, Vec::new());
        assert!(split.quarters_at(count).is_none());
        for turn in 0..3 {
            if turn == 1 && count > 0 {
                insert_meta(&mut meta, id(0), "CLINIC");
                if count > 1 {
                    insert_meta(&mut meta, id(count / 2 + 2), "Lab");
                }
                let q = Quarters {
                    capacity: 5,
                    repairable: true,
                    refund: 41,
                    ..Quarters::default()
                };
                assert!(direct.configure_quarters(id(count / 2), q));
                assert!(split.configure_quarters(id(count / 2), q));
            }
            bind_direct(&fac, &mut direct, &meta);
            fac.sync_quarters(&mut split, &meta);
            assert_eq!(cloning_order(&direct), cloning_order(&split));
            assert_eq!(direct.save_stamp(), split.save_stamp());
            assert_eq!(direct.sync_stamp(), split.sync_stamp());
            for i in 0..count {
                assert_eq!(
                    direct.quarters(id(i)).as_ref(),
                    split.quarters_at(i),
                    "turn {turn}, row {i}"
                );
            }
            assert!(fac.blocks.iter().all(|block| block.changes.is_empty()));
        }
    }
}
