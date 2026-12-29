use super::super::{Rules, Sections};
use super::{General, PrereqCategory, VeteranRate, hover_duration_ticks};

#[test]
fn general_animation_slots_follow_encoded_size_not_object_count() {
    use super::super::general_animations;
    let raw = "Fragment,".repeat(14) + "Dust,Spare";
    for key in [
        "MetallicDebris",
        "BridgeExplosions",
        "WeatherConClouds",
        "WeatherConBolts",
    ] {
        let ids: Vec<_> = general_animations(key, &raw).collect();
        assert_eq!(ids.len(), 15);
        assert_eq!(ids.last(), Some(&"D"));
    }
    assert_eq!(
        general_animations("WeatherConClouds", &"A,".repeat(50)).count(),
        50
    );
    assert_eq!(general_animations("Other", &raw).last(), Some("Spare"));
    let utf = "A,".repeat(63) + "云";
    assert_eq!(general_animations("WeatherConBolts", &utf).count(), 63);
}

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
fn aircraft_release_sight_has_a_default_and_accepts_explicit_zero() {
    assert_eq!(General::default().attacking_aircraft_sight_range, 5);
    for (raw, expected) in [("2", 2), ("0", 0), ("invalid", 5), ("-1", 0)] {
        let rules = Rules::new(&sections(&[(
            "General",
            &[("AttackingAircraftSightRange", raw)],
        )]));
        assert_eq!(rules.general.attacking_aircraft_sight_range, expected);
    }
}

#[test]
fn capture_conditions_are_ordered_and_use_the_authoritative_roll() {
    let rules = Rules::new(&sections(&[(
        "General",
        &[
            ("AICaptureLowMoneyMark", "2000"),
            ("AICaptureWoundedMark", ".25"),
            ("AICaptureLowMoney", "0,100"),
            ("AICaptureLowPower", "0,0,100"),
            ("AICaptureWounded", "0,0,0,100"),
            ("AICaptureNormal", "15,40,20,5,10"),
        ],
    )]));
    let p = &rules.general.capture_policy;
    assert_eq!(p.decide(1999, false, 1, 400, 100, 0), Some(2));
    assert_eq!(p.decide(2000, false, 1, 400, 100, 0), Some(3));
    assert_eq!(p.decide(2000, true, 99, 400, 100, 0), Some(4));
    for (roll, action) in [(1, 1), (15, 1), (16, 2), (55, 2), (56, 3), (76, 4), (90, 5)] {
        assert_eq!(p.decide(2000, true, 100, 400, roll, 0), Some(action));
    }
    assert_eq!(p.decide(2000, true, 100, 400, 1, 4), Some(4));
    assert_eq!(p.decide(2000, true, 100, 400, 91, 4), None);
}

