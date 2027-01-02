use super::general::{DEFAULT_CHRONO_HARV_TOO_FAR, MAX_CHRONO_HARV_TOO_FAR, MAX_HARVESTER_TOO_FAR};
use super::*;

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
fn missile_safety_altitude_is_a_signed_ground_clearance() {
    assert_eq!(
        Rules::new(&sections(&[])).general.missile_safety_altitude,
        500
    );
    for (value, expected) in [("invalid", 500), ("0", 0), ("-5", -5), ("730", 730)] {
        let ini = sections(&[("General", &[("MissileSafetyAltitude", value)])]);
        assert_eq!(Rules::new(&ini).general.missile_safety_altitude, expected);
    }
}

#[test]
fn multiplayer_aicm_wires_through_rules_general() {
    let missing = Rules::new(&sections(&[]));
    assert_eq!(missing.general.multiplayer_aicm, [0, 0, 0]);
    let explicit = Rules::new(&sections(&[("General", &[("MultiplayerAICM", "400,0,0")])]));
    assert_eq!(explicit.general.multiplayer_aicm, [400, 0, 0]);
}

#[test]
fn allows_ally_placement_key_default_and_base_normal_split() {
    let ini = sections(&[
        (
            "BuildingTypes",
            &[("0", "YARD"), ("1", "POWER"), ("2", "WALL"), ("3", "GATE")],
        ),
        ("VehicleTypes", &[("0", "MTNK")]),
        (
            "YARD",
            &[
                ("Strength", "1000"),
                ("Foundation", "4x4"),
                ("ConstructionYard", "yes"),
                // Historic misspelling is the real key; default absent → no.
                ("EligibileForAllyBuilding", "yes"),
            ],
        ),
        (
            "POWER",
            &[
                ("Strength", "750"),
                ("Foundation", "2x2"),
                ("Power", "200"),
                // Correct spelling must not be read.
                ("EligibleForAllyBuilding", "yes"),
            ],
        ),
        (
            "WALL",
            &[
                ("Strength", "300"),
                ("Foundation", "1x1"),
                ("Wall", "yes"),
                ("BaseNormal", "no"),
                ("EligibileForAllyBuilding", "YES"),
            ],
        ),
        (
            "GATE",
            &[
                ("Strength", "400"),
                ("Foundation", "1x2"),
                ("EligibileForAllyBuilding", "no"),
            ],
        ),
        (
            "MTNK",
            &[("Strength", "240"), ("EligibileForAllyBuilding", "yes")],
        ),
    ]);
    let rules = Rules::new(&ini);
    let yard = rules.get("YARD").unwrap().index;
    let power = rules.get("POWER").unwrap().index;
    let wall = rules.get("WALL").unwrap().index;
    let gate = rules.get("GATE").unwrap().index;
    let tank = rules.get("MTNK").unwrap().index;
    assert!(rules.allows_ally_placement(yard));
    assert!(rules.base_normal(yard));
    assert!(
        !rules.allows_ally_placement(power),
        "missing / wrong-spelling key stays no"
    );
    assert!(rules.base_normal(power), "BaseNormal still defaults yes");
    assert!(
        rules.allows_ally_placement(wall),
        "ally flag independent of BaseNormal"
    );
    assert!(!rules.base_normal(wall));
    assert!(!rules.allows_ally_placement(gate));
    assert!(rules.base_normal(gate));
    assert!(
        !rules.allows_ally_placement(tank),
        "vehicles never ally-anchor"
    );
    assert!(!rules.allows_ally_placement(u16::MAX));
}

#[test]
fn jumpjet_clearance_and_guard_rate_fallback() {
    for (configured, expected) in [("100", 208), ("207", 208), ("208", 208), ("249", 249)] {
        let rules = Rules::new(&sections(&[
            ("Guard", &[("Rate", ".030"), ("AARate", "0.0")]),
            ("InfantryTypes", &[("0", "TROOPER")]),
            (
                "TROOPER",
                &[("Locomotor", "Jumpjet"), ("JumpjetHeight", configured)],
            ),
        ]));
        let jet = rules.get("TROOPER").unwrap().jumpjet.unwrap();
        assert_eq!(jet.height, expected);
        assert_eq!(jet.ground_fire_up, 0);
        assert_eq!(jet.crash, None);
        assert_eq!(rules.general.guard_aa_ticks, Some(26));
    }
}

#[test]
fn guard_rates_distinguish_sub_tick_overrides_from_missing_values() {
    for (fields, guard, air) in [
        (&[][..], 14, Some(14)),
        (&[("Rate", ".030")][..], 26, Some(26)),
        (&[("Rate", ".030"), ("AARate", ".001")][..], 26, Some(0)),
        (&[("Rate", ".001"), ("AARate", "0")][..], 0, Some(0)),
        (&[("Rate", "0"), ("AARate", ".016")][..], 0, Some(14)),
        (&[("AARate", ".001")][..], 14, Some(0)),
        (&[("Rate", ".040")][..], 35, Some(35)),
    ] {
        let rules = Rules::new(&sections(&[
            ("Guard", fields),
            ("InfantryTypes", &[("0", "TROOPER")]),
            ("TROOPER", &[("Locomotor", "Jumpjet")]),
        ]));
        let jet = rules.get("TROOPER").unwrap().jumpjet.unwrap();
        assert_eq!(jet.guard_ticks, guard, "{fields:?}");
        assert_eq!(rules.general.guard_aa_ticks, air, "{fields:?}");
    }
}

#[test]
fn flight_turn_rate_and_braking_share_the_same_authored_key() {
    let rules = Rules::new(&sections(&[
        ("JumpjetControls", &[("TurnRate", "4")]),
        ("InfantryTypes", &[("0", "GUARD"), ("1", "SCOUT")]),
        ("VehicleTypes", &[("0", "ROTOR")]),
        (
            "GUARD",
            &[("Locomotor", "Jumpjet"), ("JumpJetTurnRate", "10")],
        ),
        (
            "ROTOR",
            &[("Locomotor", "Jumpjet"), ("JumpJetTurnRate", "6")],
        ),
        (
            "SCOUT",
            &[
                ("Locomotor", "Jumpjet"),
                ("JumpjetTurnRate", "7"),
                ("JumpJetTurn", "yes"),
                ("JumpJetTurnRate", "9"),
            ],
        ),
    ]));
    for (name, expected) in [("GUARD", 4), ("ROTOR", 4), ("SCOUT", 7)] {
        let unit = rules.get(name).unwrap();
        assert_eq!(unit.jumpjet.unwrap().turn_rate, expected, "{name}");
        assert_eq!(unit.jumpjet.unwrap().turn_to_fire, name == "SCOUT");
        assert_eq!(unit.body_turn, Some(expected * 45), "{name}");
    }
}

#[test]
fn crash_payload_is_resolved_once_with_explicit_primary_and_unarmed_cases() {
    let rules = Rules::new(&sections(&[
        (
            "AircraftTypes",
            &[("0", "A"), ("1", "B"), ("2", "C"), ("3", "D")],
        ),
        ("CombatDamage", &[("DeathWeapon", "DefaultLoss")]),
        (
            "A",
            &[
                ("Primary", "Cannon"),
                ("ElitePrimary", "Heavy"),
                ("DeathWeapon", "Burst"),
                ("DeathWeaponDamageModifier", ".1"),
            ],
        ),
        ("B", &[("Primary", "Cannon"), ("ElitePrimary", "Heavy")]),
        ("C", &[("Strength", "300")]),
        ("D", &[("Crashable", "no")]),
        ("Cannon", &[("Damage", "75"), ("Warhead", "HE")]),
        ("Heavy", &[("Damage", "105"), ("Warhead", "HE")]),
        ("Burst", &[("Damage", "250"), ("Warhead", "HE")]),
        ("DefaultLoss", &[("Warhead", "HE")]),
        ("HE", &[("CellSpread", "1.5"), ("Verses", "100%,100%,100%")]),
    ]));
    for (name, damages) in [("A", [25, 25]), ("B", [75, 105]), ("C", [150, 150])] {
        let index = rules.get(name).unwrap().index;
        let payloads = rules.death_payloads[&(index, 0)];
        assert_eq!(payloads.map(|v| v.unwrap().blast.damage), damages);
        assert_eq!(payloads[0].unwrap().blast.spread_256, 384);
    }
    let grounded = rules.get("D").unwrap();
    assert!(!grounded.naval.crashable);
    assert!(!rules.death_payloads.contains_key(&(grounded.index, 0)));
}

#[test]
fn death_payloads_bind_ground_units_radiation_and_numbered_suicide_modes() {
    let rules = Rules::new(&sections(&[
        ("BuildingTypes", &[("0", "Generator")]),
        (
            "VehicleTypes",
            &[("0", "Truck"), ("1", "Carrier"), ("2", "Passive")],
        ),
        (
            "Generator",
            &[
                ("Explodes", "yes"),
                ("DeathWeapon", "Hot"),
                ("DeathWeaponDamageModifier", ".5"),
            ],
        ),
        ("Truck", &[("Explodes", "yes"), ("DeathWeapon", "Small")]),
        (
            "Carrier",
            &[
                ("Gunner", "yes"),
                ("WeaponCount", "2"),
                ("Weapon1", "Normal"),
                ("Weapon2", "Small"),
                ("DeathWeapon", "Hot"),
            ],
        ),
        ("Passive", &[("DeathWeapon", "Hot"), ("Secondary", "Small")]),
        ("Normal", &[("Damage", "10"), ("Warhead", "Burst")]),
        (
            "Small",
            &[
                ("Damage", "300"),
                ("Suicide", "yes"),
                ("Warhead", "Burst"),
                ("RadLevel", "100"),
            ],
        ),
        (
            "Hot",
            &[("Damage", "600"), ("Warhead", "Fire"), ("RadLevel", "500")],
        ),
        ("Burst", &[("CellSpread", "8"), ("AnimList", "FLASH")]),
        ("Fire", &[("CellSpread", "10"), ("AnimList", "FIRE")]),
    ]));
    let key = |name, mode| (rules.get(name).unwrap().index, mode);
    let payload = |name, mode| rules.death_payloads[&key(name, mode)][0].unwrap();
    let plant = payload("Generator", 0);
    assert_eq!(plant.blast.damage, 300);
    assert_eq!(plant.blast.spread_256, 2560);
    assert_eq!(plant.radiation.unwrap().0, 500);
    assert_eq!(&plant.anim[..4], b"FIRE");
    let truck = payload("Truck", 0);
    assert_eq!(truck.blast.damage, 300);
    assert_eq!(truck.radiation.unwrap().0, 100);
    assert_eq!(&truck.anim[..5], b"FLASH");
    assert_eq!(payload("Carrier", 1).blast.damage, 600);
    assert!(!rules.death_payloads.contains_key(&key("Carrier", 0)));
    assert!(!rules.death_payloads.contains_key(&key("Passive", 0)));
}

#[test]
fn attached_charges_use_the_global_warhead_instead_of_the_bombers_weapon() {
    let base = [
        ("InfantryTypes", &[("0", "Bomber")][..]),
        (
            "Bomber",
            &[
                ("Explodes", "yes"),
                ("Primary", "Plant"),
                ("ElitePrimary", "PlantE"),
            ],
        ),
        ("Plant", &[("Damage", "400"), ("Warhead", "Arm")]),
        ("PlantE", &[("Damage", "600"), ("Warhead", "Arm")]),
        ("Arm", &[("IvanBomb", "yes")]),
        (
            "Boom",
            &[
                ("Verses", "100%,50%"),
                ("CellSpread", "1.5"),
                ("PercentAtMax", ".25"),
                ("InfDeath", "6"),
                ("AffectsAllies", "no"),
                ("AnimList", "FLASH"),
            ],
        ),
    ];
    let with = |combat: &'static [(&str, &str)]| {
        let mut list = base.to_vec();
        list.push(("CombatDamage", combat));
        Rules::new(&sections(&list))
    };
    let rules = with(&[("IvanWarhead", "boom"), ("IvanDamage", "450")]);
    // The death weapon of either rank only says that a charge is armed.
    let index = rules.get("Bomber").unwrap().index;
    for payload in rules.death_payloads[&(index, 0)] {
        let payload = payload.unwrap();
        assert!(payload.effects.ivan_bomb && payload.blast.spread_256 == 0);
    }
    let charge = rules.charge_payload.unwrap();
    assert_eq!(charge.blast.damage, 450);
    assert_eq!(
        (charge.blast.spread_256, charge.blast.edge_1000),
        (384, 250)
    );
    assert_eq!(charge.blast.verses[..3], [1000, 500, 1000]);
    assert_eq!(charge.blast.infantry_death, 6);
    assert!(!charge.blast.affects_allies);
    assert_eq!(&charge.anim[..5], b"FLASH");
    assert_ne!(charge.impact_id, 0);
    assert!(charge.radiation.is_none());

    let rules = with(&[("IvanWarhead", "Boom")]);
    assert_eq!(rules.charge_payload.unwrap().blast.damage, 100);
    assert_eq!(rules.general.combat.ivan_timed_delay, 450);
    assert!(with(&[]).charge_payload.is_none());
}

#[test]
fn jumpjet_controls_are_overridden_per_airframe_only() {
    let rules = Rules::new(&sections(&[
        ("Guard", &[("Rate", ".030"), ("AARate", ".016")]),
        (
            "JumpjetControls",
            &[("Speed", "17"), ("Climb", "7"), ("CruiseHeight", "625")],
        ),
        ("InfantryTypes", &[("0", "TROOPER")]),
        ("VehicleTypes", &[("0", "COPTER")]),
        ("AircraftTypes", &[("0", "PLANE")]),
        (
            "TROOPER",
            &[
                ("Locomotor", "Jumpjet"),
                ("JumpJetSpeed", "30"),
                ("JumpjetHeight", "500"),
                ("Speed", "9"),
                ("JumpjetClimb", "20"),
                ("BalloonHover", "yes"),
                ("Crashable", "yes"),
                ("JumpjetCrash", "25"),
                ("FireUp", "2"),
            ],
        ),
        (
            "COPTER",
            &[
                ("Locomotor", "Jumpjet"),
                ("HoverAttack", "yes"),
                ("DeployToLand", "yes"),
                ("DeployFrames", "11"),
                ("DeployFrameTicks", "9"),
                ("FireUp", "3"),
                ("IsSimpleDeployer", "yes"),
                ("DeployFire", "yes"),
                ("Primary", "CANNON"),
                ("Secondary", "ARTILLERY"),
            ],
        ),
        ("CANNON", &[("Damage", "8"), ("ROF", "4"), ("Range", "5")]),
        (
            "ARTILLERY",
            &[("Damage", "100"), ("ROF", "15"), ("Range", "12")],
        ),
        (
            "PLANE",
            &[("Locomotor", "Aircraft"), ("MovementZone", "Fly")],
        ),
    ]));
    let trooper = rules.get("TROOPER").unwrap();
    assert_eq!(trooper.speed, 9);
    let jet = trooper.jumpjet.unwrap();
    assert_eq!((jet.speed, jet.height, jet.climb), (30, 500, 20));
    assert_eq!(jet.crash, Some(25));
    assert_eq!(jet.guard_ticks, 26);
    assert_eq!(jet.ground_fire_up, 2);
    assert_eq!(rules.general.guard_aa_ticks, Some(14));
    assert!(jet.balloon_hover && !jet.deploy_to_land);
    assert_eq!((jet.deploy_frames, jet.deploy_frame_ticks), (0, 0));
    let rotor = rules.get("COPTER").unwrap().jumpjet.unwrap();
    assert_eq!((rotor.deploy_frames, rotor.deploy_frame_ticks), (11, 9));
    assert_eq!(rotor.ground_fire_up, 0);
    assert_eq!((rotor.speed, rotor.height, rotor.climb), (17, 625, 7));
    assert!(rotor.hover_attack && rotor.deploy_to_land && !rotor.balloon_hover);
    assert!(rules.get("COPTER").unwrap().brace);
    assert!(rules.get("COPTER").unwrap().infantry_deploy.is_none());
    assert!(rules.get("PLANE").unwrap().jumpjet.is_none());
}

#[test]
fn wakes_follow_locomotor_and_static_submersible_rules() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[("0", "A"), ("1", "B"), ("2", "C"), ("3", "D"), ("4", "E")],
        ),
        ("A", &[("Locomotor", "Ship")]),
        ("B", &[("Locomotor", SHIP_CLSID)]),
        (
            "C",
            &[
                ("Locomotor", "Ship"),
                ("Underwater", "yes"),
                ("Naval", "yes"),
            ],
        ),
        ("D", &[("Locomotor", "Hover")]),
        ("E", &[("Locomotor", "Jumpjet")]),
    ]);
    let rules = Rules::new(&ini);
    let periods = ["A", "B", "C", "D", "E"].map(|t| rules.get(t).unwrap().naval.wake_period);
    assert_eq!(periods, [8, 8, 0, 10, 0]);
}

#[test]
fn explicit_ground_speed_overrides_preserve_fixed_drives() {
    use rera21_sim::battle::ShipRules;
    let rules = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "DIRECT"), ("1", "ROLL")]),
        ("DIRECT", &[("Locomotor", "Vehicle"), ("Accelerates", "no")]),
        (
            "ROLL",
            &[
                ("Locomotor", "Vehicle"),
                ("AccelerationFactor", ".05"),
                ("DeaccelerationFactor", ".01"),
                ("SlowdownDistance", "333"),
            ],
        ),
    ]));
    assert!(rules.get("DIRECT").unwrap().naval.ship.is_none());
    assert_eq!(
        rules.get("ROLL").unwrap().naval.ship,
        Some(ShipRules::new(true, 50_000, 10_000, 333))
    );
}

#[test]
fn conventional_harvester_uses_configured_throttle_without_a_teleporter() {
    use rera21_sim::battle::ShipRules;
    let rules = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "TRUCK"), ("1", "CAR")]),
        (
            "TRUCK",
            &[
                ("Harvester", "yes"),
                ("Locomotor", "Vehicle"),
                ("Speed", "4"),
                ("AccelerationFactor", "0.05"),
                ("SlowdownDistance", "400"),
            ],
        ),
        ("CAR", &[("Locomotor", "Vehicle"), ("Speed", "4")]),
    ]));
    let truck = rules.get("TRUCK").unwrap();
    assert_eq!(
        truck.naval.ship,
        Some(ShipRules::new(true, 50_000, 2_000, 400))
    );
    assert_eq!(truck.naval.wake_period, 0);
    assert_eq!(
        rules.get("CAR").unwrap().naval.ship,
        Some(ShipRules::new(true, 30_000, 2_000, 500))
    );
}

#[test]
fn refinery_recall_keeps_ground_drive_for_ordinary_movement() {
    use rera21_sim::battle::ShipRules;
    let rules = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "HAUL"), ("1", "WARP")]),
        (
            "HAUL",
            &[
                ("Harvester", "yes"),
                ("Teleporter", "yes"),
                ("Storage", "20"),
                ("Locomotor", "Chrono"),
                ("Speed", "4"),
                ("MovementZone", "Crusher"),
            ],
        ),
        ("WARP", &[("Teleporter", "yes"), ("Locomotor", "Chrono")]),
    ]));
    let hauler = rules.get("HAUL").unwrap();
    assert_eq!(hauler.locomotor, Some(LocomotorKind::Drive));
    assert!(hauler.fixed_route);
    assert!(rules.miner_profile("HAUL").unwrap().teleporter);
    assert_eq!(
        hauler.naval.ship,
        Some(ShipRules::new(true, 30_000, 2_000, 500))
    );
    assert_eq!(hauler.naval.wake_period, 0);
    let warper = rules.get("WARP").unwrap();
    assert_eq!(warper.locomotor, Some(LocomotorKind::Chrono));
    assert!(warper.fixed_route);
    assert!(warper.naval.ship.is_none());
}

#[test]
fn ship_motion_binds_only_to_a_water_drive_and_is_independent_of_wakes() {
    use rera21_sim::battle::ShipRules;
    let ini = sections(&[
        (
            "VehicleTypes",
            &[("0", "A"), ("1", "B"), ("2", "C"), ("3", "D"), ("4", "E")],
        ),
        ("A", &[("Locomotor", "Ship"), ("Naval", "yes")]),
        (
            "B",
            &[
                ("Locomotor", SHIP_CLSID),
                ("SpeedType", "Float"),
                ("Underwater", "yes"),
                ("AccelerationFactor", ".05"),
                ("DeaccelerationFactor", ".005"),
                ("SlowdownDistance", "247"),
            ],
        ),
        (
            "C",
            &[("Locomotor", "Ship"), ("MovementZone", "Amphibious")],
        ),
        ("D", &[("Locomotor", "Hover"), ("Naval", "yes")]),
        (
            "E",
            &[
                ("Locomotor", "Ship"),
                ("MovementZone", "Water"),
                ("Accelerates", "no"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);
    let ship = |id| rules.get(id).unwrap().naval.ship;
    assert_eq!(ship("A"), Some(ShipRules::new(true, 30_000, 2_000, 500)));
    assert_eq!(ship("B"), Some(ShipRules::new(true, 50_000, 5_000, 247)));
    assert_eq!(ship("C"), None);
    assert_eq!(ship("D"), None);
    assert_eq!(ship("E"), Some(ShipRules::new(false, 30_000, 2_000, 500)));
}

#[test]
fn surface_speeds_bind_percentages_fractions_and_explicit_zeroes() {
    use rera21_sim::map::terrain::{LandKind, SpeedClass};
    let rules = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "SCOUT")]),
        (
            "SCOUT",
            &[("Locomotor", "Vehicle"), ("SpeedType", " wheel ")],
        ),
        (
            "Rough",
            &[("Track", "100%"), ("Wheel", "0.4"), ("Foot", "invalid")],
        ),
        ("Beach", &[("Track", "0%"), ("FloatBeach", "100%")]),
    ]));
    assert_eq!(
        rules.get("SCOUT").unwrap().speed_class,
        Some(SpeedClass::Wheel)
    );
    let speeds = rules.land_speeds;
    assert_eq!(speeds.get(LandKind::Rough, SpeedClass::Track), 1000);
    assert_eq!(speeds.get(LandKind::Rough, SpeedClass::Wheel), 400);
    assert_eq!(speeds.get(LandKind::Rough, SpeedClass::Foot), 700);
    assert_eq!(speeds.get(LandKind::Beach, SpeedClass::Track), 0);
    assert_eq!(speeds.get(LandKind::Beach, SpeedClass::FloatBeach), 1000);
}

