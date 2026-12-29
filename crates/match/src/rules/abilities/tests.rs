use super::super::{Rules, Sections};
use super::{CountrySide, veteran_bit};

fn sections(entries: &[(&str, &[(&str, &str)])]) -> Sections {
    let mut map = Sections::new();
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

#[test]
fn unarmed_building_guard_defaults_to_simple_even_for_repair_facilities() {
    let ini = sections(&[
        ("BuildingTypes", &[("0", "A"), ("1", "B")]),
        ("A", &[("Strength", "100"), ("UnitRepair", "yes")]),
        ("B", &[("Strength", "100"), ("HasStupidGuardMode", "false")]),
    ]);
    let rules = Rules::new(&ini);
    let simple = |name| {
        rules
            .abilities(rules.get(name).unwrap().index)
            .unwrap()
            .simple_guard
    };
    assert!(simple("A"));
    assert!(!simple("B"));
}

#[test]
fn suppression_threshold_is_a_per_type_damage_value() {
    let ini = sections(&[
        ("VehicleTypes", &[("0", "A"), ("1", "B")]),
        ("A", &[("Strength", "100"), ("SuppressionThreshold", "17")]),
        ("B", &[("Strength", "100")]),
    ]);
    let rules = Rules::new(&ini);
    let threshold = |name| {
        rules
            .abilities(rules.get(name).unwrap().index)
            .unwrap()
            .suppression_threshold
    };
    assert_eq!(threshold("A"), 17);
    assert_eq!(threshold("B"), 0);
}

#[test]
fn launch_reselection_requires_type_opt_in() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "A"), ("1", "B")]),
        ("A", &[("Strength", "100"), ("ReselectIfLimboed", "yes")]),
        ("B", &[("Strength", "100")]),
    ]);
    let rules = Rules::new(&ini);
    let reselect = |name| {
        rules
            .abilities(rules.get(name).unwrap().index)
            .unwrap()
            .reselect_if_limboed
    };
    assert!(reselect("A"));
    assert!(!reselect("B"));
}

#[test]
fn crushing_tilt_defaults_on_and_can_be_disabled_per_type() {
    let ini = sections(&[
        ("VehicleTypes", &[("0", "A"), ("1", "B")]),
        ("A", &[("Strength", "100")]),
        ("B", &[("Strength", "100"), ("TiltsWhenCrushes", "no")]),
    ]);
    let rules = Rules::new(&ini);
    let tilt = |name| {
        rules
            .abilities(rules.get(name).unwrap().index)
            .unwrap()
            .tilts_when_crushing
    };
    assert!(tilt("A"));
    assert!(!tilt("B"));
}

