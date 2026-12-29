use super::super::{Rules, Sections};
use super::WeaponIndex;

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
fn stationary_fire_is_opt_in_and_belongs_to_the_weapon_slot() {
    let rows = sections(&[
        ("VehicleTypes", &[("0", "Carrier")]),
        ("Carrier", &[("Primary", "Release"), ("Secondary", "Hold")]),
        ("Release", &[("Damage", "50"), ("Projectile", "Payload")]),
        (
            "Hold",
            &[
                ("Damage", "50"),
                ("Projectile", "Payload"),
                ("FireWhileMoving", "no"),
            ],
        ),
        ("Payload", &[("Vertical", "yes")]),
    ]);
    let rules = Rules::new(&rows);
    let unit = rules.get("Carrier").unwrap();
    assert!(!unit.primary.as_ref().unwrap().ballistics.stationary_fire);
    assert!(unit.secondary.as_ref().unwrap().ballistics.stationary_fire);
}

#[test]
fn ordinary_vertical_rounds_use_the_projectile_not_artillery_gravity() {
    for (properties, expected) in [
        (
            vec![
                ("Vertical", "yes"),
                ("DetonationAltitude", "8192"),
                ("Acceleration", "2"),
            ],
            (Some(8192), 2),
        ),
        (vec![("Vertical", "yes")], (Some(0), 3)),
        (vec![("Vertical", "yes"), ("Inviso", "yes")], (None, 0)),
        (vec![("Vertical", "no")], (None, 0)),
    ] {
        let rows = sections(&[
            ("VehicleTypes", &[("0", "Carrier")]),
            ("Carrier", &[("Primary", "Release")]),
            (
                "Release",
                &[("Damage", "50"), ("Range", "2"), ("Projectile", "Payload")],
            ),
            ("Payload", &properties),
            ("AudioVisual", &[("Gravity", "12")]),
        ]);
        let rules = Rules::new(&rows);
        let gun = rules
            .get("Carrier")
            .unwrap()
            .primary
            .as_ref()
            .unwrap()
            .ballistics;
        assert_eq!((gun.drop_ceiling, gun.gravity), expected);
        assert_eq!(gun.style, 0);
    }
}

#[test]
fn drop_speed_uses_final_range_and_reserves_authored_speed_for_turning_rounds() {
    for (rot, floater, gravity, expected) in [
        ("0", "no", "6", 52),
        ("0", "yes", "6", 37),
        ("0", "yes", "7", 40),
        ("1", "no", "6", 51),
        ("1", "yes", "7", 51),
    ] {
        let rows = sections(&[
            ("VehicleTypes", &[("0", "Carrier")]),
            ("Carrier", &[("Primary", "Release")]),
            (
                "Release",
                &[
                    ("Damage", "50"),
                    ("Range", "1.5"),
                    ("Speed", "20"),
                    ("Projectile", "Payload"),
                ],
            ),
            (
                "Payload",
                &[
                    ("Vertical", "yes"),
                    ("ROT", rot),
                    ("Floater", floater),
                    ("Acceleration", "1"),
                ],
            ),
            ("AudioVisual", &[("Gravity", gravity)]),
        ]);
        let rules = Rules::new(&rows);
        let gun = rules
            .get("Carrier")
            .unwrap()
            .primary
            .as_ref()
            .unwrap()
            .ballistics;
        assert_eq!((gun.speed_256, gun.gravity), (expected, 1));
    }
}

#[test]
fn wave_emission_does_not_depend_on_a_positive_ambient_damage_or_warhead_name() {
    for ambient in [None, Some("0"), Some("15")] {
        let mut weapon = vec![
            ("Damage", "4"),
            ("Range", "6"),
            ("IsSonic", "yes"),
            ("Projectile", "Flat"),
        ];
        if let Some(value) = ambient {
            weapon.push(("AmbientDamage", value));
        }
        let rows = sections(&[
            ("VehicleTypes", &[("0", "Boat")]),
            ("Boat", &[("Primary", "A"), ("Secondary", "B")]),
            ("A", &weapon),
            ("Flat", &[("Level", "yes")]),
            ("AudioVisual", &[("Gravity", "12")]),
            (
                "B",
                &[
                    ("Damage", "3"),
                    ("Range", "5"),
                    ("AmbientDamage", "10"),
                    ("Warhead", "W"),
                ],
            ),
            ("W", &[("Sonic", "yes")]),
        ]);
        let rules = Rules::new(&rows);
        let unit = rules.get("Boat").unwrap();
        let primary = unit.primary.as_ref().unwrap().ballistics;
        assert_eq!(
            primary.sonic_damage,
            Some(if ambient == Some("15") { 15 } else { 0 })
        );
        assert_eq!(primary.gravity, 12);
        assert_eq!(
            unit.secondary.as_ref().unwrap().ballistics.sonic_damage,
            None
        );
    }
}

#[test]
fn a_magnetic_beam_opens_a_field_and_has_no_color_of_its_own() {
    for (value, magnetic) in [(Some("yes"), true), (Some("no"), false), (None, false)] {
        let mut weapon = vec![("Damage", "1"), ("Range", "12")];
        weapon.extend(value.map(|v| ("IsMagBeam", v)));
        let rows = sections(&[
            ("VehicleTypes", &[("0", "Emitter")]),
            ("Emitter", &[("Primary", "Pull")]),
            ("Pull", &weapon),
            ("AudioVisual", &[("MagnaBeamColor", "1,2,3")]),
        ]);
        let rules = Rules::new(&rows);
        let unit = rules.get("Emitter").unwrap();
        let gun = unit.primary.as_ref().unwrap().ballistics;
        assert_eq!((gun.magnetic, gun.beam), (magnetic, None));
    }
}