#[test]
fn skirmish_ai_preserves_sparse_difficulty_rows_and_signed_weights() {
    let rules = Rules::new(&sections(&[
        (
            "gEnErAl",
            &[
                ("TeamDelays", "10,20,30"),
                ("teamdelays", "12.8, ,0"),
                ("AIHateDelays", "8,invalid,91,222"),
                ("MinimumAIDefensiveTeams", "0,1"),
                ("MaximumAIDefensiveTeams", "5,6,7"),
                ("TotalAITeamCap", "16,12,0"),
                ("UseMinDefenseRule", "off"),
                ("FillEarliestTeamProbability", "35%,120,0"),
                ("AITriggerSuccessWeightDelta", "13"),
                ("AITriggerFailureWeightDelta", "-31"),
                ("AITriggerTrackRecordCoefficient", "2"),
                ("AINearestEnemy", "yes"),
                ("ThreatPerOccupant", "15"),
                ("BaseDefenseDelay", ".06"),
                ("AIAlternateProductionCreditCutoff", "333"),
            ],
        ),
        (
            "AI",
            &[
                ("CreditReserve", "34"),
                ("ComputerBaseDefenseResponse", "6"),
            ],
        ),
        (
            "IQ",
            &[("Harvester", "1"), ("RepairSell", "2"), ("Production", "4")],
        ),
    ]));
    let ai = &rules.general.skirmish_ai;
    assert_eq!(ai.team_delays, [Some(12), None, Some(0)]);
    assert_eq!(ai.hate_delays, [Some(8), None, Some(91)]);
    assert_eq!(ai.min_defense, [Some(0), Some(1), None]);
    assert_eq!(ai.max_defense, [Some(5), Some(6), Some(7)]);
    assert_eq!(ai.total_cap, [Some(16), Some(12), Some(0)]);
    assert_eq!(ai.use_min_defense, Some(false));
    assert_eq!(ai.fill_earliest, [Some(35), Some(100), Some(0)]);
    assert_eq!(ai.success_delta, Some(13));
    assert_eq!(ai.failure_delta, Some(-31));
    assert_eq!(ai.track_coefficient, Some(2));
    assert_eq!(ai.nearest_enemy, Some(true));
    assert_eq!(ai.credit_cutoff, Some(333));
    assert_eq!(ai.credit_reserve, Some(34));
    assert_eq!(ai.defense_response, Some(6));
    assert_eq!(ai.defense_delay, Some(53));
    assert_eq!(ai.threat_per_occupant, Some(15));
    assert_eq!(ai.iq_harvester, Some(1));
    assert_eq!(ai.iq_repair_sell, Some(2));
    assert_eq!(ai.iq_production, Some(4));
    assert_eq!(
        Rules::new(&Sections::new()).general.skirmish_ai,
        Default::default()
    );
}

#[test]
fn veteran_rates_keep_decimal_boundaries_and_truncate_the_final_result() {
    let rates = |sight: &str| {
        Rules::new(&sections(&[(
            "General",
            &[
                ("VeteranRatio", "1.5"),
                ("VeteranCombat", "110%"),
                ("VeteranSpeed", "1.2"),
                ("VeteranSight", sight),
                ("VeteranROF", ".6"),
                ("VeteranArmor", "1.5"),
            ],
        )]))
        .general
        .veteran
        .effects
    };
    let r = rates("0");
    assert_eq!(r.ratio.parts(), 1_500_000_000);
    assert_eq!(r.rof.apply_u16(50), 30);
    assert_eq!(r.rof.apply_u16(51), 30);
    assert_eq!(r.combat.apply(50), 55);
    assert_eq!(r.combat.apply(-51), -56);
    assert_eq!(r.speed.apply_u16(15), 18);
    assert_eq!(r.sight.apply_u16(11), 11);
    assert_eq!(r.armor.absorb(100), 66);
    assert_eq!(r.armor.absorb(1), 1);
    assert_eq!(r.armor.absorb(0), 0);
    assert_eq!(rates(".5").sight.apply_u16(11), 5);
    assert_eq!(rates("-0.5").sight.apply_u16(11), 0);
}