#[test]
fn drive_grades_bind_independently_of_surface_speeds() {
    let speeds = Rules::new(&sections(&[(
        "General",
        &[
            ("TrackedUphill", "0.5"),
            ("TrackedDownhill", "80%"),
            ("WheeledUphill", "0.6"),
            ("WheeledDownhill", "90%"),
        ],
    )]))
    .land_speeds;
    assert_eq!((speeds.tracked_uphill, speeds.tracked_downhill), (500, 800));
    assert_eq!((speeds.wheeled_uphill, speeds.wheeled_downhill), (600, 900));

    let speeds = Rules::new(&sections(&[(
        "General",
        &[("TrackedUphill", "0"), ("WheeledDownhill", "invalid")],
    )]))
    .land_speeds;
    assert_eq!((speeds.tracked_uphill, speeds.tracked_downhill), (0, 1200));
    assert_eq!(
        (speeds.wheeled_uphill, speeds.wheeled_downhill),
        (1000, 1200)
    );
}

#[test]
fn movement_scale_from_locomotor_names_and_clsids() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[
                ("0", "SHIPU"),
                ("1", "TANKU"),
                ("2", "CHRONOU"),
                ("3", "HOVERU"),
                ("4", "CLSIDSHIP"),
                ("5", "CLSIDINF"),
                ("6", "UNKNOWNLOC"),
                ("7", "EMPTYLOC"),
            ],
        ),
        ("InfantryTypes", &[("0", "FOOTU")]),
        ("SHIPU", &[("Locomotor", "Ship"), ("Speed", "6")]),
        (
            "TANKU",
            &[
                ("Locomotor", "vehicle"),
                ("Speed", "6"),
                ("Accelerates", "yes"),
                ("AccelerationFactor", "0.01"),
            ],
        ),
        ("CHRONOU", &[("Locomotor", "Chrono"), ("Speed", "10")]),
        ("HOVERU", &[("Locomotor", "Hover"), ("Speed", "8")]),
        ("FOOTU", &[("Locomotor", "Infantry"), ("Speed", "4")]),
        (
            "CLSIDSHIP",
            &[("Locomotor", "{2BEA74E1-7CCA-11d3-BE14-00104B62A16C}")],
        ),
        (
            "CLSIDINF",
            &[("Locomotor", "{4A582744-9839-11d1-B709-00A024DDAFD1}")],
        ),
        ("UNKNOWNLOC", &[("Locomotor", "WarpDrive"), ("Speed", "5")]),
        ("EMPTYLOC", &[("Speed", "5")]),
    ]);
    let rules = Rules::new(&ini);
    assert_eq!(rules.get("SHIPU").unwrap().movement_scale, 65);
    assert_eq!(rules.get("SHIPU").unwrap().speed, 6);
    assert_eq!(rules.get("TANKU").unwrap().movement_scale, 65);
    assert_eq!(
        rules.get("TANKU").unwrap().locomotor,
        Some(LocomotorKind::Drive)
    );
    assert_eq!(rules.get("TANKU").unwrap().drive_acceleration, Some(10));
    assert_eq!(rules.get("CLSIDSHIP").unwrap().drive_acceleration, None);
    assert_eq!(
        rules.get("CHRONOU").unwrap().locomotor,
        Some(LocomotorKind::Chrono)
    );
    assert_eq!(
        rules.get("CLSIDINF").unwrap().locomotor,
        Some(LocomotorKind::Foot)
    );
    assert_eq!(rules.get("CHRONOU").unwrap().movement_scale, 65);
    assert_eq!(rules.get("HOVERU").unwrap().movement_scale, 100);
    assert_eq!(rules.get("FOOTU").unwrap().movement_scale, 100);
    assert_eq!(rules.get("CLSIDSHIP").unwrap().movement_scale, 65);
    assert_eq!(rules.get("CLSIDINF").unwrap().movement_scale, 100);
    assert_eq!(rules.get("UNKNOWNLOC").unwrap().movement_scale, 0);
    assert_eq!(rules.get("UNKNOWNLOC").unwrap().speed, 5);
    assert_eq!(rules.get("EMPTYLOC").unwrap().movement_scale, 0);
}

#[test]
fn indexes_kinds_weapons_and_millipercent_verses() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "E1"), ("1", "ENGINEER")]),
        ("VehicleTypes", &[("0", "HARV")]),
        ("AircraftTypes", &[("0", "ORCA")]),
        ("BuildingTypes", &[("0", "GAREFN"), ("1", "FACT")]),
        (
            "E1",
            &[
                ("Strength", "125"),
                ("Speed", "4"),
                ("Sight", "5"),
                ("Cost", "200"),
                ("Power", "0"),
                ("Image", "E1"),
                ("Owner", "British,French"),
                ("Prerequisite", "BARRACKS,PROC"),
                ("Armor", "none"),
                ("Primary", "M1Carbine"),
                ("Secondary", "none"),
            ],
        ),
        (
            "ENGINEER",
            &[
                ("Strength", "50"),
                ("NeedsEngineer", "yes"),
                ("Sight", "99"),
                ("Primary", "none"),
            ],
        ),
        (
            "HARV",
            &[
                ("Strength", "1000"),
                ("ResourceGatherer", "yes"),
                ("Harvester", "no"),
                ("Speed", "3"),
                ("Armor", "heavy"),
            ],
        ),
        (
            "ORCA",
            &[("Strength", "150"), ("Speed", "14"), ("Sight", "8")],
        ),
        (
            "GAREFN",
            &[
                ("Strength", "1000"),
                ("Refinery", "yes"),
                ("Power", "-50"),
                ("Cost", "2000"),
                ("Factory", ""),
            ],
        ),
        (
            "FACT",
            &[
                ("Strength", "1000"),
                ("Factory", "BuildingType"),
                ("Armor", "wood"),
            ],
        ),
        (
            "M1Carbine",
            &[
                ("Damage", "25"),
                ("Range", "5.5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        ("SA", &[("Verses", "100%,100%,100%,50%,25%,100%")]),
    ]);

    let rules = Rules::new(&ini);
    let e1 = rules.get("e1").expect("case-insensitive get");
    assert_eq!(e1.kind, 0);
    assert_eq!(e1.strength, 125);
    assert_eq!(e1.speed, 4);
    assert_eq!(e1.sight, 5);
    assert_eq!(e1.cost, 200);
    assert_eq!(e1.owner, vec!["British", "French"]);
    assert_eq!(e1.prerequisites, vec!["BARRACKS", "PROC"]);
    assert_eq!(e1.mobility, 0);
    assert_eq!(e1.movement_scale, 0);
    assert_eq!(e1.tech_level, 0);
    assert_eq!(e1.build_cat, "");
    assert_eq!(e1.deploys_into, "");
    assert_eq!(e1.undeploys_into, "");
    assert_eq!(e1.passengers, 0);
    assert_eq!(e1.size, 1);
    assert_eq!(e1.size_limit, 1);
    assert!(!e1.open_topped);
    assert!(!e1.brace);
    assert_eq!(e1.special, Special::default());
    assert_eq!(e1.naval, NavalProfile::default());
    assert!(e1.spin.is_none());
    assert!(e1.secondary.is_none());
    let primary = e1.primary.as_ref().expect("primary");
    assert_eq!(primary.damage, 25);
    assert_eq!(primary.range_256, 1408);
    assert_eq!(primary.rof, 20);
    assert_eq!(primary.warhead, "SA");
    assert_eq!(primary.verses, vec![1000, 1000, 1000, 500, 250, 1000]);
    // Missing Projectile → AA=false, AG=true → ground.
    assert_eq!(primary.targets, 1);
    // No projectile traits → instant; warhead defaults for edge / allies.
    assert_eq!(primary.ballistics.style, 0);
    assert_eq!(primary.ballistics.speed_256, 0);
    assert_eq!(primary.ballistics.spread_256, 0);
    assert_eq!(primary.ballistics.edge_1000, 1000);
    assert!(primary.ballistics.affects_allies);
    assert_eq!(primary.ballistics.anim, [0u8; 16]);
    // Missing Burst / BurstDelay → single-shot defaults.
    assert_eq!(primary.ballistics.burst, 0);
    assert_eq!(primary.ballistics.burst_delays, [0u8; 7]);
    // Missing MinimumRange; not a missile launcher.
    assert_eq!(primary.ballistics.minimum_256, 0);
    assert_eq!(primary.ballistics.launch_ticks, 0);

    let eng = rules.get("ENGINEER").unwrap();
    assert_eq!(eng.sight, 99);
    assert!(eng.primary.is_none());
    // NeedsEngineer ≠ Engineer; no special flags without explicit keys.
    assert!(!eng.special.engineer);
    assert_eq!(rules.overload, Overload::default());

    assert_eq!(rules.get("HARV").unwrap().kind, 1);
    assert!(rules.get("HARV").unwrap().harvester);
    assert_eq!(rules.get("ORCA").unwrap().kind, 1);
    assert_eq!(rules.get("ORCA").unwrap().mobility, 2);

    let refinery = rules.get("GAREFN").unwrap();
    assert_eq!(refinery.kind, 2);
    assert!(refinery.refinery);
    assert_eq!(refinery.power, -50);

    let fact = rules.get("FACT").unwrap();
    assert_eq!(fact.factory, "BuildingType");
    assert_eq!(fact.armor, "wood");
    assert_eq!(fact.image, "FACT");

    let ids: Vec<_> = rules.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["E1", "ENGINEER", "FACT", "GAREFN", "HARV", "ORCA"]
    );
}

#[test]
fn shore_access_preserves_the_ship_layer_and_distinguishes_amphibious_movers() {
    use rera21_sim::battle::{MOBILITY_AMPHIBIOUS, MOBILITY_FLY, MOBILITY_WATER};
    use rera21_sim::map::terrain::SpeedClass;
    let rules = Rules::new(&sections(&[
        (
            "VehicleTypes",
            &[("0", "LANDER"), ("1", "AMP"), ("2", "AIR")],
        ),
        (
            "LANDER",
            &[("SpeedType", " floatBeach "), ("Locomotor", "Ship")],
        ),
        ("AMP", &[("SpeedType", "Amphibious"), ("Naval", "yes")]),
        (
            "AIR",
            &[("SpeedType", "Amphibious"), ("MovementZone", "Fly")],
        ),
    ]));
    let ship = rules.get("LANDER").unwrap();
    assert_eq!(ship.mobility, MOBILITY_WATER);
    assert_eq!(ship.speed_class, Some(SpeedClass::FloatBeach));
    assert!(ship.naval.ship.is_some());
    assert_eq!(rules.get("AMP").unwrap().mobility, MOBILITY_AMPHIBIOUS);
    assert_eq!(rules.get("AIR").unwrap().mobility, MOBILITY_FLY);
}

#[test]
fn mobility_zones_and_production_fields() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "SEAL"), ("1", "FLIER")]),
        (
            "VehicleTypes",
            &[
                ("0", "DEST"),
                ("1", "HOVER"),
                ("2", "AMP"),
                ("3", "LAND"),
                ("4", "AMPNAV"),
            ],
        ),
        ("AircraftTypes", &[("0", "ORCA")]),
        (
            "SEAL",
            &[
                ("MovementZone", "Water"),
                ("TechLevel", "9"),
                ("BuildCat", "Soldier"),
            ],
        ),
        (
            "FLIER",
            &[
                ("MovementZone", "Fly"),
                ("SpeedType", "Hover"),
                ("Naval", "yes"),
            ],
        ),
        ("DEST", &[("SpeedType", "Float"), ("Naval", "no")]),
        ("HOVER", &[("SpeedType", "Hover")]),
        (
            "AMP",
            &[
                ("MovementZone", "AmphibiousDestroyer"),
                ("DeploysInto", "FORT"),
                ("UndeploysInto", "AMP"),
            ],
        ),
        ("LAND", &[("MovementZone", "Normal"), ("Naval", "yes")]),
        // Amphibious / Hover must beat Naval=yes.
        (
            "AMPNAV",
            &[("MovementZone", "Amphibious"), ("Naval", "yes")],
        ),
        ("ORCA", &[("MovementZone", "Normal")]),
    ]);
    let rules = Rules::new(&ini);

    assert_eq!(rules.get("SEAL").unwrap().mobility, 1);
    assert_eq!(rules.get("SEAL").unwrap().tech_level, 9);
    assert_eq!(rules.get("SEAL").unwrap().build_cat, "Soldier");

    // Explicit Fly wins over Hover / Naval.
    assert_eq!(rules.get("FLIER").unwrap().mobility, 2);

    assert_eq!(rules.get("DEST").unwrap().mobility, 1);
    assert_eq!(rules.get("HOVER").unwrap().mobility, 3);
    assert_eq!(rules.get("AMP").unwrap().mobility, 3);
    assert_eq!(rules.get("AMP").unwrap().deploys_into, "FORT");
    assert_eq!(rules.get("AMP").unwrap().undeploys_into, "AMP");

    // Naval=yes without fly/water/amphibious zone → water.
    assert_eq!(rules.get("LAND").unwrap().mobility, 1);
    assert_eq!(rules.get("AMPNAV").unwrap().mobility, 3);

    // AircraftTypes forces fly even if MovementZone is land-like.
    assert_eq!(rules.get("ORCA").unwrap().mobility, 2);

    assert_eq!(rules.iter().count(), 8);
}

#[test]
fn set_object_tech_level_mutates_indexed_only_and_isolates_reparse() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "E1"), ("1", "SEAL")]),
        ("E1", &[("TechLevel", "1"), ("Cost", "200")]),
        ("SEAL", &[("TechLevel", "9"), ("Cost", "1000")]),
    ]);
    let mut rules = Rules::new(&ini);
    assert_eq!(rules.get("E1").unwrap().tech_level, 1);

    // Disable, unlock, case-insensitive id; unknown never invented.
    assert!(rules.set_object_tech_level("E1", -1));
    assert_eq!(rules.get("E1").unwrap().tech_level, -1);
    assert!(rules.set_object_tech_level("e1", 2));
    assert_eq!(rules.get("E1").unwrap().tech_level, 2);
    assert!(!rules.set_object_tech_level("E1", 2), "repeat same level");
    assert!(!rules.set_object_tech_level("NOPE", 5));
    assert!(rules.get("NOPE").is_none());
    assert_eq!(
        rules.get("SEAL").unwrap().tech_level,
        9,
        "other ids untouched"
    );

    // Fresh Rules from the same sections restores original TechLevel.
    let fresh = Rules::new(&ini);
    assert_eq!(fresh.get("E1").unwrap().tech_level, 1);
    assert_eq!(rules.get("E1").unwrap().tech_level, 2);
}

#[test]
fn transport_fields_defaults_clamp_and_open_topped() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[
                ("0", "BARE"),
                ("1", "APC"),
                ("2", "HUGE"),
                ("3", "ZERO"),
                ("4", "BAD"),
            ],
        ),
        ("BARE", &[("Strength", "100")]),
        (
            "APC",
            &[
                ("Passengers", "5"),
                ("Size", "2"),
                ("SizeLimit", "3"),
                ("OpenTopped", "yes"),
            ],
        ),
        (
            "HUGE",
            &[
                ("Passengers", "999"),
                ("Size", "100"),
                ("SizeLimit", "80"),
                ("OpenTopped", "1"),
            ],
        ),
        (
            "ZERO",
            &[
                ("Passengers", "0"),
                ("Size", "0"),
                ("SizeLimit", "0"),
                ("OpenTopped", "no"),
            ],
        ),
        (
            "BAD",
            &[
                ("Passengers", "not-a-number"),
                ("Size", ""),
                ("SizeLimit", "1e309"),
                ("OpenTopped", "maybe"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);

    let bare = rules.get("BARE").unwrap();
    assert_eq!(bare.passengers, 0);
    assert_eq!(bare.size, 1);
    assert_eq!(bare.size_limit, 1);
    assert!(!bare.open_topped);

    let apc = rules.get("APC").unwrap();
    assert_eq!(apc.passengers, 5);
    assert_eq!(apc.size, 2);
    assert_eq!(apc.size_limit, 3);
    assert!(apc.open_topped);

    let huge = rules.get("HUGE").unwrap();
    assert_eq!(huge.passengers, u8::MAX);
    assert_eq!(huge.size, 100);
    assert_eq!(huge.size_limit, 80);
    assert!(huge.open_topped);

    // Size / SizeLimit floor at 1; Passengers may be 0.
    let zero = rules.get("ZERO").unwrap();
    assert_eq!(zero.passengers, 0);
    assert_eq!(zero.size, 1);
    assert_eq!(zero.size_limit, 1);
    assert!(!zero.open_topped);

    let bad = rules.get("BAD").unwrap();
    assert_eq!(bad.passengers, 0);
    assert_eq!(bad.size, 1);
    assert_eq!(bad.size_limit, 1);
    assert!(!bad.open_topped);
}

#[test]
fn defaults_infinite_range_and_decimal_verses() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "SNIPER")]),
        (
            "SNIPER",
            &[("Primary", "AWP"), ("Secondary", "None"), ("Sight", "")],
        ),
        (
            "AWP",
            &[
                ("Damage", "125"),
                ("Range", "-2"),
                ("ROF", "60"),
                ("Warhead", "HollowPoint"),
            ],
        ),
        ("HollowPoint", &[("Verses", "1,0.5,0%,200%")]),
    ]);
    let rules = Rules::new(&ini);
    let sniper = rules.get("SNIPER").unwrap();
    assert_eq!(sniper.sight, 1);
    let gun = sniper.primary.as_ref().unwrap();
    assert_eq!(gun.range_256, i32::MAX);
    assert_eq!(gun.verses, vec![1000, 500, 0, 2000]);
    assert_eq!(gun.targets, 1);
    assert!(sniper.secondary.is_none());
}

#[test]
fn armor_verses_percent_and_decimal_literals() {
    // Percent form: 100% → 1000, 0% → 0. Decimal form: 0.5 → 500.
    assert_eq!(parse_millipercent("100%"), Some(1000));
    assert_eq!(parse_millipercent("0%"), Some(0));
    assert_eq!(parse_millipercent("0.5"), Some(500));

    let ini = sections(&[
        ("InfantryTypes", &[("0", "GI")]),
        ("GI", &[("Primary", "M16"), ("Armor", "none")]),
        (
            "M16",
            &[
                ("Damage", "15"),
                ("Range", "4"),
                ("ROF", "15"),
                ("Warhead", "SAArmor"),
            ],
        ),
        ("SAArmor", &[("Verses", "100%,0%,0.5")]),
    ]);
    let rules = Rules::new(&ini);
    let gi = rules.get("GI").unwrap();
    assert_eq!(gi.armor, "none");
    let gun = gi.primary.as_ref().unwrap();
    assert_eq!(gun.verses, vec![1000, 0, 500]);
}

#[test]
fn clamps_malicious_values_and_skips_blank_types() {
    let huge = "X".repeat(MAX_NAME + 50);
    let owners = format!("{}B", "A,".repeat(69));
    let verses = std::iter::repeat_n("50%,", 37).collect::<String>();
    let ini = sections(&[
        (
            "VehicleTypes",
            &[("0", ""), ("1", "TANK"), ("2", huge.as_str())],
        ),
        (
            "TANK",
            &[
                ("Strength", "999999999999"),
                ("Speed", "-3"),
                ("Sight", "100"),
                ("Cost", "-10"),
                ("Owner", owners.as_str()),
                ("Primary", "Boom"),
            ],
        ),
        (
            "Boom",
            &[
                ("Damage", "not-a-number"),
                ("Range", "1e309"),
                ("ROF", "999999"),
                ("Warhead", "WH"),
            ],
        ),
        ("WH", &[("Verses", verses.as_str())]),
    ]);
    let rules = Rules::new(&ini);
    assert!(rules.get("").is_none());
    let tank = rules.get("TANK").unwrap();
    assert_eq!(tank.strength, i32::MAX);
    assert_eq!(tank.speed, 0);
    assert_eq!(tank.sight, 100);
    assert_eq!(tank.cost, 0);
    assert_eq!(tank.owner.len(), 70);
    assert_eq!(tank.owner.last().unwrap(), "B");
    let gun = tank.primary.as_ref().unwrap();
    assert_eq!(gun.damage, 0);
    assert_eq!(gun.rof, u16::MAX);
    assert_eq!(gun.verses.len(), 37);
    assert!(gun.verses.iter().all(|&v| v == 500));
    assert!(rules.get(&huge).is_none());
    assert_eq!(rules.get("TANK").map(|t| t.id.as_str()), Some("TANK"));
}

#[test]
fn dialog_reads_full_opening_count() {
    let raw = sections(&[(
        "MultiplayerDialogSettings",
        &[
            ("MinUnitCount", "12"),
            ("UnitCount", "300"),
            ("MaxUnitCount", "512"),
        ],
    )]);
    let mp = MpDialog::from_sections(&raw);
    assert_eq!(
        (mp.min_unit_count, mp.unit_count, mp.max_unit_count),
        (12, 300, 512)
    );
    assert_eq!(mp, Rules::new(&raw).mp);
}