#[test]
fn aircraft_turn_slowdown_and_attack_rate_preserve_explicit_zero() {
    let ini = sections(&[
        ("AircraftTypes", &[("0", "JET"), ("1", "STATIC")]),
        ("Attack", &[("Rate", "0.02")]),
        ("JET", &[("Strength", "100"), ("ROT", "3")]),
        (
            "STATIC",
            &[
                ("Strength", "100"),
                ("ROT", "0"),
                ("SlowdownDistance", "0"),
                ("PitchSpeed", ".9"),
                ("RollAngle", "-1"),
                ("PitchAngle", "0"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);
    let jet = rules.abilities(rules.get("JET").unwrap().index).unwrap();
    assert_eq!(jet.aircraft_turn_step32, 135);
    assert_eq!(jet.aircraft_attack_rate_ticks, 17);
    assert_eq!(jet.aircraft_slowdown_distance, 500);
    let stationary = rules.abilities(rules.get("STATIC").unwrap().index).unwrap();
    assert_eq!(stationary.aircraft_turn_step32, 0);
    assert_eq!(stationary.aircraft_slowdown_distance, 0);
    assert_eq!(jet.flight_attitude, Default::default());
    assert_eq!(stationary.flight_attitude.speed_milli, 900);
    assert_eq!(stationary.flight_attitude.roll_mdeg, 30_000);
    assert_eq!(stationary.flight_attitude.pitch_mdeg, 0);
}

#[test]
fn abilities_and_countries_index() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "SNIPE")]),
        ("BuildingTypes", &[("0", "OIL"), ("1", "GAGAP")]),
        (
            "Countries",
            &[("0", "Americans"), ("1", "Russians"), ("2", "Bad")],
        ),
        (
            "SNIPE",
            &[
                ("Strength", "100"),
                ("VeteranAbilities", "FASTER,FIREPOWER"),
                ("EliteAbilities", "SELF_HEAL,CLOAK"),
                ("Cloakable", "yes"),
                ("SelfHealing", "yes"),
                ("Ammo", "5"),
            ],
        ),
        (
            "OIL",
            &[
                ("Strength", "800"),
                ("ProduceCashStartup", "500"),
                ("ProduceCashAmount", "25"),
                ("ProduceCashDelay", "100"),
                ("InfantryGainSelfHeal", "2"),
            ],
        ),
        (
            "GAGAP",
            &[
                ("Strength", "600"),
                ("GapGenerator", "yes"),
                ("GapRadiusInCells", "10"),
                ("SpySat", "yes"),
            ],
        ),
        (
            "Americans",
            &[
                ("Side", "GDI"),
                ("Multiplay", "yes"),
                ("IncomeMult", "1"),
                ("VeteranInfantry", "E1,E2"),
            ],
        ),
        (
            "Russians",
            &[("Side", "NOD"), ("Multiplay", "yes"), ("IncomeMult", "1.1")],
        ),
        ("Bad", &[("Multiplay", "yes")]), // missing Side → skipped
    ]);
    let rules = Rules::new(&ini);
    let snipe = rules.get("SNIPE").unwrap();
    let ab = rules.abilities(snipe.index).expect("snipe abilities");
    assert_eq!(ab.veteran, veteran_bit::FASTER | veteran_bit::FIREPOWER);
    assert_eq!(
        ab.elite,
        veteran_bit::FASTER | veteran_bit::FIREPOWER | veteran_bit::SELF_HEAL | veteran_bit::CLOAK
    );
    assert!(ab.cloakable);
    assert!(ab.self_healing);
    assert_eq!(ab.ammo, 5);

    let oil = rules.get("OIL").unwrap();
    let cash = rules.abilities(oil.index).unwrap().produce_cash.unwrap();
    assert_eq!(cash.startup, 500);
    assert_eq!(cash.amount, 25);
    assert_eq!(cash.delay, 100);
    assert_eq!(
        rules.abilities(oil.index).unwrap().infantry_gain_self_heal,
        2
    );

    let gap = rules.get("GAGAP").unwrap();
    let gap_ab = rules.abilities(gap.index).unwrap();
    assert!(gap_ab.gap_generator);
    assert_eq!(gap_ab.gap_radius_cells, 10);
    assert!(gap_ab.spy_sat);

    let us = rules.country("Americans").unwrap();
    assert_eq!(us.side, CountrySide::Gdi);
    assert!(us.multiplay);
    assert_eq!(us.veteran_infantry, ["E1", "E2"]);
    let ru = rules.country("Russians").unwrap();
    assert_eq!(ru.side, CountrySide::Nod);
    assert!(ru.income_q16 > (1 << 16));
    assert!(rules.country("Bad").is_none());
    assert_eq!(rules.countries().count(), 2);

    // Sensors / AllowedToStart / occupy weapon names.
    let sensor_ini = sections(&[
        ("InfantryTypes", &[("0", "DOG")]),
        (
            "DOG",
            &[
                ("Strength", "100"),
                ("Sensors", "yes"),
                ("SensorsSight", "8"),
                ("SensorArray", "yes"),
                ("OccupyWeapon", "DogBite"),
                ("EliteOccupyWeapon", "DogElite"),
                ("Primary", "DogMouth"),
                ("AllowedToStartInMultiplayer", "no"),
            ],
        ),
    ]);
    let sensor_rules = Rules::new(&sensor_ini);
    let dog = sensor_rules.get("DOG").unwrap();
    let dab = sensor_rules.abilities(dog.index).unwrap();
    assert!(dab.sensors);
    assert!(dab.sensor_array);
    assert_eq!(dab.sensors_sight, 8);
    assert!(!dab.allowed_to_start);
    assert!(!sensor_rules.allowed_to_start(dog));
    assert_eq!(dab.occupy_weapon, "DogBite");
    assert_eq!(
        sensor_rules.crew_occupy_weapon(dog, true).as_deref(),
        Some("DogElite")
    );

    // Country Side wiring: Owner=Americans matches faction 0, not 1.
    let allied = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "MTNK")]),
        ("Countries", &[("0", "Americans"), ("1", "Russians")]),
        (
            "MTNK",
            &[
                ("Strength", "400"),
                ("Speed", "6"),
                ("Owner", "Americans"),
                ("Storage", "0"),
            ],
        ),
        ("Americans", &[("Side", "GDI"), ("Multiplay", "yes")]),
        ("Russians", &[("Side", "Nod"), ("Multiplay", "yes")]),
    ]));
    let tank = allied.get("MTNK").unwrap();
    assert!(allied.faction_owns(0, tank));
    assert!(!allied.faction_owns(1, tank));
    assert!(!allied.faction_owns(2, tank));
}