#[test]
fn a_promoted_magnetic_beam_keeps_the_socket_of_the_unit() {
    let weapon = [("Damage", "1"), ("Range", "12"), ("IsMagBeam", "yes")];
    let rows = sections(&[
        ("VehicleTypes", &[("0", "Emitter")]),
        (
            "Emitter",
            &[
                ("Primary", "Pull"),
                ("Secondary", "Shake"),
                ("ElitePrimary", "ElitePull"),
                ("PrimaryFireFLH", "85,0,130"),
                ("TurretOffset", "-100"),
            ],
        ),
        ("Pull", &weapon),
        ("Shake", &weapon),
        ("ElitePull", &weapon),
    ]);
    let rules = Rules::new(&rows);
    let unit = rules.get("Emitter").unwrap();
    let abilities = rules.abilities(unit.index).unwrap();
    let (_, _, first, second) = abilities
        .elite_weapon_pack(unit.primary.as_ref(), unit.secondary.as_ref())
        .unwrap();
    assert!(first.magnetic && second.magnetic);
    assert_eq!((first.mount.flh, first.mount.pivot), ([85, 0, 130], -100));
    assert_eq!(
        second.mount,
        unit.secondary.as_ref().unwrap().ballistics.mount
    );
}

#[test]
fn guided_height_mode_is_a_projectile_setting() {
    let rows = sections(&[
        ("VehicleTypes", &[("0", "Carrier")]),
        ("Carrier", &[("Primary", "A"), ("Secondary", "B")]),
        (
            "A",
            &[
                ("Damage", "1"),
                ("Range", "7"),
                ("Projectile", "Low"),
                ("Speed", "25"),
            ],
        ),
        (
            "B",
            &[
                ("Damage", "1"),
                ("Range", "7"),
                ("Projectile", "High"),
                ("Level", "yes"),
            ],
        ),
        ("Low", &[("ROT", "12"), ("Level", "yes"), ("Arm", "2")]),
        ("High", &[("ROT", "12")]),
    ]);
    let rules = Rules::new(&rows);
    let unit = rules.get("Carrier").unwrap();
    let low = unit.primary.as_ref().unwrap().ballistics;
    assert!(low.level);
    assert_eq!((low.speed_256, low.turn, low.arm), (64, 12, 2));
    assert!(!unit.secondary.as_ref().unwrap().ballistics.level);
}

#[test]
fn scanner_and_approach_are_read_independently_of_the_unit_name() {
    let rules = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "SENTRY"), ("1", "OTHER")]),
        (
            "SENTRY",
            &[
                ("DefaultToGuardArea", "yes"),
                ("CanApproachTarget", "no"),
                ("CanRecalcApproachTarget", "no"),
                ("Secondary", "Search"),
            ],
        ),
        (
            "Search",
            &[("Range", "5"), ("NeverUse", "yes"), ("Projectile", "Round")],
        ),
        ("Round", &[("AG", "yes")]),
        ("OTHER", &[("Strength", "80")]),
    ]));
    let sentry = rules.get("SENTRY").unwrap();
    let ability = rules.abilities(sentry.index).unwrap();
    assert!(ability.default_to_guard_area);
    assert!(!ability.can_approach_target && !ability.can_recalc_approach_target);
    let scanner = sentry.secondary.as_ref().unwrap();
    assert_eq!((scanner.targets, scanner.range_256), (0, 1280));
    let ordinary = rules.abilities(rules.get("OTHER").unwrap().index).unwrap();
    assert!(!ordinary.default_to_guard_area);
    assert!(ordinary.can_approach_target && ordinary.can_recalc_approach_target);
}

#[test]
fn sabotage_cursor_belongs_to_each_weapon_and_defaults_off() {
    for (flag, expected) in [("yes", true), ("no", false)] {
        let rules = Rules::new(&sections(&[
            ("InfantryTypes", &[("0", "Scout")]),
            (
                "Scout",
                &[("Primary", "Rifle"), ("Secondary", "Charge"), ("C4", "yes")],
            ),
            (
                "Rifle",
                &[("Damage", "4"), ("Range", "6"), ("Projectile", "Shot")],
            ),
            (
                "Charge",
                &[
                    ("Damage", "80"),
                    ("Range", "1.5"),
                    ("Projectile", "Shot"),
                    ("SabotageCursor", flag),
                ],
            ),
            ("Shot", &[("SabotageCursor", "yes")]),
        ]));
        let unit = rules.get("Scout").unwrap();
        assert!(!unit.primary.as_ref().unwrap().ballistics.sabotage_cursor);
        assert_eq!(
            unit.secondary.as_ref().unwrap().ballistics.sabotage_cursor,
            expected
        );
    }
}

#[test]
fn instant_shot_gravity_is_independent_of_radial_scatter() {
    let rules = Rules::new(&sections(&[
        ("AudioVisual", &[("Gravity", "12")]),
        ("VehicleTypes", &[("0", "CAR")]),
        ("CAR", &[("Primary", "Loose"), ("Secondary", "Pin")]),
        ("Loose", &[("Projectile", "Miss")]),
        ("Pin", &[("Projectile", "Hit")]),
        (
            "Miss",
            &[
                ("Inviso", "yes"),
                ("Inaccurate", "yes"),
                ("FlakScatter", "no"),
            ],
        ),
        ("Hit", &[("Inviso", "yes"), ("Inaccurate", "no")]),
    ]));
    let car = rules.get("CAR").unwrap();
    let loose = car.primary.as_ref().unwrap();
    assert_eq!(loose.flak_scatter_256, 0);
    assert_eq!((loose.ballistics.style, loose.ballistics.gravity), (0, 12));
    assert_eq!(car.secondary.as_ref().unwrap().ballistics.gravity, 0);
}

#[test]
fn uncertain_guided_rounds_omit_predictions_without_changing_flight_or_scatter() {
    let rules = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "CAR")]),
        ("CAR", &[("Primary", "Plain"), ("Secondary", "Loose")]),
        ("Plain", &[("Projectile", "Guided")]),
        ("Loose", &[("Projectile", "Uncertain")]),
        ("Guided", &[("ROT", "5")]),
        ("Uncertain", &[("ROT", "5"), ("Inaccurate", "yes")]),
    ]));
    let car = rules.get("CAR").unwrap();
    let mut plain = car.primary.as_ref().unwrap().ballistics;
    let loose = car.secondary.as_ref().unwrap();
    assert!(plain.turn > 0 && !plain.uncertain_hit);
    assert_eq!(loose.flak_scatter_256, 0);
    plain.uncertain_hit = true;
    assert_eq!(loose.ballistics, plain);
}