#[test]
fn general_defaults_and_custom_knobs() {
    let empty = General::new(&super::super::SectionIndex::build(&Sections::new()));
    assert_eq!(empty.queue_capacity, 30);
    assert_eq!(empty.harvester_too_far, 5);
    assert_eq!(empty.repair.self_heal_infantry_frames, 1000);
    assert_eq!(empty.repair.repair_ticks, 14);
    assert_eq!(empty.repair.repair_step, 5);
    assert_eq!(empty.repair.repair_percent_1000, 250);
    assert_eq!(empty.veteran.effects.cap, 2);
    assert_eq!(empty.combat.occupy_weapon_range_cells, 5);
    assert_eq!(empty.engineer.capture_level_1000, 250);
    assert_eq!(empty.slave_miner.short_scan, 5);
    assert_eq!(
        empty.multiplayer_aicm,
        [0, 0, 0],
        "missing MultiplayerAICM must not invent a fixed subsidy"
    );

    let rules = Rules::new(&sections(&[
        (
            "General",
            &[
                ("MaximumQueuedObjects", "4"),
                ("HarvesterTooFarDistance", "12"),
                ("RefundPercent", "50%"),
                ("SelfHealInfantryFrames", "200"),
                ("SelfHealInfantryAmount", "3"),
                ("RepairRate", ".030"),
                ("URepairRate", ".125"),
                ("IRepairRate", ".25"),
                ("PrerequisitePower", "GAPOWR,NAPOWR"),
                ("EngineerCaptureLevel", "0.5"),
                ("PurifierBonus", "0.3"),
                ("VeteranRatio", "2"),
                ("CloakingStages", "5"),
                ("AllyParaDropInf", "E1,E2"),
                ("AllyParaDropNum", "5,3"),
                ("ParadropPlane", "CPLANE"),
                ("PrismType", "ATESLA"),
                ("PrismSupportModifier", "1.5"),
                ("AlliedCrew", "E1"),
                ("LightningDamage", "250"),
                ("LightningWarhead", "AP"),
                ("HoverHeight", "0.5"),
                ("MyEffectivenessCoefficientDefault", "1"),
                ("RadarEventSuppressionDistances", "8,8,8"),
                ("FlashFrameTime", "7"),
                ("MultiplayerAICM", "400,0,0"),
            ],
        ),
        (
            "CombatDamage",
            &[
                ("OccupyWeaponRange", "7"),
                ("BunkerDamageMultiplier", "1.5"),
                ("IvanDamage", "100"),
            ],
        ),
    ]));
    let g = &rules.general;
    assert_eq!(g.queue_capacity, 5);
    assert_eq!(g.harvester_too_far, 12);
    assert_eq!(g.refund_percent_1000, 500);
    assert_eq!(
        g.multiplayer_aicm,
        [400, 0, 0],
        "explicit MultiplayerAICM hard/medium/easy percents"
    );
    assert_eq!(g.repair.self_heal_infantry_frames, 200);
    assert_eq!(g.repair.self_heal_infantry_amount, 3);
    assert_eq!(g.repair.repair_ticks, 26);
    assert_eq!(g.repair.u_repair_ticks, 112);
    assert_eq!(g.repair.i_repair_ticks, 225);
    assert_eq!(g.prereq_list(PrereqCategory::Power), &["GAPOWR", "NAPOWR"]);
    assert_eq!(g.engineer.capture_level_1000, 500);
    assert_eq!(g.purifier_bonus_1000, 300);
    assert_eq!(g.veteran.effects.ratio.parts(), 2 * VeteranRate::SCALE);
    assert_eq!(g.cloaking_stages, 5);
    assert_eq!(g.combat.occupy_weapon_range_cells, 7);
    assert_eq!(g.combat.bunker_damage_1000, 1500);
    assert_eq!(g.combat.ivan_damage, 100);
    assert_eq!(g.paradrop.plane, "CPLANE");
    assert_eq!(g.paradrop.ally.len(), 2);
    assert_eq!(g.paradrop.ally[0].infantry, "E1");
    assert_eq!(g.paradrop.ally[0].count, 5);
    assert_eq!(g.prism.type_id, "ATESLA");
    assert_eq!(g.prism.support_modifier_1000, 1500);
    assert_eq!(g.crew.allied_crew, "E1");
    assert_eq!(g.lightning.damage, 250);
    assert_eq!(g.lightning.warhead, "AP");
    assert_eq!(g.hover.height_q16, (1 << 16) / 2);
    assert_eq!(g.threat.my_effectiveness_q16, 1 << 16);
    assert_eq!(g.radar.suppression_distances, [8, 8, 8]);
    assert_eq!(g.radar.flash_frame_time, 7);
    // Flat Rules mirrors stay aligned.
    assert_eq!(rules.queue_capacity, g.queue_capacity);
    assert_eq!(rules.harvester_too_far, g.harvester_too_far);
}