#[test]
fn ifv_gunner_elite_and_score_flags_resolve_once() {
    let ini = sections(&[
        ("VehicleTypes", &[("0", "FV")]),
        ("InfantryTypes", &[("0", "E1"), ("1", "SNIPE")]),
        (
            "FV",
            &[
                ("Weapon1FLH", "64,48,180"),
                ("Weapon2FLH", "88,0,176"),
                ("EliteWeapon2FLH", "90,4,170"),
                ("TurretOffset", "-12"),
                ("Strength", "200"),
                ("Speed", "6"),
                ("Gunner", "yes"),
                ("WeaponCount", "3"),
                ("Weapon1", "Rocket"),
                ("Weapon2", "MachineGun"),
                ("Weapon3", "SnipeGun"),
                ("EliteWeapon2", "EliteMG"),
                ("OpenTopped", "yes"),
                ("Primary", "Rocket"),
                ("ElitePrimary", "EliteRocket"),
                ("BerserkFriendly", "yes"),
                ("DontScore", "yes"),
            ],
        ),
        (
            "E1",
            &[
                ("Strength", "125"),
                ("IFVMode", "2"),
                ("OpenTransportWeapon", "0"),
                ("Primary", "M1Carbine"),
            ],
        ),
        (
            "SNIPE",
            &[
                ("Strength", "100"),
                ("IFVMode", "3"),
                ("Primary", "SnipeGun"),
                ("ElitePrimary", "EliteSnipe"),
            ],
        ),
        (
            "Rocket",
            &[
                ("Damage", "40"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "HE"),
            ],
        ),
        (
            "EliteRocket",
            &[
                ("Damage", "60"),
                ("Range", "6"),
                ("ROF", "15"),
                ("Warhead", "HE"),
            ],
        ),
        (
            "MachineGun",
            &[
                ("Damage", "15"),
                ("Range", "4"),
                ("ROF", "10"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "EliteMG",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "8"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "SnipeGun",
            &[
                ("Damage", "125"),
                ("Range", "8"),
                ("ROF", "40"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "EliteSnipe",
            &[
                ("Damage", "150"),
                ("Range", "9"),
                ("ROF", "30"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "M1Carbine",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
                ("FireInTransport", "yes"),
            ],
        ),
        (
            "HE",
            &[(
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
            )],
        ),
        (
            "SA",
            &[(
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
            )],
        ),
    ]);
    let rules = Rules::new(&ini);
    let fv = rules.get("FV").unwrap();
    let ab = rules.abilities(fv.index).expect("fv abilities");
    assert!(ab.gunner);
    assert!(ab.berserk_friendly);
    assert!(ab.dont_score);
    assert_eq!(ab.weapon_count, 3);
    assert_eq!(ab.gunner_modes.len(), 3);
    assert_eq!(ab.gunner_modes[0].primary.damage, 40);
    assert_eq!(ab.gunner_modes[1].primary.damage, 15);
    assert_eq!(ab.gunner_elite_modes[1].primary.damage, 25, "EliteWeapon2");
    assert_eq!(
        ab.gunner_elite_modes[0].primary.damage, 40,
        "fallback to Weapon1"
    );
    let socket = |modes: &[super::GunnerWeaponMode]| {
        modes
            .iter()
            .map(|m| {
                (
                    m.primary_ballistics.mount.flh,
                    m.primary_ballistics.mount.pivot,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        socket(&ab.gunner_modes),
        [([64, 48, 180], -12), ([88, 0, 176], -12), ([0; 3], -12)]
    );
    assert_eq!(
        socket(&ab.gunner_elite_modes),
        [([64, 48, 180], -12), ([90, 4, 170], -12), ([0; 3], -12)]
    );
    assert_eq!(ab.elite_primary_weapon.as_ref().unwrap().damage, 60);
    assert!(fv.open_topped);

    let e1 = rules.get("E1").unwrap();
    let eab = rules.abilities(e1.index).unwrap();
    assert_eq!(eab.ifv_mode, 2);
    assert_eq!(eab.open_transport_weapon, 0);

    let sn = rules.get("SNIPE").unwrap();
    let sab = rules.abilities(sn.index).unwrap();
    assert_eq!(sab.ifv_mode, 3);
    assert_eq!(sab.elite_primary_weapon.as_ref().unwrap().damage, 150);
    assert_eq!(sab.open_transport_weapon, -1);
}