#[test]
fn flak_scatter_respects_projectile_kind_and_combat_rules() {
    let build = |limit: &str| {
        Rules::new(&sections(&[
            ("CombatDamage", &[("BallisticScatter", limit)]),
            ("VehicleTypes", &[("0", "CAR"), ("1", "OTHER")]),
            ("CAR", &[("Primary", "Gun"), ("Secondary", "AirGun")]),
            ("OTHER", &[("Primary", "Rocket"), ("Secondary", "Shell")]),
            ("Gun", &[("Projectile", "Arc")]),
            ("AirGun", &[("Projectile", "Air")]),
            ("Rocket", &[("Projectile", "Guided")]),
            ("Shell", &[("Projectile", "Plain")]),
            (
                "Arc",
                &[
                    ("Arcing", "yes"),
                    ("Inaccurate", "yes"),
                    ("FlakScatter", "yes"),
                ],
            ),
            ("Air", &[("Inviso", "yes"), ("FlakScatter", "yes")]),
            ("Guided", &[("ROT", "5"), ("FlakScatter", "yes")]),
            ("Plain", &[("Arcing", "yes")]),
        ]))
    };
    let rules = build("0.75");
    let car = rules.get("CAR").unwrap();
    assert_eq!(car.primary.as_ref().unwrap().flak_scatter_256, 192);
    assert_eq!(car.secondary.as_ref().unwrap().flak_scatter_256, 384);
    let other = rules.get("OTHER").unwrap();
    assert_eq!(other.primary.as_ref().unwrap().flak_scatter_256, 0);
    assert_eq!(other.secondary.as_ref().unwrap().flak_scatter_256, 0);
    assert_eq!(
        build("0")
            .get("CAR")
            .unwrap()
            .secondary
            .as_ref()
            .unwrap()
            .flak_scatter_256,
        0
    );
}

#[test]
fn one_numbered_weapon_binds_laser_and_resolves_split_only_once() {
    let ini = sections(&[
        ("VehicleTypes", &[("0", "CAR")]),
        (
            "CAR",
            &[
                ("WeaponCount", "1"),
                ("Weapon1", "Ray"),
                ("EliteWeapon1", "Elite"),
            ],
        ),
        (
            "Ray",
            &[
                ("IsLaser", "yes"),
                ("LaserDuration", "15"),
                ("IsHouseColor", "yes"),
                ("Range", "10"),
                ("Projectile", "Splitter"),
                ("Damage", "100"),
                ("Warhead", "Payload"),
            ],
        ),
        (
            "Splitter",
            &[("ShrapnelCount", "3"), ("ShrapnelWeapon", "Shard")],
        ),
        (
            "Shard",
            &[
                ("IsLaser", "true"),
                ("LaserDuration", "8"),
                ("Range", "3"),
                ("Projectile", "Single"),
                ("Damage", "30"),
                ("Warhead", "Payload"),
            ],
        ),
        ("Single", &[("Inviso", "yes")]),
        ("Payload", &[("Verses", "50%"), ("AnimList", "FLASH")]),
    ]);
    let lookup = super::super::SectionIndex::build(&ini);
    assert_eq!(lookup.primary_name("CAR", true), "Elite");
    let rules = Rules::new(&ini);
    let primary = rules.get("CAR").unwrap().primary.as_ref().unwrap();
    let profile = rules.weapons.lasers[primary.ballistics.laser_id as usize - 1];
    assert!(profile.house_color);
    assert_eq!(profile.duration, 15);
    let split = profile.split.unwrap();
    assert_eq!(
        (split.count, split.weapon.damage, split.weapon.verses[0]),
        (3, 30, 500)
    );
    let fragment = rules.weapons.lasers[split.child as usize - 1];
    assert!(fragment.split.is_none());
    assert_eq!(fragment.duration, 8);
}

#[test]
fn muzzle_timing_keeps_a_missing_image_distinct_from_an_empty_direction() {
    let ini = sections(&[
        ("VehicleTypes", &[("0", "CAR")]),
        ("CAR", &[("Primary", "Twin"), ("Secondary", "Drop")]),
        ("Twin", &[("Anim", "Fire,fire,,Blank,Fire,Fire,None,fire")]),
        ("Drop", &[("Anim", "Fire"), ("LimboLaunch", "yes")]),
    ]);
    let rules = Rules::new(&ini);
    let mut reads = 0;
    let times = rules.weapons.muzzle_timing(|name| {
        reads += 1;
        if name.eq_ignore_ascii_case("fire") {
            4
        } else {
            0
        }
    });
    let car = rules.get("CAR").unwrap();
    let primary = car.primary.as_ref().unwrap().ballistics;
    assert_eq!(reads, 2);
    assert_eq!(
        times[primary.muzzle_id as usize - 1].as_ref(),
        &[
            Some(4),
            Some(4),
            None,
            Some(0),
            Some(4),
            Some(4),
            None,
            Some(4)
        ],
    );
    let secondary = car.secondary.as_ref().unwrap().ballistics;
    assert_eq!(secondary.muzzle_id, 0);
    assert!(!primary.limbo_launch);
    assert!(secondary.limbo_launch);
}

#[test]
fn shelter_flash_is_one_name_or_absent() {
    let read = super::super::occupant_anim;
    assert_eq!(read("  Window  "), Some("Window"));
    for raw in [
        "",
        "none",
        "<none>",
        "NULL",
        "Left,Right",
        "Left,",
        ",Right",
    ] {
        assert_eq!(read(raw), None, "{raw}");
    }
}