#[test]
fn empty_sections_yield_empty_index() {
    let rules = Rules::new(&Sections::new());
    assert!(rules.get("E1").is_none());
    let _ = Rules::default();
}

#[test]
fn colliding_type_names_preserve_indices_and_shared_mutations() {
    let count = TechnoCatalog::PROBES + 3;
    let slots = (2 * count).next_power_of_two();
    // Exercise both the last slot and wraparound. Keep one missing id with
    // the same prefix of probes as the names admitted into the catalog.
    let mut names: Vec<_> = (0..100_000)
        .map(|i| format!("自訂Type{i}"))
        .filter(|name| TechnoCatalog::probes(name, slots).next() == Some(slots - 1))
        .take(count + 1)
        .collect();
    assert_eq!(names.len(), count + 1);
    let missing = names.pop().unwrap();
    let mut rows: Vec<_> = names
        .iter()
        .rev()
        .enumerate()
        .map(|(i, name)| (i.to_string(), name.clone()))
        .collect();
    rows.push((count.to_string(), names[0].to_ascii_lowercase()));
    let mut rules = Rules::new(&Sections::from([("VehicleTypes".into(), rows)]));
    names.sort();
    assert_eq!(rules.iter().count(), count);
    for (i, name) in names.iter().enumerate() {
        let query = format!("  {}\t", name.to_ascii_uppercase());
        assert!(rules.set_object_tech_level(&query, 1000 + i as i32));
        let t = rules.get(&query).unwrap();
        assert_eq!(usize::from(t.index), i);
        assert_eq!(t.tech_level, 1000 + i as i32);
        assert!(std::ptr::eq(t, rules.get_by_index(t.index).unwrap()));
        assert_eq!(rules.key_by_index(t.index).unwrap(), normalize_key(name));
    }
    assert!(rules.get(&missing).is_none());
    assert!(rules.get_by_index(u16::MAX).is_none());
}

#[test]
fn normalized_lookup_matches_normalize_key() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[("0", "HARV"), ("1", "CMIN"), ("2", "MTNK")],
        ),
        ("HARV", &[("Storage", "40"), ("Harvester", "yes")]),
        ("CMIN", &[("Storage", "20"), ("Harvester", "yes")]),
        ("MTNK", &[("Strength", "100")]),
        ("General", &[("ChronoHarvTooFar", "50")]),
    ]);
    let rules = Rules::new(&ini);
    let by_id: BTreeMap<_, _> = rules.iter().map(|t| (normalize_key(&t.id), t)).collect();
    let index = SectionIndex::build(&ini);

    let cases = [
        "HARV", "harv", "Harv", "  HARV  ", "\tCmin\n", "mtnk", "MTNK", "", "   ", "missing",
        "MISSING", "hárv", "哈RV",
    ];
    for id in cases {
        let key = normalize_key(id);
        assert_eq!(
            rules.get(id).map(|t| t.id.as_str()),
            by_id.get(&key).map(|t| t.id.as_str()),
            "Rules::get({id:?})"
        );
        assert_eq!(
            rules.miner_profile(id),
            rules.miners.get(&key).map(|definition| definition.profile),
            "miner_profile({id:?})"
        );
        assert_eq!(
            index.get(id).map(|e| e.len()),
            index.map.get(&key).map(|e| e.entries.len()),
            "SectionIndex::get({id:?})"
        );
    }

    let overlong = format!("  {}  ", "Z".repeat(MAX_NAME + 8));
    let over_key = normalize_key(&overlong);
    assert_eq!(
        rules.get(&overlong).map(|t| t.id.as_str()),
        by_id.get(&over_key).map(|t| t.id.as_str())
    );
    assert_eq!(
        rules.miner_profile(&overlong),
        rules
            .miners
            .get(&over_key)
            .map(|definition| definition.profile)
    );
    assert_eq!(
        index.get(&overlong).map(|e| e.len()),
        index.map.get(&over_key).map(|e| e.entries.len())
    );

    // Exact stack-bound ASCII length still matches normalize_key.
    let bound = "a".repeat(MAX_NAME);
    let bound_key = normalize_key(&bound);
    assert_eq!(
        rules.get(&bound).map(|t| t.id.as_str()),
        by_id.get(&bound_key).map(|t| t.id.as_str())
    );
    assert_eq!(
        index.get(&bound).map(|e| e.len()),
        index.map.get(&bound_key).map(|e| e.entries.len())
    );
}

#[test]
fn queue_capacity_default_and_general_maximum() {
    assert_eq!(Rules::default().queue_capacity, 30);
    assert_eq!(Rules::new(&Sections::new()).queue_capacity, 30);
    // Both RA2/YR rules use MaximumQueuedObjects=29 → capacity 30.
    let rules = Rules::new(&sections(&[("General", &[("MaximumQueuedObjects", "29")])]));
    assert_eq!(rules.queue_capacity, 30);
}

#[test]
fn queue_capacity_zero_clamp_and_illegal() {
    assert_eq!(
        Rules::new(&sections(&[("General", &[("MaximumQueuedObjects", "0")])])).queue_capacity,
        1
    );
    assert_eq!(
        Rules::new(&sections(&[(
            "General",
            &[("MaximumQueuedObjects", "100")]
        )]))
        .queue_capacity,
        101
    );
    assert_eq!(
        Rules::new(&sections(&[("General", &[("MaximumQueuedObjects", "-1")])])).queue_capacity,
        30
    );
    assert_eq!(
        Rules::new(&sections(&[(
            "General",
            &[("MaximumQueuedObjects", "bad")]
        )]))
        .queue_capacity,
        30
    );
}

#[test]
fn projectile_aa_ag_defaults_and_case() {
    use rera21_sim::battle::{TARGETS_AIR, TARGETS_ALL, TARGETS_GROUND, TARGETS_SURFACE_OBJECT};
    let ini = sections(&[
        (
            "VehicleTypes",
            &[
                ("0", "AGONLY"),
                ("1", "AAONLY"),
                ("2", "BOTH"),
                ("3", "NEITHER"),
            ],
        ),
        ("AGONLY", &[("Primary", "GroundGun")]),
        ("AAONLY", &[("Primary", "FlakGun")]),
        ("BOTH", &[("Primary", "FlexGun")]),
        ("NEITHER", &[("Primary", "DummyGun")]),
        (
            "GroundGun",
            &[
                ("Damage", "10"),
                ("Range", "5"),
                ("ROF", "10"),
                ("Projectile", "GroundProj"),
            ],
        ),
        (
            "FlakGun",
            &[
                ("Damage", "15"),
                ("Range", "8"),
                ("ROF", "12"),
                ("Projectile", "FlakProj"),
            ],
        ),
        (
            "FlexGun",
            &[
                ("Damage", "20"),
                ("Range", "6"),
                ("ROF", "15"),
                ("Projectile", "FlexProj"),
            ],
        ),
        (
            "DummyGun",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Projectile", "DummyProj"),
            ],
        ),
        // AG omitted → default true; AA omitted → default false.
        ("GroundProj", &[]),
        // Case-insensitive AA=yes, AG=no permits air but not cells.
        ("FlakProj", &[("AA", "Yes"), ("AG", "NO")]),
        ("FlexProj", &[("aa", "1"), ("ag", "true")]),
        ("DummyProj", &[("AA", "false"), ("AG", "0")]),
    ]);
    let rules = Rules::new(&ini);
    let mask = |id| rules.get(id).unwrap().primary.as_ref().unwrap().targets;
    assert_eq!(mask("AGONLY"), TARGETS_GROUND);
    assert_eq!(mask("AAONLY"), TARGETS_AIR | TARGETS_SURFACE_OBJECT);
    assert_eq!(mask("BOTH"), TARGETS_ALL);
    assert_eq!(mask("NEITHER"), TARGETS_SURFACE_OBJECT);
}

#[test]
fn ballistics_arcing_homing_instant_and_warhead_fields() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[
                ("0", "ARC"),
                ("1", "HOM"),
                ("2", "INV"),
                ("3", "LAS"),
                ("4", "BOLT"),
                ("5", "BARE"),
                ("6", "FRAC3"),
                ("7", "FRAC5"),
            ],
        ),
        ("ARC", &[("Primary", "ArcGun")]),
        ("HOM", &[("Primary", "HomGun")]),
        ("INV", &[("Primary", "InvGun")]),
        ("LAS", &[("Primary", "LasGun")]),
        ("BOLT", &[("Primary", "BoltGun")]),
        ("BARE", &[("Primary", "BareGun")]),
        ("FRAC3", &[("Primary", "Frac3Gun")]),
        ("FRAC5", &[("Primary", "Frac5Gun")]),
        (
            "ArcGun",
            &[
                ("Damage", "50"),
                ("Range", "8"),
                ("ROF", "40"),
                ("Speed", "100"),
                ("Projectile", "ArcProj"),
                ("Warhead", "SpreadWh"),
            ],
        ),
        (
            "HomGun",
            &[
                ("Damage", "30"),
                ("Range", "6"),
                ("ROF", "20"),
                ("Speed", "50"),
                ("Projectile", "HomProj"),
                ("Warhead", "AllyWh"),
            ],
        ),
        (
            "InvGun",
            &[
                ("Damage", "10"),
                ("Range", "5"),
                ("ROF", "10"),
                ("Speed", "80"),
                ("Projectile", "InvProj"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "LasGun",
            &[
                ("Damage", "40"),
                ("Range", "7"),
                ("ROF", "15"),
                ("Speed", "100"),
                ("IsLaser", "yes"),
                ("Projectile", "HomProj"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "BoltGun",
            &[
                ("Damage", "40"),
                ("Range", "7"),
                ("ROF", "15"),
                ("Speed", "100"),
                ("IsElectricBolt", "true"),
                ("Projectile", "HomProj"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "BareGun",
            &[
                ("Damage", "5"),
                ("Range", "3"),
                ("ROF", "10"),
                ("Projectile", "none"),
            ],
        ),
        (
            "Frac3Gun",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Projectile", "none"),
                ("Warhead", "Frac3Wh"),
            ],
        ),
        (
            "Frac5Gun",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Projectile", "none"),
                ("Warhead", "Frac5Wh"),
            ],
        ),
        // Arcing wins over ROT; speed forced to 96.
        ("ArcProj", &[("Arcing", "yes"), ("ROT", "5"), ("AA", "no")]),
        ("HomProj", &[("ROT", "3"), ("AG", "yes")]),
        ("InvProj", &[("ROT", "8"), ("Inviso", "yes")]),
        (
            "SpreadWh",
            &[
                ("Verses", "100%"),
                ("CellSpread", "2.7"),
                ("PercentAtMax", ".5"),
                ("AffectsAllies", "no"),
                ("AnimList", "bad name!,S_CLSN16,OTHER"),
            ],
        ),
        (
            "AllyWh",
            &[
                ("Verses", "100%"),
                ("CellSpread", "99"),
                ("PercentAtMax", ""),
                ("AnimList", "TOOLONGNAMEABCDEFG,OK-Name_1"),
            ],
        ),
        (
            "Frac3Wh",
            &[
                ("Verses", "100%"),
                ("CellSpread", ".3"),
                ("PercentAtMax", ".5"),
            ],
        ),
        ("Frac5Wh", &[("Verses", "100%"), ("CellSpread", ".5")]),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);

    let arc = rules.get("ARC").unwrap().primary.as_ref().unwrap();
    assert_eq!(arc.ballistics.style, 1);
    assert_eq!(arc.ballistics.gravity, 6);
    assert_eq!(arc.ballistics.speed_256, 0, "speed is solved at launch");
    // 2.7 * 256 = 691.2 → round → 691 (must not trunc to 2 cells first).
    assert_eq!(arc.ballistics.spread_256, 691);
    // PercentAtMax=.5 → 500 millipercent.
    assert_eq!(arc.ballistics.edge_1000, 500);
    assert!(!arc.ballistics.affects_allies);
    let mut anim = [0u8; 16];
    anim[..8].copy_from_slice(b"S_CLSN16");
    assert_eq!(arc.ballistics.anim, anim);
    // ROF / verses unchanged by ballistics parsing.
    assert_eq!(arc.rof, 40);
    assert_eq!(arc.verses, vec![1000]);

    let hom = rules.get("HOM").unwrap().primary.as_ref().unwrap();
    assert_eq!(hom.ballistics.style, 2);
    // 256 * 50 / 100 = 128
    assert_eq!(hom.ballistics.speed_256, 128);
    // Authored spreads above eight cells survive weapon and warhead parsing.
    assert_eq!(hom.ballistics.spread_256, 99 * 256);
    assert_eq!(rules.warhead(&hom.warhead).unwrap().spread_256, 99 * 256);
    // Empty PercentAtMax → default 1 → 1000.
    assert_eq!(hom.ballistics.edge_1000, 1000);
    assert!(hom.ballistics.affects_allies);
    let mut anim2 = [0u8; 16];
    anim2[..9].copy_from_slice(b"OK-Name_1");
    assert_eq!(hom.ballistics.anim, anim2);

    // CellSpread uses whole leptons. The fractional part is discarded.
    let frac3 = rules.get("FRAC3").unwrap().primary.as_ref().unwrap();
    assert_eq!(frac3.ballistics.spread_256, 76);
    assert_eq!(frac3.ballistics.edge_1000, 500);
    // .5 * 256 = 128.
    let frac5 = rules.get("FRAC5").unwrap().primary.as_ref().unwrap();
    assert_eq!(frac5.ballistics.spread_256, 128);

    assert_eq!(
        rules
            .get("INV")
            .unwrap()
            .primary
            .as_ref()
            .unwrap()
            .ballistics
            .style,
        0
    );
    assert_eq!(
        rules
            .get("LAS")
            .unwrap()
            .primary
            .as_ref()
            .unwrap()
            .ballistics
            .style,
        0
    );
    assert_eq!(
        rules
            .get("BOLT")
            .unwrap()
            .primary
            .as_ref()
            .unwrap()
            .ballistics
            .style,
        0
    );

    let bare = rules.get("BARE").unwrap().primary.as_ref().unwrap();
    assert_eq!(bare.ballistics, Ballistics::default());
}

#[test]
fn ballistics_speed_clamp_and_malformed_warhead() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[("0", "FAST"), ("1", "SLOW"), ("2", "JUNK")],
        ),
        ("FAST", &[("Primary", "FastGun")]),
        ("SLOW", &[("Primary", "SlowGun")]),
        ("JUNK", &[("Primary", "JunkGun")]),
        (
            "FastGun",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Speed", "200"),
                ("Projectile", "Track"),
                ("Warhead", "Weird"),
            ],
        ),
        (
            "SlowGun",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Speed", "0"),
                ("Projectile", "Track"),
                ("Warhead", "Weird"),
            ],
        ),
        (
            "JunkGun",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Speed", "not-a-speed"),
                ("Projectile", "Track"),
                ("Warhead", "Weird"),
            ],
        ),
        ("Track", &[("ROT", "1")]),
        (
            "Weird",
            &[
                ("CellSpread", "nope"),
                ("PercentAtMax", "NaN"),
                ("AffectsAllies", "maybe"),
                ("AnimList", "..,x.shp,"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);

    let fast = rules.get("FAST").unwrap().primary.as_ref().unwrap();
    assert_eq!(fast.ballistics.style, 2);
    assert_eq!(fast.ballistics.speed_256, 256);
    assert_eq!(fast.ballistics.spread_256, 0);
    // Malformed PercentAtMax falls back to default millipercent.
    assert_eq!(fast.ballistics.edge_1000, 1000);
    // Unrecognized AffectsAllies token keeps default true.
    assert!(fast.ballistics.affects_allies);
    assert_eq!(fast.ballistics.anim, [0u8; 16]);

    let slow = rules.get("SLOW").unwrap().primary.as_ref().unwrap();
    assert_eq!(slow.ballistics.style, 2);
    assert_eq!(slow.ballistics.speed_256, 1);

    let junk = rules.get("JUNK").unwrap().primary.as_ref().unwrap();
    assert_eq!(junk.ballistics.style, 2);
    assert_eq!(junk.ballistics.speed_256, 1);
}

#[test]
fn control_capacity_and_pulse_immunity_follow_the_session_profile() {
    let ini = sections(&[
        (
            "InfantryTypes",
            &[
                ("0", "Captor"),
                ("1", "Resistant"),
                ("2", "Numbered"),
                ("3", "Fixed"),
            ],
        ),
        ("BuildingTypes", &[("0", "Site")]),
        (
            "Captor",
            &[
                ("Primary", "Link"),
                ("ElitePrimary", "VeteranLink"),
                ("ImmuneToPsionics", "yes"),
            ],
        ),
        ("Numbered", &[("WeaponCount", "1"), ("Weapon1", "Link")]),
        ("Fixed", &[("Primary", "VeteranLink")]),
        ("Resistant", &[("ImmuneToPsionicWeapons", "yes")]),
        (
            "Link",
            &[
                ("Warhead", "Influence"),
                ("Damage", "10"),
                ("Damage", "2"),
                ("InfiniteMindControl", "yes"),
            ],
        ),
        ("VeteranLink", &[("Warhead", "Influence"), ("Damage", "10")]),
        ("Influence", &[("MindControl", "yes")]),
    ]);
    for campaign in [false, true] {
        for classic in [false, true] {
            let rules = Rules::for_session(&ini, campaign, classic);
            for id in ["Captor", "Numbered"] {
                let special = rules.get(id).unwrap().special;
                assert_eq!(special.capacity, if classic { 1 } else { 2 });
                assert_eq!(special.infinite, !classic);
            }
            let fixed = rules.get("Fixed").unwrap().special;
            assert_eq!(fixed.capacity, if classic { 1 } else { 10 });
            assert!(!fixed.infinite);
            for id in ["Captor", "Site"] {
                let special = rules.get(id).unwrap().special;
                assert!(special.immune);
                assert_eq!(special.immune_psionic_weapons, classic);
            }
            let resistant = rules.get("Resistant").unwrap().special;
            assert!(!resistant.immune);
            assert_eq!(resistant.immune_psionic_weapons, !classic);
        }
    }
}

#[test]
fn special_mind_control_capacity_flags_and_non_mc() {
    let ini = sections(&[
        (
            "InfantryTypes",
            &[
                ("0", "YURI"),
                ("1", "MASTER"),
                ("2", "GI"),
                ("3", "ENG"),
                ("4", "WEAK"),
                ("5", "STRONG"),
            ],
        ),
        (
            "BuildingTypes",
            &[("0", "GAGAP"), ("1", "SHED"), ("2", "PLANT")],
        ),
        ("PLANT", &[("ImmuneToPsionics", "no")]),
        (
            "YURI",
            &[
                ("Primary", "Psychic"),
                ("ImmuneToPsionics", "yes"),
                ("Powered", "yes"),
            ],
        ),
        (
            "MASTER",
            &[
                ("Primary", "InfiniteWave"),
                ("Engineer", "no"),
                ("Capturable", "no"),
            ],
        ),
        ("GI", &[("Primary", "M1Carbine")]),
        (
            "ENG",
            &[
                ("Engineer", "yes"),
                ("NeedsEngineer", "yes"),
                ("Primary", "none"),
            ],
        ),
        ("WEAK", &[("Primary", "TinyMC")]),
        ("STRONG", &[("Primary", "HugeMC")]),
        (
            "GAGAP",
            &[
                ("Capturable", "yes"),
                ("Powered", "1"),
                ("ImmuneToPsionics", "true"),
            ],
        ),
        (
            "Psychic",
            &[
                ("Damage", "3"),
                ("Range", "7"),
                ("ROF", "50"),
                ("Warhead", "Controller"),
            ],
        ),
        (
            "InfiniteWave",
            &[
                ("Damage", "1"),
                ("Range", "8"),
                ("ROF", "10"),
                ("Warhead", "Controller"),
                ("InfiniteMindControl", "yes"),
            ],
        ),
        (
            "M1Carbine",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
                ("InfiniteMindControl", "yes"),
            ],
        ),
        (
            "TinyMC",
            &[
                ("Damage", "0"),
                ("Range", "5"),
                ("ROF", "10"),
                ("Warhead", "Controller"),
            ],
        ),
        (
            "HugeMC",
            &[
                ("Damage", "999"),
                ("Range", "5"),
                ("ROF", "10"),
                ("Warhead", "Controller"),
                ("InfiniteMindControl", "maybe"),
            ],
        ),
        ("Controller", &[("MindControl", "yes"), ("Verses", "100%")]),
        ("SA", &[("Verses", "100%"), ("MindControl", "no")]),
    ]);
    let rules = Rules::new(&ini);

    let yuri = rules.get("YURI").unwrap();
    assert_eq!(yuri.special.capacity, 3);
    assert!(!yuri.special.infinite);
    assert!(yuri.special.immune);
    assert!(yuri.special.powered);
    assert!(!yuri.special.engineer);
    assert!(!yuri.special.capturable);

    let master = rules.get("MASTER").unwrap();
    assert_eq!(master.special.capacity, 1);
    assert!(master.special.infinite);

    // Non-MC warhead: capacity stays 0 even if InfiniteMindControl is set.
    let gi = rules.get("GI").unwrap();
    assert_eq!(gi.special, Special::default());

    let eng = rules.get("ENG").unwrap();
    assert!(eng.special.engineer);
    assert_eq!(eng.special.capacity, 0);

    // A disabled weapon has no slots. Larger capacities keep the full rule value.
    assert_eq!(rules.get("WEAK").unwrap().special.capacity, 0);
    let strong = rules.get("STRONG").unwrap();
    assert_eq!(strong.special.capacity, 999);
    assert!(!strong.special.infinite);

    let gap = rules.get("GAGAP").unwrap();
    assert!(gap.special.capturable);
    assert!(gap.special.powered);
    assert!(gap.special.immune);
    assert_eq!(gap.special.capacity, 0);
    assert!(
        rules.get("SHED").unwrap().special.immune,
        "structures default to immune"
    );
    assert!(!rules.get("PLANT").unwrap().special.immune);
    assert!(!rules.get("GI").unwrap().special.immune);
}