#[test]
fn hover_duration_keeps_subtick_precision_across_minute_conversion() {
    let rules = Rules::new(&sections(&[("General", &[("HoverBob", ".04")])]));
    let duration = rules.general.hover.bob_ticks_q32;
    assert_eq!(duration >> 32, 35);
    assert_eq!(duration, 36 * (1_u64 << 32) - 3456);
    assert_eq!(hover_duration_ticks("4%"), 36 << 32);
    assert_eq!(hover_duration_ticks(".025"), hover_duration_ticks("0.0250"));
    for invalid in ["", "NaN", "inf", "-3"] {
        assert_eq!(hover_duration_ticks(invalid), 0);
    }
}

#[test]
fn multiplayer_aicm_short_list_zero_fills() {
    let rules = Rules::new(&sections(&[("General", &[("MultiplayerAICM", "25")])]));
    assert_eq!(rules.general.multiplayer_aicm, [25, 0, 0]);
}

#[test]
fn radiation_globals_preserve_fractional_level_factor() {
    let rules = Rules::new(&sections(&[(
        "Radiation",
        &[
            ("RadLevelFactor", "0.2"),
            ("RadLightFactor", "0.5"),
            ("RadTintFactor", "1.5"),
            ("RadColor", "17, 190, 224"),
            ("RadDurationMultiple", "3"),
            ("RadApplicationDelay", "12"),
            ("RadSiteWarhead", "RadSite"),
        ],
    )]));
    let g = &rules.general.radiation;
    assert_eq!(g.color, [17, 190, 224]);
    assert_eq!(g.level_factor_1000, 200);
    assert_eq!(g.light_factor_1000, 500);
    assert_eq!(g.tint_factor_1000, 1500);
    assert_eq!(g.duration_multiple, 3);
    assert_eq!(g.application_delay, 12);
    assert_eq!(g.site_warhead, "RadSite");
    let sim = g.to_rules();
    assert_eq!(sim.level_factor, 200);
    assert_eq!(rules.radiation.level_factor, 200);
}

#[test]
fn rad_color_entry_custom_and_illegal_match_ground_defaults() {
    assert_eq!(super::parse_rad_color("17, 190, 224"), [17, 190, 224]);
    assert_eq!(super::parse_rad_color(""), super::DEFAULT_RAD_COLOR);
    assert_eq!(super::parse_rad_color("1,2"), super::DEFAULT_RAD_COLOR);
    assert_eq!(super::parse_rad_color("1,2,3,4"), super::DEFAULT_RAD_COLOR);
    assert_eq!(super::parse_rad_color("x,y,z"), super::DEFAULT_RAD_COLOR);
    // Ground path: illegal RadColor keeps classic green.
    let bad = Rules::new(&sections(&[("Radiation", &[("RadColor", "256,0,0")])]));
    assert_eq!(bad.general.radiation.color, super::DEFAULT_RAD_COLOR);
    let custom = Rules::new(&sections(&[("Radiation", &[("RadColor", "40, 50, 60")])]));
    assert_eq!(custom.general.radiation.color, [40, 50, 60]);
}

#[test]
fn slave_scan_overrides_preserve_missing_values_and_long_guard_intervals() {
    let empty = Rules::new(&sections(&[])).general.slave_miner;
    assert_eq!(
        (empty.short_scan, empty.slave_scan, empty.long_scan),
        (5, 16, 80)
    );
    assert_eq!(empty.kick_frame_delay, i32::MAX as u32);
    let custom = Rules::new(&sections(&[(
        "General",
        &[
            ("SlaveMinerShortScan", "-1"),
            ("SlaveMinerSlaveScan", "14"),
            ("SlaveMinerLongScan", "48.75"),
            ("SlaveMinerKickFrameDelay", "90000"),
        ],
    )]))
    .general
    .slave_miner;
    assert_eq!(
        (custom.short_scan, custom.slave_scan, custom.long_scan),
        (5, 14, 48)
    );
    assert_eq!(custom.kick_frame_delay, 90000);
    assert_eq!(custom.scan_correction, 3);
}