#[test]
fn garrison_payload_uses_rank_specific_warhead_even_without_impact_art() {
    let rules = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "Crew"), ("1", "Guard")]),
        (
            "Crew",
            &[
                ("Primary", "Sidearm"),
                ("Occupier", "yes"),
                ("OccupyWeapon", "Rifle"),
                ("EliteOccupyWeapon", "Flame"),
            ],
        ),
        ("Guard", &[("Primary", "Sidearm"), ("Occupier", "yes")]),
        ("Sidearm", &[("Warhead", "Silent")]),
        ("Rifle", &[("Warhead", "burst")]),
        ("Flame", &[("Warhead", "Burn")]),
        ("Silent", &[("InfDeath", "0")]),
        ("Burst", &[("InfDeath", "1"), ("ProneDamage", "50%")]),
        ("Burn", &[("InfDeath", "4"), ("ProneDamage", "75%")]),
    ]));
    let crew = rules.get("Crew").unwrap();
    let elite = rules
        .abilities(crew.index)
        .unwrap()
        .elite_occupant
        .as_ref()
        .unwrap();
    let payload = |gun: super::Ballistics| {
        assert_eq!(gun.impact_id, 0);
        let wh = rules.weapons.payloads[gun.payload_id as usize - 1];
        (wh.infantry_death, wh.prone_damage_1000)
    };
    assert_eq!(payload(crew.quarters.ballistics), (1, Some(500)));
    assert_eq!(payload(elite.1), (4, Some(750)));
    assert_eq!(
        payload(rules.get("Guard").unwrap().quarters.ballistics),
        (0, Some(1000))
    );
}

#[test]
fn garrison_flash_timing_is_independent_of_directional_fire() {
    let rules = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "Crew"), ("1", "Guard")]),
        ("Crew", &[("Primary", "Gun"), ("Occupier", "yes")]),
        ("Guard", &[("Primary", "Quiet"), ("Occupier", "yes")]),
        ("Gun", &[("Anim", "Front,Back"), ("OccupantAnim", "Window")]),
        ("Quiet", &[("Anim", "Front"), ("OccupantAnim", "None")]),
    ]));
    let times = rules.weapons.muzzle_timing(|name| match name {
        "Front" => 2,
        "Back" => 3,
        "Window" => 7,
        _ => panic!("unexpected image {name}"),
    });
    let crew = rules.get("Crew").unwrap();
    let ordinary = crew.primary.as_ref().unwrap().ballistics.muzzle_id;
    let occupied = crew.quarters.ballistics.muzzle_id;
    let silent = rules.get("Guard").unwrap().quarters.ballistics.muzzle_id;
    assert_eq!(times[ordinary as usize - 1].as_ref(), &[Some(2), Some(3)]);
    assert_eq!(times[occupied as usize - 1].as_ref(), &[Some(7)]);
    assert_eq!(times[silent as usize - 1].as_ref(), &[None]);
}

#[test]
fn impact_timing_preserves_profile_slots_and_reads_each_clip_once() {
    let ini = sections(&[
        (
            "CombatDamage",
            &[("SplashList", "Foam,Big"), ("C4Warhead", "Breach")],
        ),
        ("Bullet", &[("AnimList", "Puff,puff")]),
        (
            "Splash",
            &[("Conventional", "yes"), ("AnimList", "Puff,Missing,Big")],
        ),
        ("Breach", &[("AnimList", "Puff,Big")]),
        ("Pulse", &[("EMEffect", "yes"), ("AnimList", "Foam,Puff")]),
        ("Light", &[("Bright", "yes")]),
    ]);
    let lookup = super::super::SectionIndex::build(&ini);
    let mut reads = 0;
    let timings = WeaponIndex::build(&lookup).impact_timing(|name| {
        reads += 1;
        match name {
            "Puff" => 12,
            "Big" => 14,
            "Foam" => 4,
            "Missing" => 0,
            _ => panic!("unexpected animation {name}"),
        }
    });
    let profile = |id: &str| &timings[lookup.impact_ids[id] as usize - 1];
    assert_eq!(reads, 4);
    assert_eq!(profile("bullet").land, [12, 12]);
    assert_eq!(profile("splash").land, [12, 0, 14]);
    assert_eq!(profile("splash").water, [4, 14]);
    assert!(profile("splash").conventional);
    assert!(profile("breach").demolition);
    assert!(profile("pulse").electromagnetic);
    assert!(profile("light").land.is_empty());
    assert!(profile("light").water.is_empty());

    let clocks = WeaponIndex::build(&lookup).impact_timing(|name| match name {
        "Puff" => (12, 2),
        "Big" => (14, 1),
        "Foam" => (4, 4),
        _ => (0, 0),
    });
    let splash = &clocks[lookup.impact_ids["splash"] as usize - 1];
    assert_eq!(splash.land, [(12, 2), (0, 0), (14, 1)]);
    assert_eq!(splash.water, [(4, 4), (14, 1)]);
}

#[test]
fn invisibility_is_independent_of_flight_style_and_scatter() {
    let ini = sections(&[
        ("Gun", &[("Projectile", "Direct")]),
        ("Beam", &[("IsLaser", "yes"), ("Projectile", "Direct")]),
        ("Flak", &[("Projectile", "Scatter")]),
        ("Launcher", &[("Projectile", "Rocket")]),
        ("Direct", &[("Inviso", "yes")]),
        ("Scatter", &[("Inviso", "yes"), ("FlakScatter", "yes")]),
        ("Rocket", &[("ROT", "5")]),
    ]);
    let lookup = super::super::SectionIndex::build(&ini);
    let ballistic = |name| super::parse_ballistics(&lookup, name, "", &[0; 7]);
    for name in ["Gun", "Beam", "Flak"] {
        assert!(ballistic(name).inviso);
    }
    assert!(!ballistic("Launcher").inviso);
    assert!(!ballistic("Missing").inviso);
}