#[test]
fn deployment_delays_preserve_difficulty_order_and_zero() {
    let rows = |raw| {
        Rules::new(&sections(&[(
            "General",
            &[("AIAutoDeployFrameDelay", raw)],
        )]))
        .general
        .ai_auto_deploy_frames
    };
    assert_eq!(
        Rules::default().general.ai_auto_deploy_frames,
        [15, 25, 100]
    );
    assert_eq!(rows("3, 0, 71"), [3, 0, 71]);
    assert_eq!(rows("7,bad"), [7, 25, 100]);
}

#[test]
fn primary_deployment_slot_distinguishes_direct_and_area_fire() {
    let mut ini = sections(&[
        ("InfantryTypes", &[("0", "GUARD")]),
        (
            "GUARD",
            &[
                ("Primary", "P"),
                ("Secondary", "S"),
                ("Deployer", "yes"),
                ("DeployFire", "yes"),
                ("DeployFireWeapon", "0"),
                ("UndeployDelay", "49"),
                ("ImmuneToRadiation", "yes"),
            ],
        ),
        ("P", &[("Damage", "10"), ("ROF", "10"), ("Range", "4")]),
        ("S", &[("Damage", "20"), ("ROF", "20"), ("Range", "6")]),
    ]);
    let rules = Rules::new(&ini);
    let config = rules.get("GUARD").unwrap().infantry_deploy.unwrap();
    assert_eq!((config.weapon, config.undeploy_delay), (0, 49));
    assert!(config.immune_to_radiation);
    ini.get_mut("P")
        .unwrap()
        .push(("AreaFire".into(), "yes".into()));
    let mut rules = Rules::new(&ini);
    rules.bind_infantry_deploy_timing(&BTreeMap::from([(
        "GUARD".to_string(),
        InfantryDeployTiming {
            undeploy: 7,
            ..Default::default()
        },
    )]));
    let unit = rules.get("GUARD").unwrap();
    assert!(!unit.brace && unit.infantry_deploy.is_none());
    let profile = rules.abilities(unit.index).unwrap();
    assert_eq!(profile.area_deploy, Some(0));
    assert_eq!(profile.area_undeploy_delay, Some(49));
    assert_eq!(profile.area_pack_frames, 7);
    ini.get_mut("GUARD")
        .unwrap()
        .retain(|(key, _)| key != "UndeployDelay");
    let rules = Rules::new(&ini);
    assert_eq!(
        rules
            .abilities(rules.get("GUARD").unwrap().index)
            .unwrap()
            .area_undeploy_delay,
        None
    );
}

#[test]
fn brace_deploy_fire_infantry_and_rejections() {
    let ini = sections(&[
        (
            "InfantryTypes",
            &[
                ("0", "GI"),
                ("1", "ggi"),
                ("2", "NOSEc"),
                ("3", "MCUNIT"),
                ("4", "DESO"),
                ("5", "NODEP"),
                ("6", "NOFIRE"),
            ],
        ),
        ("VehicleTypes", &[("0", "TANKDEP")]),
        // Deployer + DeployFire + both weapons → brace (case / bool tokens).
        (
            "GI",
            &[
                ("Primary", "M60"),
                ("Secondary", "Para"),
                ("Deployer", "YES"),
                ("DeployFire", "1"),
            ],
        ),
        (
            "ggi",
            &[
                ("Primary", "GuardianGun"),
                ("Secondary", "GuardianFlak"),
                ("Deployer", "true"),
                ("DeployFire", "on"),
            ],
        ),
        // Has Deployer/DeployFire but Secondary=none → no brace.
        (
            "NOSEc",
            &[
                ("Primary", "M60"),
                ("Secondary", "none"),
                ("Deployer", "yes"),
                ("DeployFire", "yes"),
            ],
        ),
        // Mind-control primary warhead → reject.
        (
            "MCUNIT",
            &[
                ("Primary", "Psychic"),
                ("Secondary", "Para"),
                ("Deployer", "yes"),
                ("DeployFire", "yes"),
            ],
        ),
        // Secondary AreaFire (RadEruptionWeapon-style) → reject.
        (
            "DESO",
            &[
                ("Primary", "RadBeamWeapon"),
                ("Secondary", "RadEruptionWeapon"),
                ("Deployer", "yes"),
                ("DeployFire", "yes"),
            ],
        ),
        (
            "NODEP",
            &[
                ("Primary", "M60"),
                ("Secondary", "Para"),
                ("Deployer", "no"),
                ("DeployFire", "yes"),
            ],
        ),
        (
            "NOFIRE",
            &[
                ("Primary", "M60"),
                ("Secondary", "Para"),
                ("Deployer", "yes"),
                ("DeployFire", "false"),
            ],
        ),
        // Non-infantry with the same flags → no brace.
        (
            "TANKDEP",
            &[
                ("Primary", "M60"),
                ("Secondary", "Para"),
                ("Deployer", "yes"),
                ("DeployFire", "yes"),
            ],
        ),
        (
            "M60",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "Para",
            &[
                ("Damage", "15"),
                ("Range", "6"),
                ("ROF", "40"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "GuardianGun",
            &[
                ("Damage", "30"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "GuardianFlak",
            &[
                ("Damage", "20"),
                ("Range", "8"),
                ("ROF", "15"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "Psychic",
            &[
                ("Damage", "3"),
                ("Range", "7"),
                ("ROF", "50"),
                ("Warhead", "Controller"),
            ],
        ),
        (
            "RadBeamWeapon",
            &[
                ("Damage", "50"),
                ("Range", "3"),
                ("ROF", "50"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "RadEruptionWeapon",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "100"),
                ("Warhead", "RadSite"),
                ("AreaFire", "yes"),
                ("RadLevel", "500"),
                ("FireOnce", "no"),
            ],
        ),
        ("Controller", &[("MindControl", "yes"), ("Verses", "100%")]),
        ("SA", &[("Verses", "100%"), ("MindControl", "no")]),
        (
            "RadSite",
            &[
                ("Verses", "100%"),
                ("CellSpread", "3"),
                ("Radiation", "yes"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);

    assert!(rules.get("GI").unwrap().brace);
    assert!(rules.get("GGI").unwrap().brace);
    for name in ["GI", "GGI"] {
        let config = rules.get(name).unwrap().infantry_deploy.unwrap();
        assert_eq!((config.weapon, config.undeploy_delay), (1, -1));
        assert!(!config.immune_to_radiation);
    }
    assert!(rules.get("DESO").unwrap().infantry_deploy.is_none());
    assert!(!rules.get("NOSEc").unwrap().brace);
    assert!(!rules.get("MCUNIT").unwrap().brace);
    assert!(!rules.get("DESO").unwrap().brace);
    assert!(!rules.get("NODEP").unwrap().brace);
    assert!(!rules.get("NOFIRE").unwrap().brace);
    assert!(!rules.get("TANKDEP").unwrap().brace);
    assert_eq!(rules.get("TANKDEP").unwrap().kind, 1);
    // AreaFire + RadLevel deploy profile (not brace).
    let deso = rules.rad_deploy_of("DESO").expect("rad deploy");
    assert_eq!(deso.level, 500);
    assert_eq!(deso.radius_256, 3 * 256 + 128);
    assert!(!deso.fire_once);
    assert!(rules.rad_deploy_of("GI").is_none());
    assert!(rules.rad_deploy_of("TANKDEP").is_none());
    // Deploy weapon omitted from hit slots so pulses are not double-applied.
    assert_eq!(rules.rad_hit_slots_of("DESO"), [None, None]);
}

#[test]
fn weapon_rad_level_hit_slots_primary_secondary_and_zero_spread() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "RADGUN"), ("1", "NOSPREAD")]),
        (
            "RADGUN",
            &[
                ("Primary", "RadPrimary"),
                ("Secondary", "RadSecondary"),
                ("Strength", "100"),
            ],
        ),
        (
            "NOSPREAD",
            &[("Primary", "RadNoSpread"), ("Strength", "100")],
        ),
        (
            "RadPrimary",
            &[
                ("Damage", "20"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "RadWh"),
                ("RadLevel", "80"),
            ],
        ),
        (
            "RadSecondary",
            &[
                ("Damage", "10"),
                ("Range", "4"),
                ("ROF", "30"),
                ("Warhead", "RadWhSmall"),
                ("RadLevel", "40"),
            ],
        ),
        (
            "RadNoSpread",
            &[
                ("Damage", "5"),
                ("Range", "3"),
                ("ROF", "40"),
                ("Warhead", "SA"),
                ("RadLevel", "99"),
            ],
        ),
        ("RadWh", &[("Verses", "100%"), ("CellSpread", "1.5")]),
        ("RadWhSmall", &[("Verses", "100%"), ("CellSpread", "0.3")]),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);
    let slots = rules.rad_hit_slots_of("RADGUN");
    assert_eq!(
        slots[0],
        Some(RadHitSpec {
            level: 80,
            radius_256: 384
        })
    );
    assert_eq!(
        slots[1],
        Some(RadHitSpec {
            level: 40,
            radius_256: 128
        })
    );
    assert_eq!(
        rules.rad_hit_slots_of("NOSPREAD"),
        [
            Some(RadHitSpec {
                level: 99,
                radius_256: 128
            }),
            None
        ]
    );
    assert!(rules.rad_deploy_of("RADGUN").is_none());
}

#[test]
fn brace_rejects_secondary_mind_control_and_area_fire_case() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "SECMC"), ("1", "AREACASE")]),
        (
            "SECMC",
            &[
                ("Primary", "M60"),
                ("Secondary", "PsiGun"),
                ("Deployer", "yes"),
                ("DeployFire", "yes"),
            ],
        ),
        (
            "AREACASE",
            &[
                ("Primary", "M60"),
                ("Secondary", "AreaGun"),
                ("Deployer", "yes"),
                ("DeployFire", "yes"),
            ],
        ),
        (
            "M60",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "PsiGun",
            &[
                ("Damage", "2"),
                ("Range", "5"),
                ("ROF", "40"),
                ("Warhead", "Controller"),
            ],
        ),
        // AreaFire case / alt bool token must still reject.
        (
            "AreaGun",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "10"),
                ("Warhead", "SA"),
                ("areafire", "TRUE"),
            ],
        ),
        ("Controller", &[("MindControl", "YES"), ("Verses", "100%")]),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);
    assert!(!rules.get("SECMC").unwrap().brace);
    assert!(!rules.get("AREACASE").unwrap().brace);
}

#[test]
fn overload_binds_the_paired_particle_system_and_its_own_rules() {
    let rules = Rules::new(&sections(&[
        ("CombatDamage", &[("DefaultSparkSystem", "Discharge")]),
        ("AudioVisual", &[("Gravity", "8")]),
        (
            "Discharge",
            &[
                ("BehavesLike", "Spark"),
                ("HoldsWhat", "Flash"),
                ("ParticleCap", "12"),
                ("SparkSpawnFrames", "3"),
                ("LightSize", "16"),
                ("SpawnSparkPercentage", "45%"),
            ],
        ),
        (
            "Flash",
            &[
                ("MaxEC", "100"),
                ("XVelocity", "11"),
                ("YVelocity", "12"),
                ("MinZVelocity", "40"),
                ("ZVelocityRange", "21"),
                ("ColorSpeed", ".25"),
                ("ColorList", "(255,200,0),(10,5,2)"),
            ],
        ),
    ]));
    assert_eq!(
        rules.overload,
        Overload::default().with_sparks(SparkProfile {
            cap: 12,
            duration: 3,
            probability: 450_000,
            gravity: 8,
            life: 100,
            spread: [11, 12, 21],
            lift: 40,
            speed: 250_000,
            colors: vec![[255, 200, 0], [10, 5, 2]],
            light: 16,
            damaging: false
        })
    );
}

#[test]
fn overload_defaults_partial_and_malformed() {
    let bare = Rules::new(&sections(&[("InfantryTypes", &[("0", "E1")]), ("E1", &[])]));
    assert_eq!(bare.overload, Overload::default());
    assert_eq!(Rules::default().overload, Overload::default());

    let custom = Rules::new(&sections(&[(
        "CombatDamage",
        &[
            ("OverloadCount", "1,2,3,4,5"),
            ("OverloadDamage", "10,20,30,40,500"),
            ("OverloadFrames", "5,15,25,35,70000"),
        ],
    )]));
    assert_eq!(
        custom.overload,
        Overload::from_columns(
            &[1, 2, 3, 4, 5],
            &[10, 20, 30, 40, 500],
            &[5, 15, 25, 35, 70000]
        )
    );

    // The count list controls the length. Invalid tokens retain their slot as zero.
    let partial = Rules::new(&sections(&[(
        "CombatDamage",
        &[
            ("OverloadCount", "7,8"),
            ("OverloadDamage", "bad,11,12"),
            ("OverloadFrames", "9,nope,11,12,99,100"),
        ],
    )]));
    assert_eq!(
        partial.overload,
        Overload::from_columns(&[7, 8], &[0, 11], &[9, 0])
    );

    let inherited = Rules::new(&sections(&[("CombatDamage", &[("OverloadCount", "3,4")])]));
    assert_eq!(
        inherited.overload,
        Overload::from_columns(&[3, 4], &[0, 50], &[30, 60])
    );
}

#[test]
fn burst_and_burst_delay_csv_on_weapons() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[("0", "BURSTER"), ("1", "CLAMP"), ("2", "BARE")],
        ),
        (
            "BURSTER",
            &[
                ("Primary", "DoubleTap"),
                ("Secondary", "Single"),
                ("BurstDelay", "3,7,9"),
            ],
        ),
        (
            "CLAMP",
            &[
                ("Primary", "HugeBurst"),
                ("BurstDelay", "1,2,3,4,5,6,7,8,9"),
            ],
        ),
        ("BARE", &[("Primary", "Plain")]),
        (
            "DoubleTap",
            &[
                ("Damage", "10"),
                ("Range", "4"),
                ("ROF", "30"),
                ("Warhead", "SA"),
                ("Burst", "2"),
                ("FireOnce", "yes"),
            ],
        ),
        (
            "Single",
            &[
                ("Damage", "5"),
                ("Range", "3"),
                ("ROF", "15"),
                ("Warhead", "SA"),
                ("Burst", "1"),
            ],
        ),
        (
            "HugeBurst",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
                ("Burst", "99"),
            ],
        ),
        (
            "Plain",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);

    let burster = rules.get("BURSTER").unwrap();
    let primary = burster.primary.as_ref().unwrap();
    assert!(primary.ballistics.fire_once);
    assert_eq!(primary.ballistics.burst, 2);
    assert_eq!(primary.ballistics.burst_delays, [3, 7, 9, 0, 0, 0, 0]);
    let secondary = burster.secondary.as_ref().unwrap();
    assert!(!secondary.ballistics.fire_once);
    assert_eq!(secondary.ballistics.burst, 1);
    assert_eq!(secondary.ballistics.burst_delays, [3, 7, 9, 0, 0, 0, 0]);

    let clamp = rules.get("CLAMP").unwrap().primary.as_ref().unwrap();
    assert_eq!(clamp.ballistics.burst, 99);
    assert_eq!(&*rules.get("CLAMP").unwrap().burst_tail, &[8, 9]);
    assert_eq!(clamp.ballistics.burst_delays, [1, 2, 3, 4, 5, 6, 7]);

    let bare = rules.get("BARE").unwrap().primary.as_ref().unwrap();
    assert_eq!(bare.ballistics.burst, 0);
    assert_eq!(bare.ballistics.burst_delays, [0u8; 7]);
    assert!(rules.get("BARE").unwrap().spin.is_none());
}