#[test]
fn mineral_search_radii_are_independent_of_slave_miner_rules() {
    let rules = Rules::new(&sections(&[]));
    let empty = &rules.general.mineral;
    assert_eq!((empty.short_scan, empty.long_scan), (6, 32));
    let custom = Rules::new(&sections(&[(
        "General",
        &[
            ("TiberiumShortScan", "0"),
            ("TiberiumLongScan", "48"),
            ("SlaveMinerLongScan", "7"),
        ],
    )]));
    let m = &custom.general.mineral;
    assert_eq!((m.short_scan, m.long_scan), (0, 48));
    assert_eq!(custom.general.slave_miner.long_scan, 7);
}

#[test]
fn harvester_stage_clocks_are_independent_of_mission_rates() {
    let read = |g: &General| {
        [
            g.harvest_ticks,
            g.enter_ticks,
            g.unload_ticks,
            g.harvester_load_rate,
            g.harvester_dump_ticks,
        ]
    };
    assert_eq!(
        read(&Rules::new(&sections(&[])).general),
        [14, 14, 14, 2, 15]
    );
    let rules = Rules::new(&sections(&[
        ("Harvest", &[("Rate", ".030")]),
        ("Enter", &[("Rate", ".040")]),
        ("Unload", &[("Rate", ".001")]),
        (
            "General",
            &[("HarvesterLoadRate", "3"), ("HarvesterDumpRate", ".03001")],
        ),
    ]));
    assert_eq!(read(&rules.general), [26, 35, 0, 3, 28]);
}

#[test]
fn mission_rates_are_independent() {
    let rules = Rules::new(&sections(&[
        ("Guard", &[("Rate", ".050")]),
        ("Hunt", &[("Rate", ".030")]),
        ("Move", &[("Rate", ".040")]),
        ("Attack", &[("Rate", ".016")]),
        ("Sabotage", &[("Rate", ".050")]),
        ("Capture", &[("Rate", ".030")]),
        ("Enter", &[("Rate", ".001")]),
    ]));
    assert_eq!(rules.general.attack_ticks, 14);
    assert_eq!(rules.general.sabotage_ticks, 45);
    assert_eq!(rules.general.capture_ticks, 26);
    assert_eq!(rules.general.enter_ticks, 0);
    assert_eq!(rules.general.move_ticks, 35);
    assert_eq!(rules.general.hunt_ticks, 26);
    assert_eq!(rules.general.guard_ground_ticks, 45);
}

#[test]
fn approach_reset_is_an_integer_multiplier() {
    for (raw, expected) in [("1.5", 1), ("2.75", 2), ("0", 0), ("invalid", 1)] {
        let rules = Rules::new(&sections(&[(
            "General",
            &[("ApproachTargetResetMultiplier", raw)],
        )]));
        assert_eq!(rules.general.approach_reset_multiplier, expected);
    }
}

#[test]
fn hunt_period_is_independent_of_guard_and_allows_subtick_values() {
    for (value, ticks) in [(".016", 14), (".030", 26), (".001", 0)] {
        let rules = Rules::new(&sections(&[
            ("Guard", &[("Rate", ".050")]),
            ("Hunt", &[("Rate", value)]),
        ]));
        assert_eq!(rules.general.hunt_ticks, ticks);
    }
}

#[test]
fn savour_delay_uses_minutes_and_allows_immediate_results() {
    for (value, ticks) in [("0", 0), (".1", 90), ("10%", 90), (".015", 13), ("bad", 27)] {
        let rules = Rules::new(&sections(&[("AudioVisual", &[("SavourDelay", value)])]));
        assert_eq!(rules.general.audio_visual.savour_ticks, ticks);
    }
}