#[test]
fn impact_art_selects_stems_flash_strength_and_special_contacts() {
    use rera21_sim::battle::{Shot, ShotContact, ShotEffect};
    let ini = sections(&[
        (
            "CombatDamage",
            &[("SplashList", "FOAM,WAVE"), ("C4Warhead", "Demolition")],
        ),
        ("General", &[("WeaponNullifyAnim", "SHIELD")]),
        ("Shell", &[("Bright", "yes")]),
        (
            "Payload",
            &[
                ("Bright", "yes"),
                ("Conventional", "yes"),
                ("AnimList", "A,../../bad,B,C"),
            ],
        ),
        (
            "Demolition",
            &[
                ("AnimList", "D1,D2"),
                ("Bright", "yes"),
                ("CombatLightSize", "40%"),
            ],
        ),
        ("Plain", &[("AnimList", "PING")]),
        ("Dim", &[("Bright", "yes"), ("CombatLightSize", "0.1%")]),
        ("Large", &[("Bright", "yes"), ("CombatLightSize", "200%")]),
    ]);
    let lookup = super::super::SectionIndex::build(&ini);
    let index = WeaponIndex::build(&lookup);
    let cue = |name, damage, contact| {
        let b = super::parse_ballistics(&lookup, "Shell", name, &[0; 7]);
        let shot = Shot {
            from: 1,
            to: 2,
            x: 0,
            y: 0,
            tx: 4,
            ty: 0,
            tick: 4,
            flight: 0,
            style: 0,
            anim: b.anim,
            beam: None,
            slot: 0,
            yaw32: 0,
            hull_yaw32: 0,
            effect: ShotEffect {
                profile: b.impact_id,
                damage,
                contact,
                ..ShotEffect::default()
            },
        };
        index.shot_art(&shot)
    };
    let stem = super::super::parse_anim_list_first;
    use ShotContact::*;
    assert_eq!(cue("Payload", 24, Impact), (stem("A"), Some(21)));
    assert_eq!(cue("payload", 25, Impact), (stem("B"), Some(21)));
    assert_eq!(cue("Payload", 200, Impact), (stem("C"), Some(50)));
    assert_eq!(cue("Payload", 600, Impact), (stem("C"), Some(63)));
    assert_eq!(cue("Payload", 50, Fired), (stem("C"), None));
    assert_eq!(cue("Payload", 50, Water), (stem("WAVE"), Some(21)));
    assert_eq!(cue("Payload", 50, Nullified), (stem("SHIELD"), None));
    assert_eq!(cue("Demolition", 1, Impact), (stem("D2"), Some(25)));
    assert_eq!(cue("Plain", 65, Impact), (stem("PING"), None));
    assert_eq!(cue("Dim", 65, Impact), ([0; 16], None));
    assert_eq!(cue("Large", 65, Impact), ([0; 16], Some(63)));
    assert_eq!(cue("Absent", 65, Impact), ([0; 16], None));
}

#[test]
fn death_and_impact_are_selected_by_warhead() {
    let ini = sections(&[
        (
            "Warheads",
            &[("0", "Site"), ("1", "Charge"), ("2", "Plain")],
        ),
        ("Site", &[("InfDeath", "7")]),
        ("Charge", &[("InfDeath", "6"), ("AnimList", "FLASH,SMOKE")]),
        ("Plain", &[("Verses", "100%")]),
    ]);
    let rules = Rules::new(&ini);
    assert_eq!(rules.weapons.warhead("Site").unwrap().infantry_death, 7);
    assert_eq!(rules.weapons.warhead("Plain").unwrap().infantry_death, 0);
    let charge = rules.weapons.warhead("Charge").unwrap();
    assert_eq!(charge.infantry_death, 6);
    assert!(charge.impact_anim[..5].eq_ignore_ascii_case(b"FLASH"));
}

#[test]
fn area_and_drain_roles_survive_rules_ingestion() {
    let rules = Rules::new(&sections(&[
        ("VehicleTypes", &[("0", "Emitter"), ("1", "Siphon")]),
        (
            "Emitter",
            &[
                ("Primary", "Cloud"),
                ("Deployer", "yes"),
                ("DeployFire", "yes"),
            ],
        ),
        ("Siphon", &[("Primary", "Beam"), ("Secondary", "Draw")]),
        ("Warheads", &[("0", "Gas"), ("1", "Pulse")]),
        ("Gas", &[("Psychedelic", "yes"), ("CellSpread", "3")]),
        ("Pulse", &[("PsychicDamage", "yes"), ("CellSpread", "3")]),
        (
            "Cloud",
            &[
                ("AreaFire", "yes"),
                ("Warhead", "Gas"),
                ("Damage", "10"),
                ("Range", "3"),
            ],
        ),
        (
            "Beam",
            &[
                ("DiskLaser", "yes"),
                ("IsLaser", "no"),
                ("Warhead", "Pulse"),
                ("Damage", "12"),
                ("Range", "6"),
            ],
        ),
        (
            "Draw",
            &[
                ("DrainWeapon", "yes"),
                ("Warhead", "Pulse"),
                ("Damage", "1"),
                ("Range", "2"),
            ],
        ),
    ]));
    let gas = rules.warhead("Gas").unwrap();
    let pulse = rules.warhead("Pulse").unwrap();
    assert!(gas.psychedelic && !gas.psychic_damage);
    assert!(!pulse.psychedelic && pulse.psychic_damage);
    assert_eq!(
        rules
            .abilities(rules.get("Emitter").unwrap().index)
            .unwrap()
            .area_deploy,
        Some(0)
    );
    assert!(rules.weapon_flags("Draw").unwrap().drain_weapon);
    let beam = &rules.weapons.lasers[0];
    assert!(beam.disk);
    assert_eq!(beam.duration, 10);
    assert_ne!(
        rules
            .get("Siphon")
            .unwrap()
            .primary
            .as_ref()
            .unwrap()
            .ballistics
            .laser_id,
        0
    );
}