#[test]
fn numbered_unit_delays_override_only_their_own_gaps_in_each_slot() {
    let ini = sections(&[
        ("VehicleTypes", &[("0", "SALVO")]),
        (
            "SALVO",
            &[
                ("Primary", "Gun"),
                ("Secondary", "Gun"),
                ("ElitePrimary", "Gun"),
                ("BurstDelay", "2,2,2,2,5,6,7,8,9"),
                ("BurstDelay0", "3"),
                ("burstdelay1", "7"),
                ("BurstDelay2", "0"),
                ("BurstDelay3", "-1"),
            ],
        ),
        (
            "Gun",
            &[
                ("Damage", "10"),
                ("Range", "4"),
                ("ROF", "30"),
                ("Burst", "10"),
                ("Warhead", "SA"),
            ],
        ),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);
    let unit = rules.get("SALVO").unwrap();
    let abilities = rules.abilities(unit.index).unwrap();
    for weapon in [
        &unit.primary,
        &unit.secondary,
        &abilities.elite_primary_weapon,
    ] {
        let ballistics = weapon.as_ref().unwrap().ballistics;
        assert_eq!(ballistics.burst_delays, [3, 7, 1, 0, 5, 6, 7]);
    }
    assert_eq!(&*unit.burst_tail, &[8, 9]);
}

#[test]
fn yaggun_numbered_weapons_three_stages_without_primary() {
    // YAGGUN-style: no Primary/Secondary, Weapon1..6 + Stage 200/400/600.
    let ini = sections(&[
        ("BuildingTypes", &[("0", "YAGGUN")]),
        (
            "YAGGUN",
            &[
                ("IsGattling", "yes"),
                ("TurretAnimIsVoxel", "true"),
                ("TurretAnimY", "15"),
                ("PrimaryFireFLH", "150,60,200"),
                ("SecondaryFireFLH", "150,-60,200"),
                ("WeaponCount", "6"),
                ("WeaponStages", "3"),
                ("Weapon1", "AGGun1"),
                ("Weapon2", "AGGun1A"),
                ("Weapon3", "AGGun2"),
                ("Weapon4", "AGGun2A"),
                ("Weapon5", "AGGun3"),
                ("Weapon6", "AGGun3A"),
                ("Stage1", "200"),
                ("Stage2", "400"),
                ("Stage3", "600"),
                ("RateUp", "2"),
                ("RateDown", "1"),
                ("Primary", "none"),
                ("Secondary", "none"),
            ],
        ),
        (
            "AGGun1",
            &[
                ("Damage", "20"),
                ("Range", "6"),
                ("ROF", "20"),
                ("Warhead", "SA"),
                ("Burst", "2"),
            ],
        ),
        (
            "AGGun1A",
            &[
                ("Damage", "15"),
                ("Range", "6"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "AGGun2",
            &[
                ("Damage", "25"),
                ("Range", "6"),
                ("ROF", "15"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "AGGun2A",
            &[
                ("Damage", "18"),
                ("Range", "6"),
                ("ROF", "15"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "AGGun3",
            &[
                ("Damage", "30"),
                ("Range", "6"),
                ("ROF", "10"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "AGGun3A",
            &[
                ("Damage", "22"),
                ("Range", "6"),
                ("ROF", "10"),
                ("Warhead", "SA"),
            ],
        ),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);
    let gun = rules.get("YAGGUN").unwrap();
    let spin = gun.spin.as_ref().expect("yaggun spin");
    assert_eq!(spin.stages.len(), 3);
    for (_, ground, air) in &spin.stages {
        assert!(ground.ballistics.mount.voxel && air.ballistics.mount.voxel);
        assert_eq!(ground.ballistics.mount.turret_xy, [0, 15]);
        assert_eq!(ground.ballistics.mount.flh, [150, 60, 200]);
        assert_eq!(air.ballistics.mount.flh, [150, -60, 200]);
    }
    assert_eq!(spin.up, 2);
    assert_eq!(spin.down, 1);
    assert_eq!(spin.stages[0].0, 200);
    assert_eq!(spin.stages[1].0, 400);
    assert_eq!(spin.stages[2].0, 600);
    assert_eq!(spin.stages[0].1.damage, 20);
    assert_eq!(spin.stages[0].2.damage, 15);
    assert_eq!(spin.stages[2].1.damage, 30);
    // Active primary/secondary are the first numbered pair.
    assert_eq!(gun.primary.as_ref().unwrap().damage, 20);
    assert_eq!(gun.secondary.as_ref().unwrap().damage, 15);
    assert_eq!(gun.primary.as_ref().unwrap().ballistics.burst, 2);
}

#[test]
fn ytnk_prefers_numbered_weapons_over_primary_secondary() {
    let ini = sections(&[
        ("VehicleTypes", &[("0", "YTNK")]),
        (
            "YTNK",
            &[
                ("IsGattling", "YES"),
                ("WeaponCount", "4"),
                ("WeaponStages", "2"),
                ("Primary", "LegacyGun"),
                ("Secondary", "LegacyAir"),
                ("Weapon1", "TankGun1"),
                ("Weapon2", "TankGun1A"),
                ("Weapon3", "TankGun2"),
                ("Weapon4", "TankGun2A"),
                ("Stage1", "100"),
                ("Stage2", "300"),
                ("RateUp", "1"),
                ("RateDown", "2"),
                ("BurstDelay", "3"),
            ],
        ),
        (
            "LegacyGun",
            &[
                ("Damage", "99"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "LegacyAir",
            &[
                ("Damage", "88"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "TankGun1",
            &[
                ("Damage", "40"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
                ("Burst", "2"),
            ],
        ),
        (
            "TankGun1A",
            &[
                ("Damage", "30"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "TankGun2",
            &[
                ("Damage", "50"),
                ("Range", "5"),
                ("ROF", "10"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "TankGun2A",
            &[
                ("Damage", "35"),
                ("Range", "5"),
                ("ROF", "10"),
                ("Warhead", "SA"),
            ],
        ),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);
    let tank = rules.get("YTNK").unwrap();
    let spin = tank.spin.as_ref().expect("ytnk spin");
    assert_eq!(spin.stages.len(), 2);
    assert_eq!(spin.stages[0].1.damage, 40);
    assert_eq!(spin.stages[0].2.damage, 30);
    assert_eq!(spin.stages[1].0, 300);
    // Numbered pair wins over Primary/Secondary names.
    assert_eq!(tank.primary.as_ref().unwrap().damage, 40);
    assert_eq!(tank.secondary.as_ref().unwrap().damage, 30);
    assert_ne!(tank.primary.as_ref().unwrap().damage, 99);
    assert_eq!(tank.primary.as_ref().unwrap().ballistics.burst_delays[0], 3);
    assert_eq!(tank.primary.as_ref().unwrap().ballistics.burst, 2);
}

#[test]
fn gattling_bad_or_non_increasing_falls_back_to_ordinary_weapons() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[
                ("0", "BADSTAGE"),
                ("1", "ONESLOT"),
                ("2", "MISSING"),
                ("3", "NOFLAG"),
            ],
        ),
        (
            "BADSTAGE",
            &[
                ("IsGattling", "yes"),
                ("WeaponCount", "4"),
                ("WeaponStages", "2"),
                ("Primary", "OrdGun"),
                ("Secondary", "OrdAir"),
                ("Weapon1", "G1"),
                ("Weapon2", "G1A"),
                ("Weapon3", "G2"),
                ("Weapon4", "G2A"),
                ("Stage1", "400"),
                ("Stage2", "200"),
            ],
        ),
        (
            "ONESLOT",
            &[
                ("IsGattling", "yes"),
                ("WeaponCount", "2"),
                ("WeaponStages", "1"),
                ("Primary", "OrdGun"),
                ("Weapon1", "G1"),
                ("Weapon2", "G1A"),
                ("Stage1", "100"),
            ],
        ),
        (
            "MISSING",
            &[
                ("IsGattling", "yes"),
                ("WeaponCount", "4"),
                ("WeaponStages", "2"),
                ("Primary", "OrdGun"),
                ("Weapon1", "G1"),
                ("Weapon2", "none"),
                ("Weapon3", "G2"),
                ("Weapon4", "G2A"),
                ("Stage1", "100"),
                ("Stage2", "200"),
            ],
        ),
        (
            "NOFLAG",
            &[
                ("WeaponCount", "4"),
                ("WeaponStages", "2"),
                ("Primary", "OrdGun"),
                ("Weapon1", "G1"),
                ("Weapon2", "G1A"),
                ("Weapon3", "G2"),
                ("Weapon4", "G2A"),
                ("Stage1", "100"),
                ("Stage2", "200"),
            ],
        ),
        (
            "OrdGun",
            &[
                ("Damage", "11"),
                ("Range", "4"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "OrdAir",
            &[
                ("Damage", "12"),
                ("Range", "4"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "G1",
            &[
                ("Damage", "21"),
                ("Range", "4"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "G1A",
            &[
                ("Damage", "22"),
                ("Range", "4"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "G2",
            &[
                ("Damage", "23"),
                ("Range", "4"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "G2A",
            &[
                ("Damage", "24"),
                ("Range", "4"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);

    let bad = rules.get("BADSTAGE").unwrap();
    assert!(bad.spin.is_none());
    assert_eq!(bad.primary.as_ref().unwrap().damage, 11);
    assert_eq!(bad.secondary.as_ref().unwrap().damage, 12);

    assert!(rules.get("ONESLOT").unwrap().spin.is_none());
    assert_eq!(
        rules
            .get("ONESLOT")
            .unwrap()
            .primary
            .as_ref()
            .unwrap()
            .damage,
        11
    );

    assert!(rules.get("MISSING").unwrap().spin.is_none());
    assert_eq!(
        rules
            .get("MISSING")
            .unwrap()
            .primary
            .as_ref()
            .unwrap()
            .damage,
        11
    );

    assert!(rules.get("NOFLAG").unwrap().spin.is_none());
    assert_eq!(
        rules
            .get("NOFLAG")
            .unwrap()
            .primary
            .as_ref()
            .unwrap()
            .damage,
        11
    );
}

#[test]
fn gattling_extra_stages_and_rate_defaults() {
    let ini = sections(&[
        ("VehicleTypes", &[("0", "OCTO")]),
        (
            "OCTO",
            &[
                ("IsGattling", "true"),
                ("WeaponCount", "20"),
                ("WeaponStages", "9"),
                ("RateUp", ""),
                ("RateDown", "bad"),
                ("Weapon1", "W1"),
                ("Weapon2", "W2"),
                ("Weapon3", "W3"),
                ("Weapon4", "W4"),
                ("Weapon5", "W5"),
                ("Weapon6", "W6"),
                ("Weapon7", "W7"),
                ("Weapon8", "W8"),
                ("Weapon9", "W9"),
                ("Weapon10", "W10"),
                ("Weapon11", "W11"),
                ("Weapon12", "W12"),
                ("Weapon13", "W13"),
                ("Weapon14", "W14"),
                ("Weapon15", "W15"),
                ("Weapon16", "W16"),
                ("Weapon17", "W1"),
                ("Weapon18", "W2"),
                ("Stage1", "10"),
                ("Stage2", "20"),
                ("Stage3", "30"),
                ("Stage4", "40"),
                ("Stage5", "50"),
                ("Stage6", "60"),
                ("Stage7", "70"),
                ("Stage8", "80"),
                ("Stage9", "90"),
            ],
        ),
        (
            "W1",
            &[
                ("Damage", "1"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W2",
            &[
                ("Damage", "2"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W3",
            &[
                ("Damage", "3"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W4",
            &[
                ("Damage", "4"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W5",
            &[
                ("Damage", "5"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W6",
            &[
                ("Damage", "6"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W7",
            &[
                ("Damage", "7"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W8",
            &[
                ("Damage", "8"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W9",
            &[
                ("Damage", "9"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W10",
            &[
                ("Damage", "10"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W11",
            &[
                ("Damage", "11"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W12",
            &[
                ("Damage", "12"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W13",
            &[
                ("Damage", "13"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W14",
            &[
                ("Damage", "14"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W15",
            &[
                ("Damage", "15"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "W16",
            &[
                ("Damage", "16"),
                ("Range", "1"),
                ("ROF", "1"),
                ("Warhead", "SA"),
            ],
        ),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);
    let octo = rules.get("OCTO").unwrap();
    let spin = octo.spin.as_ref().expect("9-stage spin");
    assert_eq!(spin.stages.len(), 9);
    assert_eq!(spin.stages[8].2.damage, 2);
    assert_eq!(spin.stages[7].0, 80);
    assert_eq!(spin.stages[7].1.damage, 15);
    assert_eq!(spin.stages[7].2.damage, 16);
    assert_eq!(spin.up, 0);
    assert_eq!(spin.down, 0);
    assert_eq!(octo.primary.as_ref().unwrap().damage, 1);
    assert_eq!(octo.secondary.as_ref().unwrap().damage, 2);
}

#[test]
fn quarters_shelter_capacity_fire_and_condition_red() {
    let ini = sections(&[
        (
            "BuildingTypes",
            &[("0", "CIVH"), ("1", "BAD"), ("2", "NOFIRE")],
        ),
        (
            "CIVH",
            &[
                ("CanBeOccupied", "yes"),
                ("MaxNumberOccupants", "10"),
                ("Strength", "400"),
            ],
        ),
        (
            "BAD",
            &[
                ("CanBeOccupied", "yes"),
                ("MaxNumberOccupants", "0"),
                ("Strength", "100"),
            ],
        ),
        (
            "NOFIRE",
            &[
                ("CanBeOccupied", "yes"),
                ("MaxNumberOccupants", "5"),
                ("CanOccupyFire", "no"),
                ("Strength", "100"),
            ],
        ),
        ("AudioVisual", &[("ConditionRed", "40%")]),
    ]);
    let rules = Rules::new(&ini);
    let civ = rules.get("CIVH").unwrap();
    assert_eq!(civ.quarters.capacity, 10);
    assert!(!civ.quarters.building_reports);
    let base = Rules::for_session(&ini, false, true);
    assert!(base.get("CIVH").unwrap().quarters.building_reports);
    assert!(civ.quarters.can_fire); // missing CanOccupyFire → RA2
    assert_eq!(civ.quarters.red_percent, 40);
    assert!(!civ.quarters.occupier);
    assert!(civ.quarters.weapon.is_none());

    assert_eq!(
        rules.get("BAD").unwrap().quarters,
        Quarters {
            repairable: true,
            ..Quarters::default()
        }
    );
    let nofire = rules.get("NOFIRE").unwrap();
    assert_eq!(nofire.quarters.capacity, 5);
    assert!(!nofire.quarters.can_fire);
    assert_eq!(nofire.quarters.red_percent, 40);
}

#[test]
fn clear_all_weapons_resolves_named_and_numbered_slots_before_binding() {
    for base_game in [false, true] {
        for (flag, cleared) in [("yes", true), ("T", true), ("no", false), ("?", false)] {
            let ini = sections(&[
                ("BuildingTypes", &[("0", "Post")]),
                ("InfantryTypes", &[("0", "Rifleman")]),
                (
                    "Post",
                    &[
                        ("Strength", "300"),
                        ("CanBeOccupied", "yes"),
                        ("MaxNumberOccupants", "2"),
                        ("Primary", "Cannon"),
                        ("Secondary", "Cannon"),
                        ("cLeArAlLwEaPoNs", flag),
                        ("ElitePrimary", "Cannon"),
                        ("EliteSecondary", "Cannon"),
                    ],
                ),
                (
                    "Rifleman",
                    &[
                        ("Strength", "85"),
                        ("Occupier", "yes"),
                        ("WeaponCount", "1"),
                        ("Weapon1", "Cannon"),
                        ("EliteWeapon1", "Cannon"),
                        ("Weapon2", "Cannon"),
                        ("EliteWeapon2", "Cannon"),
                        ("Weapon3", "Cannon"),
                        ("EliteWeapon3", "Cannon"),
                        ("OccupyWeapon", "Cannon"),
                        ("DeathWeapon", "Cannon"),
                        ("ClearAllWeapons", flag),
                    ],
                ),
                (
                    "Cannon",
                    &[
                        ("Damage", "25"),
                        ("Range", "5"),
                        ("ROF", "30"),
                        ("Warhead", "War"),
                    ],
                ),
                ("War", &[("Verses", "100%")]),
            ]);
            let rules = Rules::for_session(&ini, true, base_game);
            let post = rules.get("Post").unwrap();
            assert_eq!(post.quarters.capacity, 2);
            assert_eq!(post.quarters.weapon.is_some(), base_game && !cleared);
            assert_eq!(post.primary.is_none(), cleared);
            assert_eq!(post.secondary.is_none(), cleared);
            let profile = rules.abilities(post.index).unwrap();
            assert_eq!(profile.primary_weapon.is_empty(), cleared);
            assert_eq!(profile.secondary_weapon.is_empty(), cleared);
            assert_eq!(profile.elite_primary_weapon.is_none(), cleared);
            assert_eq!(profile.elite_secondary_weapon.is_none(), cleared);
            let soldier = rules.get("Rifleman").unwrap();
            assert_eq!(soldier.primary.is_none(), cleared);
            let profile = rules.abilities(soldier.index).unwrap();
            assert_eq!(profile.elite_primary_weapon.is_none(), cleared);
            assert_eq!(profile.death_weapon, "Cannon");
            if !base_game {
                assert_eq!(soldier.quarters.weapon.unwrap().damage, 25);
            }
            let lookup = SectionIndex::for_profile(&ini, base_game);
            for key in ["Weapon2", "EliteWeapon2"] {
                assert_eq!(lookup.value("Rifleman", key).is_none(), cleared);
            }
            for key in ["Weapon3", "EliteWeapon3"] {
                assert_eq!(lookup.value("Rifleman", key), Some("Cannon"));
            }
        }
    }
}

#[test]
fn quarters_occupier_prefers_occupy_weapon_and_combat_damage() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "GI"), ("1", "E1")]),
        (
            "GI",
            &[
                ("Occupier", "yes"),
                ("OccupyWeapon", "Para"),
                ("Primary", "M1"),
                ("Strength", "125"),
            ],
        ),
        (
            "E1",
            &[("Occupier", "yes"), ("Primary", "M1"), ("Strength", "125")],
        ),
        (
            "Para",
            &[
                ("Damage", "20"),
                ("Range", "3"),
                ("ROF", "40"),
                ("Warhead", "SA"),
            ],
        ),
        (
            "M1",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        ("SA", &[("Verses", "100%,50%")]),
        (
            "CombatDamage",
            &[
                ("OccupyWeaponRange", "7"),
                ("OccupyDamageMultiplier", "2"),
                ("OccupyROFMultiplier", "2"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);
    let gi = rules.get("GI").unwrap();
    assert!(gi.quarters.occupier);
    let w = gi.quarters.weapon.as_ref().unwrap();
    assert_eq!(w.damage, 40); // 20 * 2
    assert_eq!(w.range_256, 7 * 256);
    assert_eq!(w.rof, 40); // live occupancy is applied at release
    assert_eq!(w.verses[0], 1000);
    assert_eq!(w.verses[1], 500);

    let e1 = rules.get("E1").unwrap();
    let pw = e1.quarters.weapon.as_ref().unwrap();
    assert_eq!(pw.damage, 50); // Primary 25 * 2
    assert_eq!(pw.rof, 20);
}

#[test]
fn quarters_defaults_and_non_infantry_occupier() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "DOG")]),
        ("VehicleTypes", &[("0", "MTNK")]),
        ("BuildingTypes", &[("0", "GAPILE")]),
        ("DOG", &[("Strength", "50"), ("Primary", "none")]),
        (
            "MTNK",
            &[
                ("Occupier", "yes"),
                ("Strength", "300"),
                ("Primary", "120mm"),
            ],
        ),
        (
            "GAPILE",
            &[("Strength", "1000"), ("Factory", "InfantryType")],
        ),
        (
            "120mm",
            &[
                ("Damage", "100"),
                ("Range", "5"),
                ("ROF", "50"),
                ("Warhead", "AP"),
            ],
        ),
        ("AP", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);
    assert_eq!(rules.get("DOG").unwrap().quarters, Quarters::default());
    assert_eq!(rules.get("MTNK").unwrap().quarters, Quarters::default());
    assert_eq!(
        rules.get("GAPILE").unwrap().quarters,
        Quarters {
            repairable: true,
            ..Quarters::default()
        }
    );
    // Missing AudioVisual.ConditionRed → default 25 on a valid shelter.
    let shelter = sections(&[
        ("BuildingTypes", &[("0", "CABIN")]),
        (
            "CABIN",
            &[
                ("CanBeOccupied", "yes"),
                ("MaxNumberOccupants", "5"),
                ("Strength", "200"),
            ],
        ),
    ]);
    assert_eq!(
        Rules::new(&shelter)
            .get("CABIN")
            .unwrap()
            .quarters
            .red_percent,
        25
    );
}

#[test]
fn prod_gates_stolen_houses_and_build_limit() {
    let ini = sections(&[
        ("Countries", &[("0", "Americans"), ("1", "Russians")]),
        (
            "Americans",
            &[("Name", "Americans"), ("Side", "GDI"), ("Multiplay", "yes")],
        ),
        (
            "Russians",
            &[("Name", "Russians"), ("Side", "Nod"), ("Multiplay", "yes")],
        ),
        (
            "InfantryTypes",
            &[("0", "SEAL"), ("1", "DESO"), ("2", "E1")],
        ),
        (
            "SEAL",
            &[
                ("Strength", "100"),
                ("Owner", "Americans"),
                ("TechLevel", "9"),
                ("RequiresStolenSovietTech", "yes"),
                ("RequiredHouses", "Americans"),
                ("BuildLimit", "1"),
            ],
        ),
        (
            "DESO",
            &[
                ("Strength", "100"),
                ("Owner", "Russians"),
                ("TechLevel", "9"),
                ("ForbiddenHouses", "Americans"),
                ("BuildLimit", "0"),
            ],
        ),
        (
            "E1",
            &[
                ("Strength", "100"),
                ("Owner", "Americans,Russians"),
                ("TechLevel", "1"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);
    let seal = rules.get("SEAL").unwrap();
    assert_eq!(rules.build_limit_of(seal), 1);
    assert!(!rules.meets_stolen_tech(seal, 0));
    assert!(rules.meets_stolen_tech(seal, STOLEN_SOVIET));
    assert!(rules.available_to_country(seal, Some("Americans")));
    assert!(!rules.available_to_country(seal, Some("Russians")));

    let deso = rules.get("DESO").unwrap();
    assert_eq!(rules.build_limit_of(deso), 0);
    assert!(!rules.available_to_country(deso, Some("Americans")));
    assert!(rules.available_to_country(deso, Some("Russians")));

    let e1 = rules.get("E1").unwrap();
    assert_eq!(rules.build_limit_of(e1), i32::MAX);
    assert!(rules.meets_stolen_tech(e1, 0));
}

#[test]
fn fractional_dive_delay_and_submerged_sonic_weapon_are_bound_together() {
    let ini = sections(&[
        ("General", &[("CloakDelay", ".02")]),
        ("VehicleTypes", &[("0", "SWIM")]),
        (
            "SWIM",
            &[
                ("Strength", "120"),
                ("Naval", "yes"),
                ("Underwater", "yes"),
                ("Primary", "Pulse"),
            ],
        ),
        (
            "Pulse",
            &[
                ("Damage", "4"),
                ("Range", "6"),
                ("ROF", "120"),
                ("Warhead", "Wave"),
                ("AmbientDamage", "10"),
                ("DecloakToFire", "no"),
                ("IsSonic", "yes"),
            ],
        ),
        ("Wave", &[("Sonic", "yes"), ("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);
    let u = rules.get("SWIM").unwrap();
    assert_eq!(u.naval.dive_cd, 0);
    assert_eq!(rules.general.cloak_delay, 18);
    let gun = u.primary.as_ref().unwrap().ballistics;
    assert_eq!(gun.sonic_damage, Some(10));
    assert!(gun.silent_fire);
}

#[test]
fn sinking_uses_type_and_weight_even_when_a_submarine_surfaces() {
    let ini = sections(&[
        ("General", &[("ShipSinkingWeight", "2.75")]),
        (
            "VehicleTypes",
            &[
                ("0", "HULL"),
                ("1", "LIGHT"),
                ("2", "DIVER"),
                ("3", "ANIMAL"),
            ],
        ),
        ("HULL", &[("Naval", "yes"), ("Weight", "2.75")]),
        ("LIGHT", &[("Naval", "yes"), ("Weight", "2.74")]),
        (
            "DIVER",
            &[("Naval", "yes"), ("Weight", "4"), ("Underwater", "yes")],
        ),
        (
            "ANIMAL",
            &[("Naval", "yes"), ("Weight", "4"), ("Organic", "yes")],
        ),
    ]);
    let rules = Rules::new(&ini);
    assert!(rules.get("HULL").unwrap().naval.sinks_on_water);
    assert!(!rules.get("DIVER").unwrap().naval.underwater);
    for id in ["LIGHT", "DIVER", "ANIMAL"] {
        assert!(!rules.get(id).unwrap().naval.sinks_on_water, "{id}");
    }
}

#[test]
fn naval_profile_parses_land_sea_flags_and_promotion() {
    let ini = sections(&[
        (
            "InfantryTypes",
            &[("0", "L2"), ("1", "SPAWN"), ("2", "BARE")],
        ),
        ("VehicleTypes", &[("0", "SUB"), ("1", "ORG"), ("2", "SEC")]),
        ("BuildingTypes", &[("0", "FLOATB")]),
        (
            "L2",
            &[
                ("Strength", "100"),
                ("LandTargeting", "2"),
                ("NavalTargeting", "5"),
                ("Primary", "Gun"),
                ("Secondary", "Gun"),
            ],
        ),
        (
            "SPAWN",
            &[
                ("Strength", "100"),
                ("LandTargeting", "0"),
                ("NavalTargeting", "1"),
                ("Spawned", "yes"),
                ("Primary", "Gun"),
                ("Secondary", "Gun"),
            ],
        ),
        ("BARE", &[("Strength", "50")]),
        (
            "SUB",
            &[
                ("Strength", "400"),
                ("Naval", "yes"),
                ("Underwater", "yes"),
                ("NavalTargeting", "9"),
                ("LandTargeting", "7"),
                ("Primary", "Gun"),
            ],
        ),
        (
            "ORG",
            &[
                ("Strength", "400"),
                ("Naval", "yes"),
                ("Organic", "yes"),
                ("Unnatural", "yes"),
                ("Primary", "Gun"),
            ],
        ),
        (
            "SEC",
            &[
                ("Strength", "200"),
                ("Secondary", "Gun"),
                ("NavalTargeting", "4"),
            ],
        ),
        (
            "FLOATB",
            &[
                ("Strength", "800"),
                ("Naval", "yes"),
                ("SpeedType", "Float"),
                ("Primary", "none"),
            ],
        ),
        (
            "Gun",
            &[
                ("Damage", "10"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
            ],
        ),
        ("SA", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);

    let l2 = rules.get("L2").unwrap();
    assert_eq!(l2.naval.land, 2);
    assert_eq!(l2.naval.sea, 5);
    assert!(!l2.naval.promoted);
    assert!(!l2.naval.spawned);

    let spawn = rules.get("SPAWN").unwrap();
    assert!(spawn.naval.spawned);
    assert_eq!(spawn.naval.sea, 1);

    assert_eq!(rules.get("BARE").unwrap().naval, NavalProfile::default());

    let sub = rules.get("SUB").unwrap();
    assert!(sub.naval.naval);
    // Naval+Underwater → dynamic dive; starts surfaced (baseline Submergible isActive=false).
    assert!(sub.naval.underwater_type);
    assert!(!sub.naval.underwater);
    assert_eq!(sub.naval.cloaking_speed, 7);
    assert!(sub.naval.dive_enabled());
    // Out-of-range LandTargeting / NavalTargeting clamp into 0..=2 / 0..=7.
    assert_eq!(sub.naval.land, 2);
    assert_eq!(sub.naval.sea, 7);

    let org = rules.get("ORG").unwrap();
    assert!(org.naval.organic);
    assert!(org.naval.unnatural);
    assert!(org.naval.naval);

    let sec = rules.get("SEC").unwrap();
    assert!(sec.naval.promoted);
    assert!(sec.primary.is_none());
    assert!(sec.secondary.is_some());
    assert_eq!(sec.naval.sea, 4);

    let floatb = rules.get("FLOATB").unwrap();
    assert!(floatb.naval.floats);
    assert!(floatb.naval.naval);
    assert!(!floatb.naval.promoted);
}

#[test]
fn projected_health_search_mode_is_per_type_and_opt_in() {
    use rera21_sim::battle::VhpScan;
    let ini = sections(&[
        ("BuildingTypes", &[("0", "A"), ("1", "B"), ("2", "C")]),
        ("A", &[("vhpscan", "sTrOnG")]),
        ("B", &[("VHPScan", "Normal")]),
        ("C", &[("Sight", "4")]),
    ]);
    let rules = Rules::new(&ini);
    assert_eq!(rules.get("A").unwrap().search.vhp_scan, VhpScan::Strong);
    assert_eq!(rules.get("B").unwrap().search.vhp_scan, VhpScan::Normal);
    assert_eq!(rules.get("C").unwrap().search.vhp_scan, VhpScan::None);
}

#[test]
fn search_traits_and_unsellable_from_ini_flags() {
    let ini = sections(&[
        (
            "InfantryTypes",
            &[("0", "BARE"), ("1", "LEGNO"), ("2", "INSIG")],
        ),
        ("VehicleTypes", &[("0", "LOWTH"), ("1", "UNSELL")]),
        (
            "BuildingTypes",
            &[
                ("0", "STATUE"),
                ("1", "PLANT"),
                ("2", "BUNKER"),
                ("3", "TOWER"),
                ("4", "FOLDED"),
                ("5", "FENCE"),
                ("6", "LAMP"),
            ],
        ),
        (
            "GUN",
            &[
                ("Damage", "10"),
                ("ROF", "20"),
                ("Range", "5"),
                ("Warhead", "AP"),
            ],
        ),
        (
            "AP",
            &[(
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
            )],
        ),
        ("BARE", &[("Strength", "100")]),
        ("LEGNO", &[("legaltarget", "No")]),
        ("INSIG", &[("INSIGNIFICANT", "YES")]),
        ("LOWTH", &[("ThreatPosed", "0")]),
        ("STATUE", &[("Primary", "GUN")]),
        ("PLANT", &[("ThreatPosed", "1")]),
        ("BUNKER", &[("ThreatPosed", "0"), ("Primary", "GUN")]),
        ("TOWER", &[("ThreatPosed", "1"), ("Primary", "GUN")]),
        (
            "FOLDED",
            &[("UndeploysInto", "LOWTH"), ("Foundation", "1x1")],
        ),
        ("FENCE", &[("Wall", "yes")]),
        ("LAMP", &[("InvisibleInGame", "yes")]),
        ("UNSELL", &[("Unsellable", "yes")]),
    ]);
    let rules = Rules::new(&ini);
    let read = |id: &str| {
        let t = rules.get(id).unwrap().search;
        (t.barred, t.insignificant, t.harmless)
    };
    assert_eq!(read("BARE"), (false, false, false));
    assert_eq!(read("LEGNO"), (true, false, false));
    assert_eq!(read("INSIG"), (false, true, false));
    // The threat rule covers buildings only, and a missing threat is zero.
    assert_eq!(read("LOWTH"), (false, false, false));
    for harmless in ["STATUE", "PLANT", "BUNKER"] {
        assert_eq!(read(harmless), (false, false, true), "{harmless}");
    }
    assert_eq!(read("TOWER"), (false, false, false));
    assert_eq!(read("FOLDED"), (false, false, false));
    assert_eq!(read("FENCE"), (true, false, true));
    assert_eq!(read("LAMP"), (true, false, true));

    assert!(!rules.get("BARE").unwrap().unsellable);
    assert!(rules.get("UNSELL").unwrap().unsellable);
}

#[test]
fn c4_delay_and_can_c4_from_ini() {
    let ini = sections(&[
        (
            "InfantryTypes",
            &[("0", "SEAL"), ("1", "TANY"), ("2", "E1")],
        ),
        ("VehicleTypes", &[("0", "TANK")]),
        (
            "BuildingTypes",
            &[
                ("0", "GAPILE"),
                ("1", "WALL"),
                ("2", "INVIS"),
                ("3", "IMMUNE"),
                ("4", "NOC4"),
            ],
        ),
        ("CombatDamage", &[("C4Delay", ".03")]),
        (
            "SEAL",
            &[("C4", "yes"), ("Strength", "100"), ("CloseRange", "yes")],
        ),
        ("TANY", &[("C4", "yes"), ("Strength", "125")]),
        ("E1", &[("Strength", "125")]),
        ("TANK", &[("C4", "yes"), ("Strength", "300")]),
        ("GAPILE", &[("Strength", "1000")]),
        ("WALL", &[("Wall", "yes"), ("Strength", "100")]),
        ("INVIS", &[("InvisibleInGame", "yes"), ("Strength", "100")]),
        (
            "IMMUNE",
            &[("Immune", "yes"), ("CanC4", "yes"), ("Strength", "100")],
        ),
        ("NOC4", &[("CanC4", "no"), ("Strength", "100")]),
    ]);
    let rules = Rules::new(&ini);

    // .03 minutes × 900 → 27 ticks; C4 infantry only.
    assert_eq!(rules.get("SEAL").unwrap().c4_delay, Some(27));
    assert!(rules.get("SEAL").unwrap().close_range);
    assert!(!rules.get("E1").unwrap().close_range);
    assert!(!rules.get("SEAL").unwrap().can_c4);
    assert_eq!(rules.get("TANY").unwrap().c4_delay, Some(27));
    assert_eq!(rules.get("E1").unwrap().c4_delay, None);
    assert!(!rules.get("E1").unwrap().can_c4);

    // Vehicle C4=yes does not grant delay; can_c4 stays false.
    assert_eq!(rules.get("TANK").unwrap().c4_delay, None);
    assert!(!rules.get("TANK").unwrap().can_c4);

    // Buildings: CanC4 default yes; Wall / InvisibleInGame / Immune / CanC4=no → false.
    assert!(rules.get("GAPILE").unwrap().can_c4);
    assert_eq!(rules.get("GAPILE").unwrap().c4_delay, None);
    assert!(!rules.get("WALL").unwrap().can_c4);
    assert!(!rules.get("INVIS").unwrap().can_c4);
    assert!(!rules.get("IMMUNE").unwrap().can_c4);
    assert!(!rules.get("NOC4").unwrap().can_c4);

    // Illegal / negative CombatDamage.C4Delay → default 0 ticks.
    let bad = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "BADC4")]),
        ("CombatDamage", &[("C4Delay", "not-a-number")]),
        ("BADC4", &[("C4", "yes")]),
    ]));
    assert_eq!(bad.get("BADC4").unwrap().c4_delay, Some(0));

    let neg = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "NEGC4")]),
        ("CombatDamage", &[("C4Delay", "-0.03")]),
        ("NEGC4", &[("C4", "yes")]),
    ]));
    assert_eq!(neg.get("NEGC4").unwrap().c4_delay, Some(0));
}

#[test]
fn c4_delay_integer_decimal_and_saturation() {
    assert_eq!(parse_nonneg_minutes_ticks_900(".03"), Some(27));
    assert_eq!(parse_nonneg_minutes_ticks_900("0.03"), Some(27));
    assert_eq!(parse_nonneg_minutes_ticks_900("0.030"), Some(27));
    assert_eq!(parse_nonneg_minutes_ticks_900("1"), Some(900));
    assert_eq!(parse_nonneg_minutes_ticks_900("0"), Some(0));
    assert_eq!(parse_nonneg_minutes_ticks_900(""), None);
    assert_eq!(parse_nonneg_minutes_ticks_900("-1"), None);
    assert_eq!(parse_nonneg_minutes_ticks_900("+1"), None);
    assert_eq!(parse_nonneg_minutes_ticks_900("."), None);
    assert_eq!(parse_nonneg_minutes_ticks_900("1.2.3"), None);
    assert_eq!(parse_nonneg_minutes_ticks_900("abc"), None);
    // Overflow saturates to u32::MAX (whole digits beyond safe range).
    assert_eq!(parse_nonneg_minutes_ticks_900("99999999"), Some(u32::MAX));

    // Long fractional tails must not saturate when the value itself is small.
    assert_eq!(
        parse_nonneg_minutes_ticks_900("0.50000000000000000"),
        Some(450)
    );
    assert_eq!(
        parse_nonneg_minutes_ticks_900("1.250000000000000000"),
        Some(1125)
    );
    assert_eq!(
        parse_nonneg_minutes_ticks_900("0.5000000000000000000"),
        Some(450)
    );

    // Missing CombatDamage.C4Delay → Some(0) for C4 infantry.
    let missing = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "SEAL")]),
        ("SEAL", &[("C4", "yes")]),
    ]));
    assert_eq!(missing.get("SEAL").unwrap().c4_delay, Some(0));

    // 0.03 form via CombatDamage.
    let dotted = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "SEAL")]),
        ("CombatDamage", &[("C4Delay", "0.03")]),
        ("SEAL", &[("C4", "yes")]),
    ]));
    assert_eq!(dotted.get("SEAL").unwrap().c4_delay, Some(27));
}

#[test]
fn air_range_is_a_per_type_offset_in_fractional_cells() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[("0", "FV"), ("1", "OTHER"), ("2", "BARE"), ("3", "DEFAULT")],
        ),
        ("FV", &[("AirRangeBonus", "4"), ("Strength", "200")]),
        ("OTHER", &[("airrangebonus", "1.25"), ("Strength", "200")]),
        ("BARE", &[("Strength", "200")]),
        ("DEFAULT", &[("AirRangeBonus", "-1"), ("Strength", "200")]),
    ]);
    let rules = Rules::new(&ini);
    assert_eq!(rules.get("FV").unwrap().air_range_bonus_256, 1024);
    assert_eq!(rules.get("OTHER").unwrap().air_range_bonus_256, 320);
    assert_eq!(rules.get("BARE").unwrap().air_range_bonus_256, 0);
    assert_eq!(rules.get("DEFAULT").unwrap().air_range_bonus_256, 0);
}

#[test]
fn guard_range_and_no_passive_from_ini() {
    let ini = sections(&[
        (
            "InfantryTypes",
            &[
                ("0", "BARE"),
                ("1", "GR10"),
                ("2", "GRFRAC"),
                ("3", "GRBAD"),
                ("4", "GRZERO"),
                ("5", "NOPASS"),
                ("6", "PASSYES"),
                ("7", "ACQUIRE"),
                ("8", "MIXCASE"),
            ],
        ),
        ("BARE", &[("Strength", "100")]),
        ("GR10", &[("GuardRange", "10"), ("Strength", "100")]),
        ("GRFRAC", &[("GuardRange", "10.9"), ("Strength", "100")]),
        (
            "GRBAD",
            &[("GuardRange", "not-a-number"), ("Strength", "100")],
        ),
        ("GRZERO", &[("GuardRange", "0"), ("Strength", "100")]),
        ("NOPASS", &[("CanPassiveAquire", "no"), ("Strength", "100")]),
        (
            "PASSYES",
            &[("CanPassiveAquire", "yes"), ("Strength", "100")],
        ),
        (
            "ACQUIRE",
            &[("CanPassiveAcquire", "no"), ("Strength", "100")],
        ),
        (
            "MIXCASE",
            &[
                ("guardrange", "25"),
                ("canpassiveaquire", "No"),
                ("Strength", "100"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);

    // Defaults: missing → 0 / false (keep weapon-range auto detect, allow passive).
    let bare = rules.get("BARE").unwrap();
    assert_eq!(bare.guard_range_256, 0);
    assert!(!bare.no_passive);

    // Only fractional leptons are discarded.
    assert_eq!(rules.get("GR10").unwrap().guard_range_256, 10 * 256);
    assert_eq!(rules.get("GRFRAC").unwrap().guard_range_256, 2790);
    assert_eq!(rules.get("GRBAD").unwrap().guard_range_256, 0);
    assert_eq!(rules.get("GRZERO").unwrap().guard_range_256, 0);

    // Explicit CanPassiveAquire=no; yes / missing stay false.
    assert!(rules.get("NOPASS").unwrap().no_passive);
    assert!(!rules.get("PASSYES").unwrap().no_passive);
    // Alternate spelling CanPassiveAcquire.
    assert!(rules.get("ACQUIRE").unwrap().no_passive);

    // Key / value case folded via eq_key / is_explicit_no.
    let mix = rules.get("MIXCASE").unwrap();
    assert_eq!(mix.guard_range_256, 25 * 256);
    assert!(mix.no_passive);
}

#[test]
fn foundation_parses_buildings_ignores_units_and_rejects_invalid() {
    let ini = sections(&[
        (
            "BuildingTypes",
            &[
                ("0", "OK32"),
                ("1", "SPACED"),
                ("2", "UPPER"),
                ("3", "ZERO"),
                ("4", "OVER"),
                ("5", "BAD"),
                ("6", "MISSING"),
            ],
        ),
        ("InfantryTypes", &[("0", "FOOT"), ("1", "FOOTF")]),
        ("VehicleTypes", &[("0", "TANKF")]),
        ("OK32", &[("Foundation", "3x2"), ("Strength", "800")]),
        ("SPACED", &[("Foundation", " 4 x 3 "), ("Strength", "800")]),
        ("UPPER", &[("Foundation", "2X2"), ("Strength", "800")]),
        ("ZERO", &[("Foundation", "0x2"), ("Strength", "800")]),
        ("OVER", &[("Foundation", "13x2"), ("Strength", "800")]),
        ("BAD", &[("Foundation", "wide"), ("Strength", "800")]),
        ("MISSING", &[("Strength", "800")]),
        ("FOOT", &[("Strength", "100")]),
        ("FOOTF", &[("Foundation", "2x2"), ("Strength", "100")]),
        ("TANKF", &[("Foundation", "3x3"), ("Strength", "240")]),
    ]);
    let rules = Rules::new(&ini);

    assert_eq!(rules.get("OK32").unwrap().foundation, Some((3, 2)));
    assert_eq!(rules.get("SPACED").unwrap().foundation, Some((4, 3)));
    assert_eq!(rules.get("UPPER").unwrap().foundation, Some((2, 2)));
    assert_eq!(rules.get("ZERO").unwrap().foundation, None);
    assert_eq!(rules.get("OVER").unwrap().foundation, Some((13, 2)));
    assert_eq!(rules.get("BAD").unwrap().foundation, None);
    assert_eq!(rules.get("MISSING").unwrap().foundation, None);
    // Infantry / vehicles ignore Foundation even when present.
    assert_eq!(rules.get("FOOT").unwrap().foundation, None);
    assert_eq!(rules.get("FOOTF").unwrap().foundation, None);
    assert_eq!(rules.get("TANKF").unwrap().foundation, None);
}

#[test]
fn placement_reach_counts_empty_cells_between_foundations() {
    assert!(within_build_reach((0, 0, 2, 2), (2, 0, 2, 2), 1));
    assert!(!within_build_reach((0, 0, 1, 1), (3, 3, 1, 1), 1));
    assert!(within_build_reach((0, 0, 4, 4), (10, 10, 1, 1), 12));
    assert!(!within_build_reach((0, 0, 4, 4), (20, 20, 1, 1), 12));
    let pad = (10, 10, 4, 4);
    assert!(!within_build_reach(pad, pad, 0));
    assert!(within_build_reach((14, 14, 1, 1), pad, 0));
    assert!(!within_build_reach((15, 14, 1, 1), pad, 0));
    assert!(!within_build_reach((14, 14, 1, 1), pad, -1));
    assert!(within_build_reach((113, 10, 2, 2), pad, 99));
    assert!(!within_build_reach((114, 10, 2, 2), pad, 99));
    assert!(within_build_reach((113, 10, 2, 2), pad, i32::MAX));
}

#[test]
fn adjacent_reach_four_by_four_at_ten() {
    // 4×4@(10,10) → cells [10..13]; Adjacent=2 reaches (16,16), not (17,10).
    let pad = (10, 10, 4, 4);
    assert!(within_build_reach((11, 11, 1, 1), pad, 0));
    assert!(!within_build_reach(pad, (11, 11, 1, 1), 0));
    assert!(within_build_reach((16, 16, 1, 1), pad, 2));
    assert!(!within_build_reach((17, 10, 1, 1), pad, 2));
    assert!(!within_build_reach((16, 16, 1, 1), pad, 1));
    for adjacent in -1..=3 {
        for x in 2..=21 {
            for y in 2..=21 {
                let provider = (x, y, 3, 2);
                let expected = (x..x + 3).any(|u| {
                    (y..y + 2).any(|v| {
                        let distance = (10 - u).max(u - 13).max(10 - v).max(v - 13);
                        (1..=adjacent + 1).contains(&distance)
                    })
                });
                assert_eq!(within_build_reach(pad, provider, adjacent), expected);
            }
        }
    }
}

#[test]
fn water_bound_and_adjacent_parse_defaults_overrides_and_yards() {
    let ini = sections(&[
        (
            "BuildingTypes",
            &[
                ("0", "GAYARD"),
                ("1", "NAYARD"),
                ("2", "YAYARD"),
                ("3", "LANDY"),
                ("4", "FORCEW"),
                ("5", "FORCEL"),
                ("6", "TOUCH"),
                ("7", "ADJOK"),
                ("8", "NOBUILD"),
                ("9", "INVALID"),
            ],
        ),
        ("VehicleTypes", &[("0", "SHIP"), ("1", "HOVER")]),
        (
            "GAYARD",
            &[
                ("Strength", "1000"),
                ("Foundation", "4x4"),
                ("Adjacent", "12"),
                ("Factory", "UnitType"),
                ("Naval", "yes"),
            ],
        ),
        (
            "NAYARD",
            &[
                ("Strength", "1000"),
                ("Foundation", "4x4"),
                ("Adjacent", "12"),
                ("Factory", "UnitType"),
                ("Naval", "yes"),
            ],
        ),
        (
            "YAYARD",
            &[
                ("Strength", "1000"),
                ("Foundation", "4x4"),
                ("Adjacent", "12"),
                ("Factory", "UnitType"),
                ("Naval", "yes"),
            ],
        ),
        ("LANDY", &[("Strength", "800"), ("Foundation", "2x2")]),
        ("NOBUILD", &[("Strength", "800"), ("Adjacent", "-1")]),
        ("INVALID", &[("Strength", "800"), ("Adjacent", "bad")]),
        (
            "FORCEW",
            &[
                ("Strength", "800"),
                ("Foundation", "2x2"),
                ("WaterBound", "yes"),
            ],
        ),
        (
            "FORCEL",
            &[
                ("Strength", "800"),
                ("Foundation", "2x2"),
                ("Naval", "yes"),
                ("WaterBound", "no"),
            ],
        ),
        (
            "TOUCH",
            &[("Strength", "800"), ("Naval", "yes"), ("Adjacent", "0")],
        ),
        (
            "ADJOK",
            &[("Strength", "800"), ("Naval", "yes"), ("Adjacent", "8")],
        ),
        (
            "SHIP",
            &[
                ("Strength", "400"),
                ("Naval", "yes"),
                ("WaterBound", "yes"),
                ("Adjacent", "20"),
            ],
        ),
        (
            "HOVER",
            &[
                ("Strength", "300"),
                ("SpeedType", "Hover"),
                ("Adjacent", "99"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);

    for id in ["GAYARD", "NAYARD", "YAYARD"] {
        let yard = rules.get(id).unwrap();
        assert_eq!(yard.foundation, Some((4, 4)), "{id}");
        assert_eq!(yard.factory, "UnitType", "{id}");
        assert!(yard.naval.naval, "{id}");
        assert!(yard.water_bound, "{id}");
        assert_eq!(yard.adjacent, 12, "{id}");
        assert_eq!(yard.mobility, 1, "{id}");
    }

    let land = rules.get("LANDY").unwrap();
    assert!(!land.water_bound);
    assert_eq!(land.adjacent, DEFAULT_ADJACENT);

    // Explicit WaterBound=yes without Naval does not alter placement reach.
    let force_w = rules.get("FORCEW").unwrap();
    assert!(force_w.water_bound);
    assert_eq!(force_w.adjacent, DEFAULT_ADJACENT);

    // Explicit WaterBound=no overrides Naval=yes default.
    let force_l = rules.get("FORCEL").unwrap();
    assert!(!force_l.water_bound);
    assert_eq!(force_l.adjacent, DEFAULT_ADJACENT);
    assert!(force_l.naval.naval);

    // Explicit zero requires contact, including for water-bound structures.
    assert_eq!(rules.get("TOUCH").unwrap().adjacent, 0);
    assert_eq!(rules.get("NOBUILD").unwrap().adjacent, -1);
    assert_eq!(rules.get("INVALID").unwrap().adjacent, DEFAULT_ADJACENT);
    assert_eq!(rules.get("ADJOK").unwrap().adjacent, 8);

    // Explicit WaterBound on a vehicle is stored; spawn mobility still uses techno.mobility.
    let ship = rules.get("SHIP").unwrap();
    assert!(ship.water_bound);
    assert_eq!(ship.adjacent, 20);
    assert!(ship.naval.naval);
    assert_eq!(ship.mobility, 1);

    // Explicit wide ranges survive rules import.
    let hover = rules.get("HOVER").unwrap();
    assert!(!hover.water_bound);
    assert_eq!(hover.adjacent, 99);
    assert_eq!(hover.mobility, 3);
}

#[test]
fn miner_animation_rates_follow_vehicle_sections() {
    let rules = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "HAUL"), ("1", "CMIN")]),
        (
            "HAUL",
            &[
                ("Harvester", "yes"),
                ("Storage", "5"),
                ("WalkRate", "3"),
                ("IdleRate", "2"),
            ],
        ),
        ("CMIN", &[("Storage", "10")]),
    ]));
    let haul = rules.miner_definition("haul").unwrap();
    assert_eq!((haul.walk_rate, haul.idle_rate), (3, 2));
    let other = rules.miner_definition("cmin").unwrap();
    assert_eq!((other.walk_rate, other.idle_rate), (1, 0));
}

#[test]
fn miner_profile_defaults_case_and_named_ids() {
    assert_eq!(Rules::default().ore_value, DEFAULT_ORE_VALUE);
    assert_eq!(Rules::default().gem_value, DEFAULT_GEM_VALUE);
    assert!(Rules::default().miner_profile("HARV").is_none());

    let empty = Rules::new(&Sections::new());
    assert_eq!(empty.ore_value, DEFAULT_ORE_VALUE);
    assert_eq!(empty.gem_value, DEFAULT_GEM_VALUE);
    assert!(empty.miner_profile("cmin").is_none());

    let ini = sections(&[
        ("VehicleTypes", &[("0", "HARV"), ("1", "CMIN")]),
        ("HARV", &[("Harvester", "no"), ("Storage", "28")]),
        ("CMIN", &[("Storage", "40"), ("Teleporter", "yes")]),
    ]);
    let rules = Rules::new(&ini);
    // Named CMIN/HARV qualify without Harvester=yes when Storage is valid.
    let harv = rules.miner_profile("harv").expect("case-insensitive");
    assert_eq!(
        harv,
        MinerProfile {
            storage: 28,
            teleporter: false,
            max_recall: DEFAULT_CHRONO_HARV_TOO_FAR,
        }
    );
    let cmin = rules.miner_profile("CMIN").unwrap();
    assert_eq!(cmin.storage, 40);
    assert!(cmin.teleporter);
    assert_eq!(cmin.max_recall, DEFAULT_CHRONO_HARV_TOO_FAR);
}

#[test]
fn miner_profile_excludes_buildings_flyers_and_missing_storage() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[("0", "HARV"), ("1", "FLYMIN"), ("2", "NOST")],
        ),
        ("BuildingTypes", &[("0", "HARV"), ("1", "CMIN")]),
        (
            "HARV",
            &[
                ("Harvester", "yes"),
                ("Storage", "28"),
                ("Foundation", "4x3"),
                ("Refinery", "yes"),
            ],
        ),
        (
            "FLYMIN",
            &[
                ("Harvester", "yes"),
                ("Storage", "20"),
                ("MovementZone", "Fly"),
            ],
        ),
        ("NOST", &[("Harvester", "yes")]),
        ("CMIN", &[("Storage", "99"), ("Harvester", "yes")]),
    ]);
    let rules = Rules::new(&ini);
    // BuildingTypes overwrite techno HARV, but miner map only scans VehicleTypes.
    assert_eq!(rules.get("HARV").unwrap().kind, 2);
    assert_eq!(
        rules.miner_profile("HARV"),
        Some(MinerProfile {
            storage: 28,
            teleporter: false,
            max_recall: DEFAULT_CHRONO_HARV_TOO_FAR,
        })
    );
    // Building-only CMIN never entered VehicleTypes → no miner profile.
    assert!(rules.miner_profile("CMIN").is_none());
    assert!(rules.miner_profile("FLYMIN").is_none());
    assert!(rules.miner_profile("NOST").is_none());
}

#[test]
fn miner_profile_mixed_custom_and_malformed() {
    let ini = sections(&[
        ("General", &[("ChronoHarvTooFarDistance", "120")]),
        (
            "VehicleTypes",
            &[
                ("0", "CUST"),
                ("1", "BADST"),
                ("2", "ZERO"),
                ("3", "HUGE"),
                ("4", "MTNK"),
                ("5", "HARV"),
            ],
        ),
        (
            "CUST",
            &[
                ("Harvester", "yes"),
                ("Storage", "16"),
                ("Teleporter", "yes"),
            ],
        ),
        ("BADST", &[("Harvester", "yes"), ("Storage", "12.5")]),
        ("ZERO", &[("Harvester", "yes"), ("Storage", "0")]),
        ("HUGE", &[("Harvester", "yes"), ("Storage", "65536")]),
        ("MTNK", &[("Storage", "10")]),
        ("HARV", &[("Storage", "28"), ("Teleporter", "no")]),
        ("Riparius", &[("Value", "30")]),
        ("Cruentus", &[("Value", "60")]),
    ]);
    let rules = Rules::new(&ini);
    assert_eq!(rules.ore_value, 30);
    assert_eq!(rules.gem_value, 60);
    assert_eq!(
        rules.miner_profile("CUST"),
        Some(MinerProfile {
            storage: 16,
            teleporter: true,
            max_recall: 120,
        })
    );
    assert_eq!(
        rules.miner_profile("HARV"),
        Some(MinerProfile {
            storage: 28,
            teleporter: false,
            max_recall: 120,
        })
    );
    assert!(rules.miner_profile("BADST").is_none());
    assert!(rules.miner_profile("ZERO").is_none());
    assert!(rules.miner_profile("HUGE").is_none());
    // Non-harvester without CMIN/HARV id → no profile even with Storage.
    assert!(rules.miner_profile("MTNK").is_none());

    let malformed = Rules::new(&sections(&[
        ("General", &[("ChronoHarvTooFarDistance", "-1")]),
        ("Riparius", &[("Value", "0")]),
        ("Cruentus", &[("Value", "65536")]),
        ("VehicleTypes", &[("0", "CMIN")]),
        ("CMIN", &[("Storage", "bad"), ("Teleporter", "maybe")]),
    ]));
    assert_eq!(malformed.ore_value, DEFAULT_ORE_VALUE);
    assert_eq!(malformed.gem_value, DEFAULT_GEM_VALUE);
    assert!(malformed.miner_profile("CMIN").is_none());

    let clamped = Rules::new(&sections(&[
        ("General", &[("ChronoHarvTooFarDistance", "9999")]),
        ("Riparius", &[("value", " 7 ")]),
        ("Cruentus", &[("VALUE", "1")]),
        ("VehicleTypes", &[("0", "CMIN")]),
        ("CMIN", &[("harvester", "YES"), ("storage", "65535")]),
    ]));
    assert_eq!(clamped.ore_value, 7);
    assert_eq!(clamped.gem_value, 1);
    assert_eq!(
        clamped.miner_profile("cmin"),
        Some(MinerProfile {
            storage: 65535,
            teleporter: false,
            max_recall: MAX_CHRONO_HARV_TOO_FAR,
        })
    );

    let disabled = Rules::new(&sections(&[
        ("General", &[("ChronoHarvTooFarDistance", "0")]),
        ("VehicleTypes", &[("0", "HARV")]),
        ("HARV", &[("Storage", "1")]),
    ]));
    assert_eq!(
        disabled.miner_profile("HARV").map(|p| p.max_recall),
        Some(0)
    );
}

#[test]
fn general_prerequisite_proc_alternate_list() {
    assert!(Rules::default().proc_alternate.is_empty());
    assert!(Rules::new(&Sections::new()).proc_alternate.is_empty());
    assert!(
        Rules::new(&sections(&[(
            "General",
            &[("PrerequisiteProcAlternate", "")]
        )]))
        .proc_alternate
        .is_empty()
    );
    let smine = Rules::new(&sections(&[(
        "General",
        &[("PrerequisiteProcAlternate", "SMIN")],
    )]));
    assert_eq!(smine.proc_alternate, vec!["SMIN"]);
    assert!(smine.is_proc_alternate("smin"));
    assert!(!smine.is_proc_alternate("HARV"));
    let multi = Rules::new(&sections(&[(
        "General",
        &[("PrerequisiteProcAlternate", "SMIN, CustomAlt ,HARV")],
    )]));
    assert_eq!(multi.proc_alternate, vec!["SMIN", "CustomAlt", "HARV"]);
    assert!(multi.is_proc_alternate("customalt"));
    // Indexed technos expose stable get_by_index matching BTreeMap order.
    let indexed = Rules::new(&sections(&[
        ("BuildingTypes", &[("0", "GAPOWR"), ("1", "GACNST")]),
        ("GAPOWR", &[("Strength", "1")]),
        ("GACNST", &[("Strength", "1")]),
    ]));
    let a = indexed.get("GACNST").unwrap();
    let b = indexed.get("GAPOWR").unwrap();
    assert_eq!(
        indexed.get_by_index(a.index).map(|t| t.id.as_str()),
        Some("GACNST")
    );
    assert_eq!(
        indexed.get_by_index(b.index).map(|t| t.id.as_str()),
        Some("GAPOWR")
    );
    assert!(a.index != b.index);
}

#[test]
fn general_buildup_time_ticks() {
    assert_eq!(Rules::default().buildup_ticks, 0);
    assert!(Rules::default().free_unit_of("GAREFN").is_none());
    assert_eq!(Rules::new(&Sections::new()).buildup_ticks, 0);

    // Actual General.BuildupTime=.06 → floor(0.06 × 900) = 54.
    let rules = Rules::new(&sections(&[("General", &[("BuildupTime", ".06")])]));
    assert_eq!(rules.buildup_ticks, 54);
    assert_eq!(
        Rules::new(&sections(&[("General", &[("BuildupTime", "0.06")])])).buildup_ticks,
        54
    );
    assert_eq!(
        Rules::new(&sections(&[("General", &[("BuildupTime", "0")])])).buildup_ticks,
        0
    );
    // Illegal / negative → default 0 (same as missing).
    assert_eq!(
        Rules::new(&sections(&[("General", &[("BuildupTime", "-1")])])).buildup_ticks,
        0
    );
    assert_eq!(
        Rules::new(&sections(&[("General", &[("BuildupTime", "abc")])])).buildup_ticks,
        0
    );
}

#[test]
fn free_unit_resolves_vehicle_then_infantry_rejects_invalid() {
    let rules = Rules::new(&sections(&[
        (
            "BuildingTypes",
            &[("0", "GAREFN"), ("1", "GAPILL"), ("2", "BADPAD")],
        ),
        ("InfantryTypes", &[("0", "E1"), ("1", "ENGINEER")]),
        ("VehicleTypes", &[("0", "CMIN")]),
        ("AircraftTypes", &[("0", "ORCA")]),
        (
            "GAREFN",
            &[("Strength", "800"), ("FreeUnit", "CMIN"), ("Cost", "2000")],
        ),
        (
            "GAPILL",
            &[("Strength", "400"), ("FreeUnit", "E1"), ("Cost", "400")],
        ),
        (
            "BADPAD",
            &[("Strength", "800"), ("FreeUnit", "ORCA"), ("Cost", "1000")],
        ),
        (
            "CMIN",
            &[("Strength", "240"), ("Cost", "1400"), ("Soylent", "700")],
        ),
        ("E1", &[("Strength", "100"), ("Cost", "200")]),
        ("ENGINEER", &[("Strength", "100"), ("Cost", "500")]),
        ("ORCA", &[("Strength", "200"), ("Cost", "1000")]),
    ]));
    assert_eq!(
        rules.free_unit_of("GAREFN").map(|t| t.id.as_str()),
        Some("CMIN")
    );
    assert_eq!(
        rules.free_unit_of("GAPILL").map(|t| t.id.as_str()),
        Some("E1")
    );
    assert!(
        rules.free_unit_of("BADPAD").is_none(),
        "aircraft FreeUnit ignored"
    );
    assert!(rules.free_unit_of("MISSING").is_none());
    let cmin = rules.get("CMIN").unwrap();
    assert_eq!(rules.soylent_or_cost(cmin), 700);
    let e1 = rules.get("E1").unwrap();
    assert_eq!(rules.soylent_or_cost(e1), 200, "missing Soylent → Cost");
}

#[test]
fn harvester_too_far_distance_defaults_and_clamps() {
    assert_eq!(
        Rules::default().harvester_too_far,
        DEFAULT_HARVESTER_TOO_FAR
    );
    assert_eq!(
        Rules::new(&Sections::new()).harvester_too_far,
        DEFAULT_HARVESTER_TOO_FAR
    );
    let custom = Rules::new(&sections(&[(
        "General",
        &[("HarvesterTooFarDistance", "12")],
    )]));
    assert_eq!(custom.harvester_too_far, 12);
    let zero = Rules::new(&sections(&[(
        "General",
        &[("HarvesterTooFarDistance", "0")],
    )]));
    assert_eq!(zero.harvester_too_far, 0);
    let junk = Rules::new(&sections(&[(
        "General",
        &[("HarvesterTooFarDistance", "bad")],
    )]));
    assert_eq!(junk.harvester_too_far, DEFAULT_HARVESTER_TOO_FAR);
    let huge = Rules::new(&sections(&[(
        "General",
        &[("HarvesterTooFarDistance", "99999")],
    )]));
    assert_eq!(huge.harvester_too_far, MAX_HARVESTER_TOO_FAR);
    let neg = Rules::new(&sections(&[(
        "General",
        &[("HarvesterTooFarDistance", "-3")],
    )]));
    assert_eq!(neg.harvester_too_far, DEFAULT_HARVESTER_TOO_FAR);
}

#[test]
fn scalar_refinery_quota_applies_to_all_levels_without_broadcasting_other_keys() {
    for (raw, expected) in [
        ("2", [2, 2, 2]),
        (" 4 ", [4, 4, 4]),
        ("0", [0, 0, 0]),
        ("bad", [0, 0, 0]),
        ("2,2,1", [2, 2, 1]),
        ("2,", [2, 0, 0]),
        ("3,0,1", [3, 0, 1]),
    ] {
        let rules = Rules::new(&sections(&[(
            "General",
            &[
                ("HarvestersPerRefinery", raw),
                ("AISlaveMinerNumber", "4"),
                ("MultiplayerAICM", "400"),
                ("AIVirtualPurifiers", "3"),
            ],
        )]));
        assert_eq!(rules.harvesters_per_refinery, expected, "{raw}");
        assert_eq!(rules.general.harvesters_per_refinery, expected);
        assert_eq!(rules.ai_slave_miner_number, [4, 0, 0]);
        assert_eq!(rules.general.multiplayer_aicm, [400, 0, 0]);
        assert_eq!(rules.general.ai_virtual_purifiers, [3, 0, 0]);
    }
}

#[test]
fn general_base_units_and_difficulty_triples() {
    let defaults = Rules::default();
    assert_eq!(defaults.base_units, vec!["AMCV", "SMCV", "PCV"]);
    assert_eq!(
        defaults.harvesters_per_refinery,
        DEFAULT_HARVESTERS_PER_REFINERY
    );
    assert_eq!(
        defaults.ai_slave_miner_number,
        DEFAULT_AI_SLAVE_MINER_NUMBER
    );
    assert_eq!(defaults.buildup_ticks, 0);

    let empty = Rules::new(&Sections::new());
    assert_eq!(empty.base_units, vec!["AMCV", "SMCV", "PCV"]);
    assert_eq!(
        empty.harvesters_per_refinery,
        DEFAULT_HARVESTERS_PER_REFINERY
    );
    assert_eq!(empty.ai_slave_miner_number, DEFAULT_AI_SLAVE_MINER_NUMBER);
    assert_eq!(empty.buildup_ticks, 0);

    let blank = Rules::new(&sections(&[(
        "General",
        &[
            ("BaseUnit", ""),
            ("HarvestersPerRefinery", ""),
            ("AISlaveMinerNumber", ""),
        ],
    )]));
    assert_eq!(blank.base_units, vec!["AMCV", "SMCV", "PCV"]);
    assert_eq!(blank.harvesters_per_refinery, [0, 0, 0]);
    assert_eq!(blank.ai_slave_miner_number, [0, 0, 0]);

    let custom = Rules::new(&sections(&[(
        "General",
        &[
            ("BaseUnit", "amcv, CustomMCV ,SMCV"),
            ("HarvestersPerRefinery", "3,1"),
            ("AISlaveMinerNumber", "5,4,2"),
        ],
    )]));
    assert_eq!(custom.base_units, vec!["amcv", "CustomMCV", "SMCV"]);
    assert_eq!(custom.harvesters_per_refinery, [3, 1, 0]);
    assert_eq!(custom.ai_slave_miner_number, [5, 4, 2]);

    let junk = Rules::new(&sections(&[(
        "General",
        &[
            ("HarvestersPerRefinery", "2,bad,1"),
            ("AISlaveMinerNumber", "x"),
        ],
    )]));
    assert_eq!(junk.harvesters_per_refinery, [2, 0, 1]);
    assert_eq!(junk.ai_slave_miner_number, [0, 0, 0]);
    assert_eq!(junk.base_units, vec!["AMCV", "SMCV", "PCV"]);
}

#[test]
fn techno_stores_insignificant_tick_tank_returnable_needs_engineer_wall() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "BARE"), ("1", "NEED")]),
        ("VehicleTypes", &[("0", "TICK"), ("1", "RET")]),
        ("BuildingTypes", &[("0", "WALL"), ("1", "INSIG")]),
        ("BARE", &[("Strength", "100")]),
        (
            "NEED",
            &[
                ("NeedsEngineer", "yes"),
                ("Sight", "2"),
                ("Strength", "100"),
            ],
        ),
        ("TICK", &[("TickTank", "yes"), ("Strength", "200")]),
        ("RET", &[("Returnable", "yes"), ("Strength", "200")]),
        ("WALL", &[("Wall", "yes"), ("Strength", "100")]),
        ("INSIG", &[("Insignificant", "yes"), ("Strength", "50")]),
    ]);
    let rules = Rules::new(&ini);

    let bare = rules.get("BARE").unwrap();
    assert!(!bare.insignificant);
    assert!(!bare.tick_tank);
    assert!(!bare.returnable);
    assert!(!bare.needs_engineer);
    assert!(!bare.wall);

    let need = rules.get("NEED").unwrap();
    assert!(need.needs_engineer);
    assert_eq!(need.sight, 2);
    assert!(!need.wall);

    assert!(rules.get("TICK").unwrap().tick_tank);
    assert!(rules.get("RET").unwrap().returnable);

    let wall = rules.get("WALL").unwrap();
    assert!(wall.wall);
    assert!(!wall.can_c4);

    let insig = rules.get("INSIG").unwrap();
    assert!(insig.insignificant);
    assert!(insig.search.insignificant);
    assert!(!insig.tick_tank);
}

#[test]
fn techno_can_be_occupied_construction_yard_returnable_fallback() {
    let defaults = Rules::new(&sections(&[
        ("BuildingTypes", &[("0", "BARE"), ("1", "GAPH")]),
        (
            "VehicleTypes",
            &[("0", "YARD"), ("1", "KEEP"), ("2", "FORCE")],
        ),
        ("BARE", &[("Strength", "100")]),
        (
            "GAPH",
            &[
                ("CanBeOccupied", "yes"),
                ("MaxNumberOccupants", "5"),
                ("Strength", "200"),
            ],
        ),
        ("YARD", &[("ConstructionYard", "yes"), ("Strength", "1000")]),
        ("KEEP", &[("Strength", "200")]),
        ("FORCE", &[("Returnable", "no"), ("Strength", "200")]),
        ("General", &[("ReturnStructures", "yes")]),
    ]));

    let bare = defaults.get("BARE").unwrap();
    assert!(!bare.can_be_occupied);
    assert!(!bare.construction_yard);

    let gaph = defaults.get("GAPH").unwrap();
    assert!(gaph.can_be_occupied);
    assert!(!gaph.construction_yard);
    assert_eq!(gaph.quarters.capacity, 5);

    assert!(defaults.get("YARD").unwrap().construction_yard);
    assert!(!defaults.get("YARD").unwrap().can_be_occupied);

    // Missing Returnable → General.ReturnStructures=yes.
    assert!(defaults.get("KEEP").unwrap().returnable);
    // Explicit Returnable=no wins over ReturnStructures=yes.
    assert!(!defaults.get("FORCE").unwrap().returnable);

    let off = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "RET"), ("1", "PLAIN")]),
        ("RET", &[("Returnable", "yes"), ("Strength", "200")]),
        ("PLAIN", &[("Strength", "200")]),
        ("General", &[("ReturnStructures", "no")]),
    ]));
    // Explicit Returnable=yes wins over ReturnStructures=no.
    assert!(off.get("RET").unwrap().returnable);
    // Missing Returnable + ReturnStructures=no → false.
    assert!(!off.get("PLAIN").unwrap().returnable);

    let empty = Rules::new(&sections(&[
        ("BuildingTypes", &[("0", "NONE")]),
        ("NONE", &[("Strength", "50")]),
    ]));
    let none = empty.get("NONE").unwrap();
    assert!(!none.can_be_occupied);
    assert!(!none.construction_yard);
    assert!(!none.returnable);
}

#[test]
fn turreted_building_uses_weapon_tracking_without_a_hull_turn() {
    let ini = sections(&[
        ("BuildingTypes", &[("0", "TOWER"), ("1", "BUNKER")]),
        (
            "TOWER",
            &[
                ("Turret", "yes"),
                ("TurretAnim", "GUN"),
                ("ROT", "8"),
                ("Primary", "Missile"),
                ("Strength", "900"),
            ],
        ),
        ("BUNKER", &[("ROT", "8"), ("Primary", "Missile")]),
        (
            "Missile",
            &[
                ("Damage", "25"),
                ("Range", "8"),
                ("ROF", "12"),
                ("Projectile", "Track"),
            ],
        ),
        ("Track", &[("ROT", "3"), ("AA", "yes"), ("AG", "no")]),
    ]);
    let rules = Rules::new(&ini);
    let tower = rules.get("TOWER").unwrap();
    assert_eq!(tower.turret, Some(360));
    assert_eq!(tower.body_turn, None);
    assert!(tower.primary.as_ref().unwrap().guided);
    assert_eq!(rules.get("BUNKER").unwrap().turret, None);
}

#[test]
fn turret_step_guided_omni_from_real_rules() {
    let ini = sections(&[
        (
            "VehicleTypes",
            &[
                ("0", "TANK"),
                ("1", "INST"),
                ("2", "BARE"),
                ("3", "FRAC"),
                ("4", "PROM"),
                ("5", "DUAL"),
            ],
        ),
        ("AircraftTypes", &[("0", "ORCA")]),
        ("InfantryTypes", &[("0", "E1")]),
        (
            "TANK",
            &[
                ("Turret", "yes"),
                ("ROT", "8"),
                ("Primary", "Gun"),
                ("Secondary", "none"),
                ("Strength", "300"),
            ],
        ),
        (
            "INST",
            &[
                ("Turret", "yes"),
                ("Primary", "OmniGun"),
                ("Strength", "200"),
            ],
        ),
        ("BARE", &[("Strength", "200"), ("Primary", "Gun")]),
        (
            "FRAC",
            &[
                ("Turret", "yes"),
                ("ROT", "1.5"),
                ("Primary", "Gun"),
                ("Strength", "200"),
            ],
        ),
        (
            "PROM",
            &[
                ("Turret", "yes"),
                ("ROT", "4"),
                ("Primary", "none"),
                ("Secondary", "OmniGun"),
                ("Strength", "200"),
            ],
        ),
        (
            "DUAL",
            &[
                ("Turret", "yes"),
                ("ROT", "2"),
                ("Primary", "Gun"),
                ("Secondary", "OmniGun"),
                ("Strength", "200"),
            ],
        ),
        (
            "ORCA",
            &[
                ("Turret", "yes"),
                ("ROT", "8"),
                ("Primary", "Gun"),
                ("Strength", "150"),
            ],
        ),
        (
            "E1",
            &[
                ("Turret", "yes"),
                ("ROT", "8"),
                ("Primary", "Gun"),
                ("Strength", "125"),
            ],
        ),
        (
            "Gun",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Projectile", "Shell"),
            ],
        ),
        (
            "OmniGun",
            &[
                ("Damage", "15"),
                ("Range", "4"),
                ("ROF", "15"),
                ("OmniFire", "yes"),
                ("Projectile", "Track"),
            ],
        ),
        ("Shell", &[("AG", "yes")]),
        ("Track", &[("ROT", "3"), ("AG", "yes")]),
    ]);
    let rules = Rules::new(&ini);

    let tank = rules.get("TANK").unwrap();
    assert_eq!(tank.turret, Some(360));
    assert_eq!(
        tank.body_turn,
        Some(360),
        "hull ROT independent of turret bind"
    );
    assert!(!tank.primary.as_ref().unwrap().guided);
    assert!(!tank.primary.as_ref().unwrap().omni);

    let inst = rules.get("INST").unwrap();
    assert_eq!(inst.turret, Some(0));
    assert_eq!(inst.body_turn, Some(0), "missing hull ROT stays 0");
    assert!(inst.primary.as_ref().unwrap().guided);
    assert!(inst.primary.as_ref().unwrap().omni);

    assert_eq!(rules.get("BARE").unwrap().turret, None);
    assert_eq!(
        rules.get("BARE").unwrap().body_turn,
        Some(0),
        "no-turret vehicle still reads hull ROT"
    );
    // 1.5×45 = 67.5 → effective round 68.
    assert_eq!(rules.get("FRAC").unwrap().turret, Some(68));
    assert_eq!(rules.get("FRAC").unwrap().body_turn, Some(68));

    let prom = rules.get("PROM").unwrap();
    assert_eq!(prom.turret, Some(180));
    assert_eq!(prom.body_turn, Some(180));
    assert!(prom.primary.is_none());
    assert!(prom.secondary.as_ref().unwrap().guided);
    assert!(prom.secondary.as_ref().unwrap().omni);

    let dual = rules.get("DUAL").unwrap();
    assert_eq!(dual.turret, Some(90));
    assert_eq!(dual.body_turn, Some(90));
    assert!(!dual.primary.as_ref().unwrap().guided);
    assert!(!dual.primary.as_ref().unwrap().omni);
    assert!(dual.secondary.as_ref().unwrap().guided);
    assert!(dual.secondary.as_ref().unwrap().omni);

    // Aircraft / infantry never bind turrets even with Turret=yes.
    assert_eq!(rules.get("ORCA").unwrap().turret, None);
    assert_eq!(rules.get("ORCA").unwrap().body_turn, None);
    assert_eq!(rules.get("E1").unwrap().turret, None);
    assert_eq!(
        rules.get("E1").unwrap().body_turn,
        Some(360),
        "infantry hull ROT without turret"
    );

    // Arcing / Inviso keep guided from projectile ROT, not ballistics style.
    let style = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "ARC"), ("1", "INV")]),
        ("ARC", &[("Primary", "ArcGun"), ("Strength", "100")]),
        ("INV", &[("Primary", "InvGun"), ("Strength", "100")]),
        (
            "ArcGun",
            &[
                ("Damage", "10"),
                ("Range", "5"),
                ("ROF", "10"),
                ("Projectile", "ArcProj"),
            ],
        ),
        (
            "InvGun",
            &[
                ("Damage", "10"),
                ("Range", "5"),
                ("ROF", "10"),
                ("Projectile", "InvProj"),
            ],
        ),
        ("ArcProj", &[("Arcing", "yes"), ("ROT", "5"), ("AA", "no")]),
        ("InvProj", &[("ROT", "8"), ("Inviso", "yes")]),
    ]));
    let arc = style.get("ARC").unwrap().primary.as_ref().unwrap();
    assert_eq!(arc.ballistics.style, 1);
    assert!(arc.guided);
    let inv = style.get("INV").unwrap().primary.as_ref().unwrap();
    assert_eq!(inv.ballistics.style, 0);
    assert!(inv.guided);
}

#[test]
fn rot_to_step32_rounds_and_clamps() {
    assert_eq!(rot_to_step32(0.0), 0);
    assert_eq!(rot_to_step32(8.0), 360);
    assert_eq!(rot_to_step32(1.5), 68);
    assert_eq!(rot_to_step32(-2.0), 0);
    assert_eq!(rot_to_step32(f64::NAN), 0);
}

#[test]
fn body_turn_from_real_rules_independent_of_turret() {
    let rules = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "E1"), ("1", "SNIPE")]),
        ("VehicleTypes", &[("0", "MTNK"), ("1", "HARV")]),
        ("AircraftTypes", &[("0", "ORCA")]),
        ("BuildingTypes", &[("0", "GACNST")]),
        ("E1", &[("Strength", "125"), ("Primary", "M60")]),
        (
            "SNIPE",
            &[("Strength", "125"), ("ROT", "5"), ("Primary", "M60")],
        ),
        (
            "MTNK",
            &[
                ("Strength", "300"),
                ("Turret", "yes"),
                ("ROT", "5"),
                ("Primary", "M60"),
            ],
        ),
        (
            "HARV",
            &[("Strength", "1000"), ("ROT", "3"), ("Harvester", "yes")],
        ),
        (
            "ORCA",
            &[("Strength", "150"), ("ROT", "8"), ("Primary", "M60")],
        ),
        (
            "GACNST",
            &[
                ("Strength", "1000"),
                ("ROT", "8"),
                ("ConstructionYard", "yes"),
            ],
        ),
        (
            "M60",
            &[
                ("Damage", "15"),
                ("Range", "4"),
                ("ROF", "20"),
                ("Projectile", "Bullet"),
            ],
        ),
        ("Bullet", &[("AG", "yes")]),
    ]));
    assert_eq!(rules.get("E1").unwrap().body_turn, Some(0));
    assert_eq!(rules.get("E1").unwrap().turret, None);
    assert_eq!(rules.get("SNIPE").unwrap().body_turn, Some(225));
    assert_eq!(rules.get("MTNK").unwrap().body_turn, Some(225));
    assert_eq!(rules.get("MTNK").unwrap().turret, Some(225));
    assert_eq!(rules.get("HARV").unwrap().body_turn, Some(135));
    assert_eq!(rules.get("HARV").unwrap().turret, None);
    assert_eq!(rules.get("ORCA").unwrap().body_turn, None);
    assert_eq!(rules.get("GACNST").unwrap().body_turn, None);
}

#[test]
fn dock_allow_list_empty_default_unrestricted_unknown_not_empty() {
    assert!(Rules::default().dock_allow_list("HARV").is_none());

    let missing = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "HARV")]),
        ("BuildingTypes", &[("0", "GAREFN")]),
        ("HARV", &[("Harvester", "yes"), ("Storage", "20")]),
        ("GAREFN", &[("Refinery", "yes")]),
    ]));
    assert!(missing.dock_allow_list("HARV").is_none());
    assert!(missing.dock_allow_list("harv").is_none());

    let blank = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "HARV")]),
        ("BuildingTypes", &[("0", "GAREFN")]),
        (
            "HARV",
            &[("Harvester", "yes"), ("Storage", "20"), ("Dock", "")],
        ),
        ("GAREFN", &[("Refinery", "yes")]),
    ]));
    assert!(blank.dock_allow_list("HARV").is_none());

    let unknown = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "HARV")]),
        ("BuildingTypes", &[("0", "GAREFN")]),
        (
            "HARV",
            &[
                ("Harvester", "yes"),
                ("Storage", "20"),
                ("Dock", "NOPE,ALSOMISSING"),
            ],
        ),
        ("GAREFN", &[("Refinery", "yes")]),
    ]));
    let allow = unknown
        .dock_allow_list("HARV")
        .expect("non-empty Dock stays restricted");
    assert!(
        allow.is_empty(),
        "all-unknown Dock must not become unrestricted"
    );
}