#[test]
fn idle_period_preserves_subticks_and_explicit_zero() {
    for (value, period) in [("0", 0), (".015", 27 << 15), ("bad", 135 << 16)] {
        let rules = Rules::new(&sections(&[(
            "AudioVisual",
            &[("IdleActionFrequency", value)],
        )]));
        assert_eq!(rules.general.audio_visual.idle_period_q16, period);
    }
}

#[test]
fn mutation_mineral_and_audio_visual_globals() {
    let rules = Rules::new(&sections(&[
        (
            "General",
            &[
                ("AnimToInfantry", "BRUTE,YBRUTE"),
                ("MutateExplosion", "yes"),
                ("MutationDuration", "30"),
                ("GrowthRate", "5"),
                ("TiberiumGrows", "no"),
                ("TiberiumSpreads", "yes"),
            ],
        ),
        (
            "AudioVisual",
            &[
                ("AllyReveal", "yes"),
                ("AmbientChangeRate", "0.2"),
                ("AmbientChangeStep", "0.5"),
            ],
        ),
        ("Riparius", &[("Growth", "2200"), ("Value", "25")]),
    ]));
    let g = &rules.general;
    assert_eq!(g.mutation.brute, "BRUTE");
    assert_eq!(g.mutation.anim_to_infantry, ["BRUTE", "YBRUTE"]);
    assert!(g.mutation.mutate_explosion);
    assert_eq!(g.mutation.duration_ticks, 30);
    assert_eq!(rules.mutation_duration(), 30);
    assert_eq!(rules.mutation_infantry(), "BRUTE");
    assert!(!g.mineral.tiberium_grows);
    assert!(g.mineral.tiberium_spreads);
    assert_eq!(g.mineral.pulse_ticks, 2200);
    assert_eq!(rules.mineral_growth_interval(), 2200);
    assert!(g.audio_visual.ally_reveal);
    assert!(rules.intel_share());
    assert_eq!(g.audio_visual.ambient_change_rate_1000, 200);
    assert_eq!(g.audio_visual.ambient_change_step_1000, 500);
    assert_eq!(rules.ambient_change(), (200, 500));
}

#[test]
fn crew_escape_accepts_percent_or_fraction_and_clamps_to_probability() {
    for (value, expected) in [
        ("50%", 500),
        (".375", 375),
        ("-4%", 0),
        ("125%", 1000),
        ("bad", 0),
    ] {
        let rules = Rules::new(&sections(&[("General", &[("CrewEscape", value)])]));
        assert_eq!(rules.general.crew.crew_escape, expected, "{value}");
    }
}

#[test]
fn vehicle_column_delays_keep_independent_time_units() {
    let rules = Rules::new(&Sections::new());
    assert_eq!(
        (rules.general.path_delay, rules.general.blockage_path_delay),
        (14, 60)
    );
    for (minutes, steps, delay) in [(".01", 8, 0), ("1%", 9, 0), (".1", 90, 120), ("0", 0, 17)] {
        let delay_text = delay.to_string();
        let rules = Rules::new(&sections(&[(
            "AI",
            &[("PathDelay", minutes), ("BlockagePathDelay", &delay_text)],
        )]));
        assert_eq!(
            (rules.general.path_delay, rules.general.blockage_path_delay),
            (steps, delay)
        );
    }
}

#[test]
fn bridge_and_body_animations_use_the_profile_section() {
    let map = sections(&[
        (
            "AudioVisual",
            &[("BridgeExplosions", "One, Two"), ("DeadBodies", "A,A")],
        ),
        (
            "General",
            &[("BridgeExplosions", "Three"), ("DeadBodies", "B")],
        ),
    ]);
    let classic = Rules::for_session(&map, true, true).general;
    assert_eq!(classic.bridge_explosions, ["One", "Two"]);
    assert_eq!(classic.dead_bodies, ["A", "A"]);
    let expansion = Rules::for_session(&map, true, false).general;
    assert_eq!(expansion.bridge_explosions, ["Three"]);
    assert_eq!(expansion.dead_bodies, ["B"]);
}