#[test]
fn indexes_warheads_and_weapon_flags() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "E1")]),
        ("Warheads", &[("0", "SA"), ("1", "Controller")]),
        (
            "E1",
            &[
                ("Strength", "125"),
                ("Primary", "M1Carbine"),
                ("Secondary", "none"),
            ],
        ),
        (
            "M1Carbine",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
                ("Burst", "2"),
                ("AreaFire", "yes"),
            ],
        ),
        (
            "SA",
            &[
                (
                    "Verses",
                    "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
                ),
                ("CellSpread", "0.3"),
                ("AffectsAllies", "no"),
            ],
        ),
        (
            "Controller",
            &[
                (
                    "Verses",
                    "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
                ),
                ("MindControl", "yes"),
                ("Temporal", "yes"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);
    let sa = rules.weapons.warhead("SA").expect("SA");
    assert!(!sa.affects_allies);
    assert_eq!(sa.spread_256, 76);
    let mc = rules.weapons.warhead("Controller").expect("Controller");
    assert!(mc.mind_control);
    assert!(mc.temporal);
    let flags = rules.weapons.flags("M1Carbine").expect("flags");
    assert!(flags.area_fire);
    assert_eq!(flags.burst, 2);
    // resolve_weapon still fills combat payload.
    let e1 = rules.get("E1").unwrap();
    let primary = e1.primary.as_ref().unwrap();
    assert_eq!(primary.damage, 25);
    assert_eq!(primary.ballistics.burst, 2);
    // Empty index builds cleanly.
    let _ = WeaponIndex::build(&super::super::SectionIndex::build(&Sections::new()));
}

#[test]
fn crew_occupy_weapon_swaps_on_elite() {
    assert_eq!(
        super::crew_occupy_weapon_name("OccupyGun", "", "M1", "", true).as_deref(),
        Some("M1")
    );
    assert_eq!(
        super::crew_occupy_weapon_name("OccupyGun", "EliteGun", "M1", "EliteM1", false).as_deref(),
        Some("OccupyGun")
    );
    assert_eq!(
        super::crew_occupy_weapon_name("OccupyGun", "EliteGun", "M1", "EliteM1", true).as_deref(),
        Some("EliteGun")
    );
    assert_eq!(
        super::crew_occupy_weapon_name("", "", "M1", "EliteM1", true).as_deref(),
        Some("EliteM1")
    );
    assert_eq!(
        super::crew_occupy_weapon_name("none", "", "M1", "", false).as_deref(),
        Some("M1")
    );
}

#[test]
fn elite_weapon_pair_and_fire_in_transport_resolve() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "E1")]),
        (
            "E1",
            &[
                ("Strength", "125"),
                ("Primary", "M1Carbine"),
                ("Secondary", "none"),
                ("ElitePrimary", "EliteCarbine"),
            ],
        ),
        (
            "M1Carbine",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "SA"),
                ("FireInTransport", "no"),
            ],
        ),
        (
            "EliteCarbine",
            &[
                ("Damage", "40"),
                ("Range", "6"),
                ("ROF", "15"),
                ("Warhead", "SA"),
            ],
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
    let e1 = rules.get("E1").unwrap();
    let ab = rules.abilities(e1.index).unwrap();
    let elite = ab.elite_primary_weapon.as_ref().unwrap();
    assert_eq!(elite.damage, 40);
    let pack = super::elite_weapon_pair(
        ab.elite_primary_weapon.as_ref(),
        ab.elite_secondary_weapon.as_ref(),
        e1.primary.as_ref(),
        e1.secondary.as_ref(),
    )
    .expect("elite pack");
    assert_eq!(pack.0.damage, 40);
    assert!(pack.1.is_none());
    let (fp, fs) =
        super::fire_in_transport_pair(&rules.weapons, &ab.primary_weapon, &ab.secondary_weapon);
    assert!(!fp);
    assert!(fs);
    let spec = super::weapon_to_spec(elite);
    assert_eq!(spec.damage, 40);
    assert_eq!(spec.range_256, 6 * 256);
}

#[test]
fn rad_beam_reads_weapon_slot_colors_not_unit_or_rad_level() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "Desolator"), ("1", "Chrono")]),
        ("Radiation", &[("RadColor", "17, 190, 224")]),
        ("AudioVisual", &[("ChronoBeamColor", "9, 8, 7")]),
        (
            "Desolator",
            &[
                ("Strength", "150"),
                ("Primary", "RadBeamGun"),
                ("Secondary", "PlainGun"),
            ],
        ),
        (
            "Chrono",
            &[
                ("Strength", "100"),
                ("Primary", "TemporalBeam"),
                ("Secondary", "CustomBeam"),
            ],
        ),
        (
            "RadBeamGun",
            &[
                ("Damage", "30"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "RadWH"),
                ("IsRadBeam", "yes"),
                // RadLevel absent — beam must still resolve.
            ],
        ),
        (
            "PlainGun",
            &[
                ("Damage", "10"),
                ("Range", "4"),
                ("ROF", "15"),
                ("Warhead", "RadWH"),
                ("RadLevel", "200"),
            ],
        ),
        (
            "TemporalBeam",
            &[
                ("Damage", "25"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "ChronoWH"),
                ("IsRadBeam", "yes"),
            ],
        ),
        (
            "CustomBeam",
            &[
                ("Damage", "15"),
                ("Range", "5"),
                ("ROF", "20"),
                ("Warhead", "RadWH"),
                ("IsRadBeam", "yes"),
            ],
        ),
        (
            "RadWH",
            &[
                (
                    "Verses",
                    "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
                ),
                ("CellSpread", "1"),
            ],
        ),
        (
            "ChronoWH",
            &[
                (
                    "Verses",
                    "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
                ),
                ("Temporal", "yes"),
            ],
        ),
    ]);
    // Override CustomBeam colour via a second Radiation parse path: rebuild with custom
    // RadColor only for the custom case by checking Temporal vs default separately.
    let rules = Rules::new(&ini);
    let flags_primary = rules.weapons.flags("RadBeamGun").expect("flags");
    assert!(flags_primary.is_rad_beam);
    let flags_plain = rules.weapons.flags("PlainGun").expect("plain");
    assert!(!flags_plain.is_rad_beam);

    let des = rules.get("Desolator").unwrap();
    let primary = des.primary.as_ref().unwrap();
    assert_eq!(primary.ballistics.beam, Some([17, 190, 224]));
    let secondary = des.secondary.as_ref().unwrap();
    assert_eq!(secondary.ballistics.beam, None);
    // PlainGun carries RadLevel site data but no beam.
    assert!(secondary.radiation.is_some());
    assert!(primary.radiation.is_none());

    let chrono = rules.get("Chrono").unwrap();
    let temporal = chrono.primary.as_ref().unwrap();
    assert_eq!(temporal.ballistics.beam, Some([9, 8, 7]));
    let custom = chrono.secondary.as_ref().unwrap();
    // Non-temporal IsRadBeam still uses Radiation.RadColor (shared section).
    assert_eq!(custom.ballistics.beam, Some([17, 190, 224]));
}