#[test]
fn dock_allow_list_custom_mixed_case_ordered_compact() {
    let rules = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "CUSTMIN"), ("1", "HARV")]),
        (
            "BuildingTypes",
            &[("0", "CUSTREF"), ("1", "GAREFN"), ("2", "NAREFN")],
        ),
        (
            "CUSTMIN",
            &[
                ("Harvester", "yes"),
                ("Storage", "10"),
                ("Dock", "narefn,CUSTREF,NoPe,garefn,CUSTREF"),
            ],
        ),
        ("HARV", &[("Harvester", "yes"), ("Storage", "20")]),
        ("CUSTREF", &[("Refinery", "yes")]),
        ("GAREFN", &[("Refinery", "yes")]),
        ("NAREFN", &[("Refinery", "yes")]),
    ]));

    let allow = rules.dock_allow_list("custmin").expect("Dock present");
    let narefn = rules.get("NAREFN").unwrap().index;
    let custref = rules.get("CUSTREF").unwrap().index;
    let garefn = rules.get("GAREFN").unwrap().index;
    assert_eq!(
        allow,
        &[narefn, custref, garefn],
        "INI order, skip unknown, dedupe"
    );
    assert!(rules.dock_allow_list("HARV").is_none());
}

#[test]
fn radiation_crates_powerups_mp_and_rule_readers() {
    let rules = Rules::new(&sections(&[
        (
            "Radiation",
            &[
                ("RadDurationMultiple", "2"),
                ("RadApplicationDelay", "16"),
                ("RadLevelMax", "400"),
                ("RadLevelDelay", "90"),
                ("RadLevelFactor", "0.2"),
            ],
        ),
        (
            "CrateRules",
            &[
                ("CrateMaximum", "10"),
                ("CrateMinimum", "2"),
                ("CrateRadius", "4"),
                ("CrateRegen", "5"),
                ("FreeMCV", "no"),
            ],
        ),
        (
            "Powerups",
            &[
                ("Money", "20,MONEY,yes,2000"),
                ("ICBM", "2,CHEMISLE,yes"),
                ("Armor", "5,ARMOR,no,1.5"),
            ],
        ),
        (
            "MultiplayerDialogSettings",
            &[
                ("Money", "8000"),
                ("UnitCount", "6"),
                ("MaxUnitCount", "10"),
                ("Crates", "yes"),
                ("TechLevel", "9"),
                ("MustAlly", "yes"),
                ("AllyChangeAllowed", "no"),
                ("TiberiumGrows", "no"),
            ],
        ),
        ("AircraftTypes", &[("0", "ORCA")]),
        ("ORCA", &[("Strength", "100"), ("FlightLevel", "400")]),
        (
            "General",
            &[("FlightLevel", "900"), ("PadAircraft", "ORCA,BEAG")],
        ),
    ]));
    assert_eq!(rules.radiation.duration_multiple, 2);
    assert_eq!(rules.radiation.application_delay, 16);
    assert_eq!(rules.radiation.level_max, 400);
    assert_eq!(rules.radiation.level_factor, 200); // 0.2 → milliscale
    assert_eq!(rules.general.radiation.level_factor_1000, 200);
    assert_eq!(rules.crates.maximum, 10);
    assert_eq!(rules.crates.minimum, 2);
    assert_eq!(rules.crates.radius, 4);
    assert_eq!(rules.crates.regen, 5);
    assert!(!rules.crates.free_mcv);
    assert_eq!(rules.icbm_type(), "CHEMISLE");
    assert!(rules.powerups().iter().any(|p| p.kind == PowerupKind::Icbm));
    let money = rules
        .powerups()
        .iter()
        .find(|p| p.kind == PowerupKind::Money)
        .unwrap();
    assert_eq!(money.shares, 20);
    assert_eq!(money.data, 2000);
    assert_eq!(rules.mp.money, 8_000);
    assert_eq!(rules.mp.unit_count, 6);
    assert!(rules.mp.crates);
    assert_eq!(rules.mp.tech_level, 9);
    assert!(rules.mp.must_ally);
    assert!(!rules.mp.ally_change_allowed);
    assert!(!rules.mp.tiberium_grows);
    let orca = rules.get("ORCA").unwrap();
    assert_eq!(rules.flight_level_of(orca), 400);
    assert!(rules.is_pad_aircraft("ORCA"));
    assert!(!rules.is_pad_aircraft("BEAG2"));
}