#[test]
fn rad_beam_falls_back_to_classic_defaults_when_colors_missing() {
    let ini = sections(&[
        ("InfantryTypes", &[("0", "A")]),
        (
            "A",
            &[
                ("Strength", "100"),
                ("Primary", "BeamA"),
                ("Secondary", "BeamB"),
            ],
        ),
        (
            "BeamA",
            &[
                ("Damage", "10"),
                ("Range", "3"),
                ("ROF", "10"),
                ("Warhead", "WH"),
                ("IsRadBeam", "yes"),
            ],
        ),
        (
            "BeamB",
            &[
                ("Damage", "10"),
                ("Range", "3"),
                ("ROF", "10"),
                ("Warhead", "TWH"),
                ("IsRadBeam", "yes"),
            ],
        ),
        (
            "WH",
            &[(
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
            )],
        ),
        (
            "TWH",
            &[
                (
                    "Verses",
                    "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
                ),
                ("Temporal", "yes"),
            ],
        ),
    ]);
    let rules = Rules::new(&ini);
    let unit = rules.get("A").unwrap();
    assert_eq!(
        unit.primary.as_ref().unwrap().ballistics.beam,
        Some(super::super::general::DEFAULT_RAD_COLOR)
    );
    assert_eq!(
        unit.secondary.as_ref().unwrap().ballistics.beam,
        Some([128, 200, 255])
    );
}

#[test]
fn rad_color_beam_and_ground_paths_agree_custom_and_illegal() {
    let custom = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "D")]),
        ("Radiation", &[("RadColor", "11, 22, 33")]),
        ("AudioVisual", &[("ChronoBeamColor", "9, 8, 7")]),
        (
            "D",
            &[
                ("Strength", "100"),
                ("Primary", "RadBeam"),
                ("Secondary", "ChronoBeam"),
            ],
        ),
        (
            "RadBeam",
            &[
                ("Damage", "10"),
                ("Range", "3"),
                ("ROF", "10"),
                ("Warhead", "RadWH"),
                ("IsRadBeam", "yes"),
            ],
        ),
        (
            "ChronoBeam",
            &[
                ("Damage", "10"),
                ("Range", "3"),
                ("ROF", "10"),
                ("Warhead", "ChronoWH"),
                ("IsRadBeam", "yes"),
            ],
        ),
        (
            "RadWH",
            &[(
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
            )],
        ),
        (
            "ChronoWH",
            &[
                (
                    "Verses",
                    "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
                ),
                ("Temporal", "yes"),
            ],
        ),
    ]));
    assert_eq!(custom.general.radiation.color, [11, 22, 33]);
    let d = custom.get("D").unwrap();
    assert_eq!(
        d.primary.as_ref().unwrap().ballistics.beam,
        Some([11, 22, 33])
    );
    // ChronoBeamColor remains independent of RadColor.
    assert_eq!(
        d.secondary.as_ref().unwrap().ballistics.beam,
        Some([9, 8, 7])
    );

    let illegal = Rules::new(&sections(&[
        ("InfantryTypes", &[("0", "E")]),
        ("Radiation", &[("RadColor", "nope")]),
        ("AudioVisual", &[("ChronoBeamColor", "1,2")]),
        (
            "E",
            &[
                ("Strength", "100"),
                ("Primary", "RadBeam"),
                ("Secondary", "ChronoBeam"),
            ],
        ),
        (
            "RadBeam",
            &[
                ("Damage", "10"),
                ("Range", "3"),
                ("ROF", "10"),
                ("Warhead", "RadWH"),
                ("IsRadBeam", "yes"),
            ],
        ),
        (
            "ChronoBeam",
            &[
                ("Damage", "10"),
                ("Range", "3"),
                ("ROF", "10"),
                ("Warhead", "ChronoWH"),
                ("IsRadBeam", "yes"),
            ],
        ),
        (
            "RadWH",
            &[(
                "Verses",
                "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
            )],
        ),
        (
            "ChronoWH",
            &[
                (
                    "Verses",
                    "100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%",
                ),
                ("Temporal", "yes"),
            ],
        ),
    ]));
    let expected = super::super::general::DEFAULT_RAD_COLOR;
    assert_eq!(illegal.general.radiation.color, expected);
    let e = illegal.get("E").unwrap();
    assert_eq!(e.primary.as_ref().unwrap().ballistics.beam, Some(expected));
    assert_eq!(
        e.secondary.as_ref().unwrap().ballistics.beam,
        Some(super::DEFAULT_CHRONO_BEAM)
    );
}

#[test]
fn promoted_projectiles_keep_each_socket_and_accept_zero_or_custom_offsets() {
    let weapon = [("Damage", "20"), ("Range", "5"), ("Burst", "2")];
    for (key, primary, secondary) in [
        (("Other", "0"), [150, 25, 100], [5, 7, 9]),
        (("ElitePrimaryFireFLH", "0,0,0"), [0; 3], [5, 7, 9]),
        (
            ("EliteSecondaryFireFLH", "10,-3,5"),
            [150, 25, 100],
            [10, -3, 5],
        ),
        (
            ("ElitePrimaryFireFLH", "invalid"),
            [150, 25, 100],
            [5, 7, 9],
        ),
    ] {
        let rows = sections(&[
            ("VehicleTypes", &[("0", "Shooter")]),
            (
                "Shooter",
                &[
                    ("Primary", "Gun"),
                    ("Secondary", "Gun"),
                    ("ElitePrimary", "Pair"),
                    ("PrimaryFireFLH", "150,25,100"),
                    ("SecondaryFireFLH", "5,7,9"),
                    ("TurretOffset", "-12"),
                    key,
                ],
            ),
            ("Gun", &weapon),
            ("Pair", &weapon),
        ]);
        let rules = Rules::new(&rows);
        let u = rules.get("Shooter").unwrap();
        let (_, _, a, b) = rules
            .abilities(u.index)
            .unwrap()
            .elite_weapon_pack(u.primary.as_ref(), u.secondary.as_ref())
            .unwrap();
        assert_eq!((a.mount.flh, b.mount.flh), (primary, secondary));
        assert_eq!((a.mount.pivot, b.mount.pivot), (-12, -12));
        assert_eq!(
            u.primary.as_ref().unwrap().ballistics.mount.flh,
            [150, 25, 100]
        );
    }
}

#[test]
fn fire_stream_resolves_the_child_warhead_image_and_timers() {
    let rows = sections(&[
        ("BuildingTypes", &[("0", "Tower")]),
        (
            "Tower",
            &[("Primary", "Torch"), ("Secondary", "Bullet"), ("ROT", "10")],
        ),
        (
            "Torch",
            &[
                ("UseFireParticles", "yes"),
                ("AttachedParticleSystem", "syst"),
                ("AmbientDamage", "4"),
                ("Damage", "0"),
                ("Range", "4.5"),
                ("Warhead", "Marker"),
            ],
        ),
        (
            "Bullet",
            &[("AttachedParticleSystem", "Syst"), ("Damage", "8")],
        ),
        (
            "Syst",
            &[
                ("HoldsWhat", "Ember"),
                ("Lifetime", "25"),
                ("SpawnFrames", "2"),
                ("BehavesLike", "Fire"),
            ],
        ),
        (
            "Ember",
            &[
                ("Image", "WIDE_PARTICLE_NAME_01"),
                ("BehavesLike", "fire"),
                ("Velocity", "28.0"),
                ("Deacc", "0.01"),
                ("MaxEC", "500"),
                ("MaxDC", "3"),
                ("Damage", "7"),
                ("Warhead", "Burn"),
                ("Normalized", "yes"),
                ("EndStateAI", "19"),
                ("FinalDamageState", "14"),
                ("DeleteOnStateLimit", "yes"),
                ("Translucent25State", "10"),
                ("Translucent50State", "15"),
            ],
        ),
        ("Marker", &[("Verses", "20%"), ("InfDeath", "1")]),
        (
            "Burn",
            &[
                ("Verses", "300%,80%"),
                ("InfDeath", "4"),
                ("CellSpread", ".5"),
                ("ProneDamage", "600%"),
            ],
        ),
    ]);
    let rules = Rules::new(&rows);
    let tower = rules.get("Tower").unwrap();
    assert_eq!((tower.turret, tower.body_turn), (None, Some(450)));
    let gun = tower.primary.as_ref().unwrap();
    assert!(gun.ballistics.particle_stream && gun.ballistics.uncertain_hit);
    assert_eq!(gun.damage, 4);
    assert_eq!(tower.secondary.as_ref().unwrap().ballistics.fire_profile, 0);
    assert_eq!(rules.weapons.fire.len(), 1);
    let profile = &rules.weapons.fire[gun.ballistics.fire_profile as usize - 1];
    assert_eq!(profile.image, "WIDE_PARTICLE_NAME_01");
    let p = profile.config;
    assert_eq!(
        (p.damage, p.lifetime, p.spawn_frames, p.max_ec, p.max_dc),
        (7, 25, 2, 500, 3)
    );
    assert_eq!((p.velocity_q16, p.deacc_q16), (28 << 16, 655));
    assert_eq!(
        (p.start_state, p.end_state, p.advance, p.final_damage_state),
        (0, 19, 4, 14)
    );
    assert!(p.normalized && p.delete_on_limit);
    assert_eq!((p.fade25, p.fade50), (10, 15));
    assert_eq!(p.effects.infantry_death, 4);
    assert_eq!(p.effects.prone_damage_1000, Some(6000));
    assert_eq!(&p.verses[..3], &[3000, 800, 1000]);
    assert_eq!(p.spread_256, 128);
}

#[test]
fn fire_stream_defaults_follow_each_child_and_invalid_links_are_inert() {
    let rows = sections(&[
        ("VehicleTypes", &[("0", "Vehicle")]),
        ("Vehicle", &[("Primary", "A"), ("Secondary", "B")]),
        (
            "A",
            &[
                ("UseFireParticles", "yes"),
                ("AttachedParticleSystem", "System"),
            ],
        ),
        (
            "B",
            &[
                ("UseFireParticles", "yes"),
                ("AttachedParticleSystem", "Missing"),
            ],
        ),
        ("System", &[("BehavesLike", "Fire"), ("HoldsWhat", "Ember")]),
        (
            "Ember",
            &[
                ("BehavesLike", "Fire"),
                ("EndStateAI", "12"),
                ("Damage", "9"),
            ],
        ),
    ]);
    let rules = Rules::new(&rows);
    let car = rules.get("Vehicle").unwrap();
    let profile =
        |gun: &super::Weapon| rules.weapons.fire[gun.ballistics.fire_profile as usize - 1].config;
    let cfg = profile(car.primary.as_ref().unwrap());
    assert_eq!(
        (cfg.lifetime, cfg.spawn_frames, cfg.max_ec, cfg.max_dc),
        (-1, 1, 1, 0)
    );
    assert_eq!(cfg.final_damage_state, 12);
    assert_eq!(
        cfg.damage, 0,
        "without a child warhead no receiver is called"
    );
    assert_eq!(profile(car.secondary.as_ref().unwrap()).max_ec, 0);
}

#[test]
fn primary_pixel_pivot_is_shared_while_dual_offset_rotates_each_socket() {
    for dual in [true, false] {
        let rows = sections(&[
            ("BuildingTypes", &[("0", "Fixed")]),
            (
                "Fixed",
                &[
                    ("Primary", "Torch"),
                    ("Secondary", "Gun"),
                    ("PrimaryFirePixelOffset", "0,10"),
                    ("PrimaryFireDualOffset", if dual { "yes" } else { "no" }),
                    ("PrimaryFireFLH", "90,0,40"),
                    ("SecondaryFireFLH", "30,5,20"),
                    ("SecondaryFirePixelOffset", "7,-18"),
                    ("TurretAnimX", "12"),
                    ("TurretAnimY", "6"),
                ],
            ),
            ("Torch", &[("Damage", "2")]),
            ("Gun", &[("Damage", "3")]),
        ]);
        let rules = Rules::new(&rows);
        let fixed = rules.get("Fixed").unwrap();
        let first = fixed.primary.as_ref().unwrap().ballistics.mount;
        let second = fixed.secondary.as_ref().unwrap().ballistics.mount;
        assert_eq!(first.turret_xy, [0, 10]);
        assert_eq!(second.turret_xy, [0, 10]);
        if dual {
            assert_eq!(first.offset(270 * 32, 0), [47, -43, 40]);
            assert_eq!(second.flh, [30, 5, 20]);
        } else {
            assert_eq!(first.offset(0, 0), [-43, -43, 0]);
            assert_eq!(first.offset(0, 0), second.offset(270 * 32, 0));
        }
    }
}