#[test]
fn elevation_model_binds_independently_of_the_projectile_switch() {
    let rules = Rules::new(&sections(&[
        (
            "ElevationModel",
            &[
                ("ElevationIncrement", "3"),
                ("ElevationIncrementBonus", "1.5"),
                ("ElevationBonusCap", "4"),
            ],
        ),
        ("VehicleTypes", &[("0", "Truck")]),
        ("Truck", &[("Primary", "Gun"), ("Secondary", "Other")]),
        (
            "Gun",
            &[("Damage", "10"), ("Range", "5"), ("Projectile", "Round")],
        ),
        (
            "Other",
            &[("Damage", "10"), ("Range", "5"), ("Projectile", "Plain")],
        ),
        ("Round", &[("SubjectToElevation", "yes")]),
        ("Plain", &[("AG", "yes")]),
    ]));
    assert_eq!(
        rules.general.combat.elevation,
        rera21_sim::battle::ElevationModel::from_increments(3, |steps| (steps * 3 / 2).min(4))
    );
    let unit = rules.get("Truck").unwrap();
    assert!(
        unit.primary
            .as_ref()
            .unwrap()
            .ballistics
            .subject_to_elevation
    );
    assert!(
        !unit
            .secondary
            .as_ref()
            .unwrap()
            .ballistics
            .subject_to_elevation
    );
}

#[test]
fn a_delayed_warhead_and_its_receiving_building_opt_in_independently() {
    let rules = Rules::new(&sections(&[
        ("BuildingTypes", &[("0", "Store"), ("1", "Depot")]),
        (
            "Store",
            &[("Strength", "1"), ("EligibleForDelayKill", "yes")],
        ),
        ("Depot", &[("Strength", "10"), ("Explodes", "yes")]),
        ("Warheads", &[("0", "Delayed"), ("1", "Plain")]),
        (
            "Delayed",
            &[
                ("CausesDelayKill", "yes"),
                ("DelayKillAtMax", "7.0"),
                ("DelayKillFrames", "12"),
            ],
        ),
        ("Plain", &[("CellSpread", "3")]),
    ]));
    let eligible = |name: &str| {
        rules
            .abilities(rules.get(name).unwrap().index)
            .unwrap()
            .eligible_for_delay_kill
    };
    assert!(eligible("Store"));
    assert!(!eligible("Depot"));
    let custom = rules.warhead("Delayed").unwrap();
    assert!(custom.causes_delay_kill);
    assert_eq!(
        (custom.delay_kill_frames, custom.delay_kill_at_max_1000),
        (12, 7000)
    );
    let default = rules.warhead("Plain").unwrap();
    assert!(!default.causes_delay_kill);
    assert_eq!(
        (default.delay_kill_frames, default.delay_kill_at_max_1000),
        (5, 1000)
    );
}

#[test]
fn infantry_body_lists_override_defaults_and_distinguish_nonhuman_actors() {
    let rules = Rules::new(&sections(&[
        ("General", &[("DeadBodies", "Ash, Dust, Ash")]),
        (
            "InfantryTypes",
            &[("0", "Person"), ("1", "Animal"), ("2", "Droid")],
        ),
        ("Person", &[("Strength", "100")]),
        ("Animal", &[("NotHuman", "yes")]),
        ("Droid", &[("NotHuman", "yes"), ("DeadBodies", "Scrap")]),
    ]));
    let bodies = |name: &str| rules.dead_bodies(rules.get(name).unwrap().index);
    assert_eq!(bodies("Person"), ["Ash", "Dust", "Ash"]);
    assert!(bodies("Animal").is_empty());
    assert_eq!(bodies("Droid"), ["Scrap"]);
    assert!(Rules::new(&sections(&[])).general.dead_bodies.is_empty());
}

#[test]
fn a_positive_tech_level_does_not_grant_an_owner() {
    let ini = sections(&[
        ("Countries", &[("0", "Alpha"), ("1", "Beta")]),
        ("Alpha", &[("Side", "GDI")]),
        ("Beta", &[("Side", "Nod")]),
        ("BuildingTypes", &[("0", "Apartment"), ("1", "Workshop")]),
        ("Apartment", &[("TechLevel", "1"), ("Cost", "400")]),
        ("Workshop", &[("TechLevel", "1"), ("Owner", "Alpha")]),
        ("InfantryTypes", &[("0", "Observer")]),
        ("Observer", &[("TechLevel", "4"), ("Owner", "")]),
    ]);
    let rules = Rules::new(&ini);
    for id in ["Apartment", "Observer"] {
        let t = rules.get(id).unwrap();
        assert!(!rules.faction_owns(0, t));
        assert!(!rules.faction_owns(1, t));
        assert!(!rules.country_owns(t, Some("Alpha")));
    }
    let t = rules.get("Workshop").unwrap();
    assert!(rules.faction_owns(0, t));
    assert!(rules.country_owns(t, Some("Alpha")));
    assert!(!rules.faction_owns(1, t));
}

#[test]
fn prerequisites_only_bind_registered_buildings_and_group_tokens() {
    let rules = Rules::new(&sections(&[
        ("BuildingTypes", &[("0", "YARD"), ("1", "PLANT")]),
        (
            "General",
            &[
                ("PrerequisitePower", "PLANT,REMOVED"),
                ("PrerequisiteTech", "REMOVED"),
            ],
        ),
        ("InfantryTypes", &[("0", "UNIT")]),
        ("REMOVED", &[("TechLevel", "1")]),
        ("UNIT", &[("Prerequisite", "REMOVED,power,YaRd,UNIT")]),
    ]));
    assert_eq!(rules.get("UNIT").unwrap().prerequisites, ["power", "YaRd"]);
    assert_eq!(rules.general.prereq_list(PrereqCategory::Power), ["PLANT"]);
    assert!(rules.general.prereq_list(PrereqCategory::Tech).is_empty());
    assert!(rules.general.prereq_defined[PrereqCategory::Tech as usize]);
}

#[test]
fn drive_defaults_follow_crusher_and_explicit_classes_win_on_rails() {
    use rera21_sim::map::terrain::{LandKind, SpeedClass};
    let rules = Rules::new(&sections(&[
        (
            "VehicleTypes",
            &[("0", "LIGHT"), ("1", "HEAVY"), ("2", "SPECIAL")],
        ),
        (
            "LIGHT",
            &[("Locomotor", "Vehicle"), ("MovementZone", "Destroyer")],
        ),
        ("HEAVY", &[("Locomotor", "Vehicle"), ("Crusher", "yes")]),
        (
            "SPECIAL",
            &[
                ("Locomotor", "Vehicle"),
                ("Crusher", "yes"),
                ("SpeedType", "Wheel"),
            ],
        ),
        ("OverlayTypes", &[("0", "RAIL"), ("1", "DECOR")]),
        ("RAIL", &[("Land", "Railroad")]),
        ("DECOR", &[("Land", "Rock")]),
    ]));
    for (id, class) in [
        ("LIGHT", SpeedClass::Wheel),
        ("HEAVY", SpeedClass::Track),
        ("SPECIAL", SpeedClass::Wheel),
    ] {
        assert_eq!(rules.get(id).unwrap().speed_class, Some(class));
    }
    assert_eq!(
        rules.overlay_land,
        [
            Some(OverlayLand::Travel(LandKind::Railroad)),
            Some(OverlayLand::Travel(LandKind::Rock))
        ]
    );
}
