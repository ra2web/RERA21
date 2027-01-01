use super::*;
use crate::battle::{
    AbilityGlobals, KIND_BASE, KIND_INFANTRY, KIND_TANK, PowerupKind, SIDE_ENEMY, SIDE_PLAYER,
    Unit, UnitAbilityBind, UnitSpec, VeteranLevel, VeteranRate, ability_bits, default_hp,
};
use alloc::vec;
use alloc::vec::Vec;

fn u(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
    Unit {
        id,
        side,
        x,
        y,
        hp: default_hp(kind),
        kind,
    }
}

fn open_map(w: i32, h: i32) -> Vec<bool> {
    vec![false; (w * h) as usize]
}

#[test]
fn fractional_spread_is_not_rounded_up_to_an_extra_ring() {
    let mut rad = Radiation::default();
    rad.rules.level_delay = 90;
    assert!(rad.create_site(10, 10, 500, 640, None));
    assert_eq!(rad.level_at(11, 10), 300);
    assert_eq!(rad.level_at(12, 10), 100);
    assert_eq!(rad.level_at(12, 11), 53);
    assert_eq!(rad.level_at(12, 12), 0);
    rad.advance(90, None);
    assert_eq!(rad.level_at(12, 10), 80);
}

#[test]
fn detonation_sites_sample_global_frames_and_use_the_impact_cell() {
    for (birth, center, level, spread, dose) in [
        (56, (54, 68), 100, 8, [1, 1, 1]),
        (54, (55, 69), 500, 10, [5, 6, 5]),
    ] {
        let mut b = Battle::new(
            64,
            80,
            vec![
                u(1, SIDE_PLAYER, KIND_TANK, 50, 68),
                u(2, SIDE_PLAYER, KIND_TANK, 54, 72),
                u(3, SIDE_ENEMY, KIND_TANK, 57, 65),
            ],
            open_map(64, 80),
        );
        b.set_radiation_rules(RadiationRules {
            level_delay: 90,
            application_delay: 16,
            level_factor: 200,
            ..RadiationRules::default()
        });
        b.set_rad_site_warhead([100; 11], true, false);
        b.tick_radiation(birth);
        let radius = crate::combat::rad_site_radius_256(spread * 256);
        assert!(b.create_rad_site_256(center.0, center.1, level, radius));
        for step in birth + 1..=113 {
            b.tick_radiation(step);
            for (unit, amount) in b.units.iter().zip(dose) {
                assert_eq!(
                    default_hp(KIND_TANK) - unit.hp,
                    amount * ((step - 49) / 16) as i32,
                    "step {step}"
                );
            }
        }
    }
}

#[test]
fn radial_gradient_and_independent_lights_fade_then_refresh_on_impact() {
    let mut rad = Radiation::default();
    rad.rules.level_delay = 90;
    rad.rules.light_delay = 15;
    rad.rules.light_factor = 100;
    assert!(rad.create_site(66, 66, 500, 10 * 256, None));
    assert_eq!(rad.level_at(66, 66), 500);
    assert_eq!(rad.level_at(69, 70), 250);
    assert_eq!(rad.level_at(67, 67), 429);
    assert_eq!(rad.level_at(74, 74), 0);
    assert_eq!(rad.level_at(76, 66), 0);
    let revision = rad.revision;
    let site = rad.sites[0];
    assert_eq!(site.light_intensity(14, rad.rules), 50);
    assert_eq!(site.light_intensity(15, rad.rules), 49);
    assert_eq!(site.light_remaining(29, rad.rules), 485);
    rad.advance(89, None);
    assert_eq!(rad.revision, revision);
    rad.advance(90, None);
    assert_eq!(rad.level_at(69, 70), 200);
    assert_ne!(rad.revision, revision);
    assert!(rad.create_site(66, 66, 200, 2 * 256, None));
    assert_eq!(rad.level_at(66, 66), 610);
    assert_eq!(rad.level_at(69, 70), 305);
    assert_eq!(rad.sites.len(), 1);
    assert_eq!(rad.sites[0].created_at, 90);
    rad.advance(700, None);
    assert!(rad.levels.is_empty());
    assert!(rad.sites.is_empty());
}

#[test]
fn overlapping_sites_store_the_sum_and_apply_the_rules_limit_only_to_damage() {
    let mut b = Battle::new(4, 1, vec![], open_map(4, 1));
    b.set_radiation_rules(RadiationRules {
        level_max: 1500,
        level_factor: 1000,
        ..RadiationRules::default()
    });
    assert!(b.create_rad_site(1, 0, 1200, 2));
    assert!(b.create_rad_site(2, 0, 1200, 2));
    let level = b.rad_level_at(1, 0);
    assert_eq!(level, 1800);
    assert_eq!(b.field.radiation.cell_damage(level), 1500);
}

#[test]
fn level_factor_milliscale_applies_fractional_damage() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
        ],
        open_map(6, 4),
    );
    b.set_radiation_rules(RadiationRules {
        application_delay: 0,
        level_factor: 200, // 0.2
        level_max: 500,
        level_delay: 90,
        duration_multiple: 1,
        ..RadiationRules::default()
    });
    assert!(b.create_rad_site(2, 2, 100, 1));
    assert!(b.radiation_active());
    assert_eq!(b.field.radiation.cell_damage(100), 20);
    assert_eq!(b.field.radiation.cell_damage(3), 0, "floor(3*0.2)=0");
    assert_eq!(b.field.radiation.cell_damage(5), 1);

    b.tick_field();
    let hp = b.units[b.index_of(2).unwrap()].hp;
    assert!(hp < default_hp(KIND_INFANTRY));
    assert_eq!(default_hp(KIND_INFANTRY) - hp, 20);
    assert!(b.radiation_active());
}

#[test]
fn application_delay_zero_repeats_dose_each_tick() {
    let mut b = Battle::new(
        4,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
        ],
        open_map(4, 4),
    );
    assert!(b.winner().is_none());
    b.set_radiation_rules(RadiationRules {
        application_delay: 0,
        level_factor: 200,
        level_max: 500,
        level_delay: 90,
        ..RadiationRules::default()
    });
    assert!(b.create_rad_site(1, 1, 100, 1));
    b.tick_field(); // first dose
    let after_one = b.units[b.index_of(1).unwrap()].hp;
    assert_eq!(default_hp(KIND_INFANTRY) - after_one, 20);
    b.tick_field(); // second dose
    let after_two = b.units[b.index_of(1).unwrap()].hp;
    assert_eq!(
        after_one - after_two,
        20,
        "delay 0 reapplies full milliscale dose every tick"
    );
}

#[test]
fn radiation_records_only_lethal_infantry_doses_before_culling() {
    use crate::battle::CombatVisualKind;
    let mut b = Battle::new(
        6,
        6,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 1),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
        ],
        open_map(6, 6),
    );
    b.set_site_death(7);
    b.set_radiation_rules(RadiationRules {
        application_delay: 1,
        level_factor: 1000,
        level_max: 500,
        ..RadiationRules::default()
    });
    assert!(b.field_set_rad_immune(2, true));
    assert!(b.create_rad_site(1, 1, 500, 3));
    assert!(b.combat_visuals().is_empty());
    let position = b.surface_position(1).unwrap().0;
    b.tick_field();
    let events = b.combat_visuals();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].kind,
        CombatVisualKind::InfantryDeath {
            code: 7,
            position,
            house: None
        }
    );
    assert_eq!((events[0].target, events[0].x, events[0].y), (1, 1, 1));
    assert!(b.units[b.index_of(2).unwrap()].hp > 0);
    b.tick_field();
    assert_eq!(b.combat_visuals().len(), 1);
}

#[test]
fn damage_samples_the_global_frame_after_local_decay() {
    let mut b = Battle::new(
        4,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
        ],
        open_map(4, 4),
    );
    b.set_radiation_rules(RadiationRules {
        application_delay: 3,
        level_delay: 3,
        duration_multiple: 1,
        level_factor: 1000,
        level_max: 500,
        ..RadiationRules::default()
    });
    assert!(b.create_rad_site(1, 1, 30, 1));
    let start = default_hp(KIND_INFANTRY);
    b.tick_field();
    assert_eq!(b.units[b.index_of(1).unwrap()].hp, start - 30);
    assert_eq!(b.rad_site_level_at(1, 1), 30);
    b.tick_field();
    b.tick_field();
    assert_eq!(b.units[b.index_of(1).unwrap()].hp, start - 30);
    assert_eq!(b.rad_site_level_at(1, 1), 27);
    b.tick_field();
    assert_eq!(b.units[b.index_of(1).unwrap()].hp, start - 30 - 27);
}

#[test]
fn damage_periods_repeat_across_multiple_rounds() {
    let mut b = Battle::new(
        4,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
        ],
        open_map(4, 4),
    );
    b.set_radiation_rules(RadiationRules {
        application_delay: 2,
        level_delay: 90,
        duration_multiple: 1,
        level_factor: 1000,
        level_max: 500,
        ..RadiationRules::default()
    });
    assert!(b.create_rad_site(1, 1, 10, 1));
    let mut hp = default_hp(KIND_INFANTRY);
    let mut doses = 0u32;
    for t in 0..9 {
        b.tick_field();
        let now = b.units[b.index_of(1).unwrap()].hp;
        if now < hp {
            assert_eq!(hp - now, 10);
            doses += 1;
            assert!(t % 2 == 0, "dose on unexpected tick {t}");
            hp = now;
        }
    }
    assert_eq!(doses, 5);
}

#[test]
fn dense_coverage_past_soft_reserves_keeps_superposition_after_decay() {
    let mut rad = Radiation::default();
    rad.rules.level_delay = 10;
    // More than SITE_RESERVE epicenters must all stick (no hard 512 reject).
    let n = SITE_RESERVE + 64;
    for i in 0..n {
        let x = (i as i32) * 3;
        let y = 0;
        assert!(
            rad.create_site(x, y, 40, 256, None),
            "site {i} must not be rejected past the soft reserve"
        );
    }
    assert_eq!(rad.site_count(), n);
    let last_x = ((n - 1) as i32) * 3;
    assert_eq!(rad.level_at(last_x, 0), 40);

    // Wide disk densifies past LEVEL_RESERVE without dropping the rim.
    assert!(rad.create_site(0, 200, 100, 55 * 256, None));
    assert!(
        rad.levels.len() > LEVEL_RESERVE,
        "densified rows must grow past the soft level reserve"
    );
    assert_eq!(rad.level_at(0, 200), 100);
    // Rim cell at distance 54 (< 55) must remain after the soft-cap crossing.
    assert!(rad.level_at(54, 200) > 0, "rim must not be truncated");

    // Overlapping reinforce: delta merge, then decay rebuild keeps stacked disks.
    assert!(rad.create_site(0, 8, 80, 2 * 256, None));
    assert!(rad.create_site(2, 8, 80, 2 * 256, None));
    let mid = rad.level_at(1, 8);
    assert!(mid > 40, "shared cell must stack both disks");
    rad.advance(10, None);
    // Remaining epicenters 70/70 with r=2 → cell (1,8) = 35+35.
    assert_eq!(rad.level_at(1, 8), 70);
    assert_eq!(
        rad.level_at(last_x, 0),
        30,
        "far site fades by the same amount"
    );
    assert_eq!(
        rad.level_at(0, 200),
        90,
        "wide site survives rebuild past the soft reserve"
    );
}

#[test]
fn rad_deploy_pulses_site_and_retract_stops_reinforce() {
    let mut b = Battle::new(
        8,
        6,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
            u(9, SIDE_ENEMY, KIND_TANK, 7, 5),
        ],
        open_map(8, 6),
    );
    b.set_radiation_rules(RadiationRules {
        application_delay: 15,
        duration_multiple: 2,
        level_delay: 10,
        level_factor: 200,
        level_max: 500,
        ..RadiationRules::default()
    });
    assert!(b.configure_rad_deploy(1, 100, 2, false, 0));
    assert!(b.has_rad_deploy(1));
    assert!(!b.is_rad_deployed_unit(1));
    assert!(b.toggle_rad_deploy_for(SIDE_PLAYER, 1));
    assert!(b.is_rad_deployed_unit(1));

    // Prep = 15; advance past it.
    for _ in 0..16 {
        b.tick_field();
    }
    assert!(b.rad_site_level_at(3, 3) >= 100);
    let after_first = b.rad_site_level_at(3, 3);

    // Cooldown should block immediate re-fire while site is fresh.
    b.tick_field();
    assert_eq!(b.rad_site_level_at(3, 3), after_first);

    // Retract: pulses stop; natural decay still runs.
    assert!(b.toggle_rad_deploy_for(SIDE_PLAYER, 1));
    assert!(!b.is_rad_deployed_unit(1));
    for _ in 0..20 {
        b.tick_field();
    }
    // Site may decay but must not be reinforced above the post-retract peak.
    assert!(b.rad_site_level_at(3, 3) <= after_first);
}

#[test]
fn rad_immune_skips_damage_and_deploy_cooldown_credits_second_pulse() {
    let mut rad = Radiation::default();
    rad.rules.duration_multiple = 2;
    rad.rules.level_delay = 10;
    // First reinforce (fire_count 0): full cooldown from site.
    assert_eq!(rad.deploy_fire_cooldown(100, 100, 0), 100 * 2 - 10);
    // Second pulse gets 25% of weapon duration credited.
    let base = 100 * 2 - 10;
    let credit = (2 * 100) / 4;
    assert_eq!(rad.deploy_fire_cooldown(100, 100, 1), base - credit);
    assert_eq!(rad.deploy_fire_cooldown(0, 100, 0), 0);

    let mut b = Battle::new(
        4,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
        ],
        open_map(4, 4),
    );
    assert!(b.winner().is_none());
    b.set_radiation_rules(RadiationRules {
        application_delay: 0,
        level_factor: 1000,
        level_max: 500,
        ..RadiationRules::default()
    });
    assert!(b.field_set_rad_immune(1, true));
    assert!(b.create_rad_site(1, 1, 50, 1));
    b.tick_field();
    b.tick_field();
    assert_eq!(
        b.units[b.index_of(1).unwrap()].hp,
        default_hp(KIND_INFANTRY),
        "immune unit must not take rad damage"
    );
    assert!(b.radiation_active());
}

#[test]
fn site_warhead_verses_scale_and_zero_skips_without_negative_hp() {
    use crate::battle::UnitSpec;

    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 2, 1),
            u(3, SIDE_ENEMY, KIND_BASE, 3, 1),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 5, 3),
        ],
        open_map(6, 4),
    );
    // Classic-like RadSite: none/flak/plate full, light 50%, heavy 10%, wood 0%.
    let mut verses = [1000i32; 11];
    verses[3] = 500;
    verses[5] = 100;
    verses[6] = 0;
    b.set_rad_site_warhead(verses, true, false);
    b.set_radiation_rules(RadiationRules {
        application_delay: 0,
        level_factor: 1000,
        level_max: 500,
        ..RadiationRules::default()
    });
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: default_hp(KIND_INFANTRY),
            targets: 1,
            range_256: 256,
            damage: 0,
            rof: 15,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        },
    ));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: default_hp(KIND_TANK),
            targets: 1,
            range_256: 256,
            damage: 0,
            rof: 15,
            speed: 4,
            armor: 5, // heavy → 10%
            verses: [1000; 11],
            secondary: None,
        },
    ));
    assert!(b.configure(
        3,
        UnitSpec {
            max_hp: default_hp(KIND_BASE),
            targets: 0,
            range_256: 0,
            damage: 0,
            rof: 0,
            speed: 0,
            armor: 6, // wood → 0% even if buildings were eligible
            verses: [1000; 11],
            secondary: None,
        },
    ));
    assert!(b.create_rad_site(1, 1, 100, 1));
    assert!(b.create_rad_site(2, 1, 100, 1));
    assert!(b.create_rad_site(3, 1, 100, 1));
    b.tick_field(); // dose
    let inf = b.units[b.index_of(1).unwrap()].hp;
    let tank = b.units[b.index_of(2).unwrap()].hp;
    let base = b.units[b.index_of(3).unwrap()].hp;
    assert_eq!(default_hp(KIND_INFANTRY) - inf, 100, "none armor full dose");
    assert_eq!(default_hp(KIND_TANK) - tank, 10, "heavy armor 10% verse");
    assert_eq!(
        base,
        default_hp(KIND_BASE),
        "buildings are not radiation units"
    );
    assert!(inf >= 0 && tank >= 0 && base >= 0);

    // Overdose must clamp at 0 (no negative) and fire once per pass.
    let ui = b.index_of(1).unwrap();
    b.units[ui].hp = 30;
    b.tick_field();
    assert_eq!(b.units[b.index_of(1).unwrap()].hp, 0);
}

#[test]
fn overlapping_cells_dose_each_unit_once_per_pass() {
    let mut b = Battle::new(
        5,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 4, 3),
        ],
        open_map(5, 4),
    );
    b.set_radiation_rules(RadiationRules {
        application_delay: 0,
        level_factor: 1000,
        level_max: 500,
        ..RadiationRules::default()
    });
    // Two overlapping epicenters: cell (2,2) is densified by both, but the
    // occupant must only take one dose in a single application pass.
    assert!(b.create_rad_site(2, 2, 40, 2));
    assert!(b.create_rad_site(3, 2, 40, 2));
    let level = b.rad_level_at(2, 2);
    assert!(level >= 40, "stacked densify raises the cell level");
    b.tick_field();
    let lost = default_hp(KIND_INFANTRY) - b.units[b.index_of(1).unwrap()].hp;
    assert_eq!(
        lost,
        b.field.radiation.cell_damage(level),
        "one pass → one dose at the stacked cell level"
    );
}

#[test]
fn deployer_bind_grows_past_soft_reserve_with_forget_and_rebind() {
    let mut rad = Radiation::default();
    let bind = RadDeployBind {
        level: 40,
        radius_256: 256,
        fire_once: false,
        undeploy_delay: 0,
    };
    let n = DEPLOYER_RESERVE as u32 + 1;
    for id in 1..=n {
        assert!(
            rad.configure_deployer(id, bind),
            "living deployer {id} must bind past the soft reserve"
        );
    }
    assert_eq!(rad.deployers.len(), n as usize);
    assert!(rad.has_deployer(n));

    // Repeat bind refreshes knobs without dropping live state.
    assert!(rad.configure_deployer(
        1,
        RadDeployBind {
            level: 90,
            radius_256: 512,
            fire_once: true,
            undeploy_delay: 7,
        },
    ));
    let row = &rad.deployers[rad.deployer_index(1).unwrap()];
    assert_eq!(row.level, 90);
    assert_eq!(row.radius_256, 512);
    assert!(row.fire_once);
    assert_eq!(row.undeploy_delay, 7);
    assert!(!row.deployed);

    // Undo drops the row; a later bind re-enters the sorted table.
    rad.forget_unit(1);
    assert!(!rad.has_deployer(1));
    assert_eq!(rad.deployers.len(), (n - 1) as usize);
    assert!(rad.configure_deployer(1, bind));
    assert!(rad.has_deployer(1));
    assert_eq!(rad.deployers.len(), n as usize);
    // Sorted invariant after remove + re-insert.
    for w in 1..rad.deployers.len() {
        assert!(rad.deployers[w - 1].id < rad.deployers[w].id);
    }
}

#[test]
fn dead_deployer_is_pruned_so_registry_matches_living_units() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 3, 2),
            u(9, SIDE_ENEMY, KIND_TANK, 5, 3),
        ],
        open_map(6, 4),
    );
    assert!(b.configure_rad_deploy(1, 50, 1, false, 0));
    assert!(b.configure_rad_deploy(2, 50, 1, false, 0));
    assert!(b.has_rad_deploy(1));
    assert!(b.has_rad_deploy(2));

    let ui = b.index_of(1).unwrap();
    b.units[ui].hp = 0;
    b.tick_field();
    assert!(
        !b.has_rad_deploy(1),
        "dead unit must leave the deployer registry"
    );
    assert!(b.has_rad_deploy(2), "living peer must stay bound");
}

#[test]
fn interval_continues_when_the_last_source_disappears() {
    let mut b = Battle::new(
        4,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
        ],
        open_map(4, 4),
    );
    b.set_radiation_rules(RadiationRules {
        application_delay: 5,
        level_delay: 90,
        duration_multiple: 1,
        level_factor: 1000,
        level_max: 500,
        ..RadiationRules::default()
    });
    assert!(b.create_rad_site(1, 1, 3, 1));
    for _ in 0..3 {
        b.tick_field();
    }
    assert!(b.field.radiation.sites.is_empty());
    assert!(b.field.radiation.levels.is_empty());
    for _ in 0..10 {
        b.tick_field();
    }
    assert!(b.create_rad_site(1, 1, 20, 1));
    let start = b.units[b.index_of(1).unwrap()].hp;
    b.tick_field();
    b.tick_field();
    assert_eq!(b.units[b.index_of(1).unwrap()].hp, start);
    b.tick_field();
    assert_eq!(start - b.units[b.index_of(1).unwrap()].hp, 20);
}

#[test]
fn passenger_keeps_radiation_binding_and_immunity_after_unload() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_PLAYER, KIND_TANK, 1, 2),
            u(9, SIDE_ENEMY, KIND_TANK, 5, 3),
        ],
        open_map(6, 4),
    );
    assert!(b.configure_rad_deploy(1, 50, 2, false, 0));
    assert!(b.field_set_rad_immune(1, true));
    assert!(b.board(&[(1, 1)], 2, 5, 1));
    b.tick_field();
    assert!(b.unload(2));
    assert!(b.field.radiation.is_immune(1));
    assert!(b.toggle_rad_deploy_for(SIDE_PLAYER, 1));
}

#[test]
fn multi_source_keeps_clocks_until_final_site_and_deploy_refires_after_decay() {
    let mut b = Battle::new(
        8,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
            u(9, SIDE_ENEMY, KIND_INFANTRY, 6, 2),
        ],
        open_map(8, 4),
    );
    b.set_radiation_rules(RadiationRules {
        application_delay: 4,
        level_delay: 1,
        duration_multiple: 1,
        level_factor: 200,
        level_max: 500,
        ..RadiationRules::default()
    });
    assert!(b.create_rad_site(1, 1, 8, 1));
    for _ in 0..4 {
        b.tick_field();
    }
    assert!(b.create_rad_site(3, 1, 8, 1));
    for _ in 0..4 {
        b.tick_field();
    }
    assert_eq!(b.rad_site_level_at(1, 1), 0);
    assert_eq!(b.rad_site_level_at(3, 1), 4);
    assert_eq!(b.field.radiation.site_count(), 1);
    for _ in 0..4 {
        b.tick_field();
    }
    assert!(b.field.radiation.sites.is_empty());
    assert!(b.field_set_rad_immune(1, true));
    assert!(b.configure_rad_deploy(1, 30, 1, false, 0));
    assert!(b.toggle_rad_deploy_for(SIDE_PLAYER, 1));
    // Prep = 15; advance past it so the first pulse lands on an empty cell.
    for _ in 0..16 {
        b.tick_field();
    }
    assert!(b.rad_site_level_at(2, 1) >= 30);
    let first = b.rad_sites()[0].created_at;
    for _ in 0..30 {
        b.tick_field();
    }
    assert!(b.rad_sites()[0].created_at > first);
}

#[test]
fn dose_starts_with_an_integer_warhead_packet() {
    assert_eq!(rad_dose_hp(7, 200, 1500, VeteranRate::ONE, 1000), 1);
    assert_eq!(
        rad_dose_hp(7, 200, 1000, VeteranRate::ONE, 1000),
        1,
        "plain milliscale still floors once"
    );
    // 20 × 0.5 / 1.5 / 1.5 → trunc 4.
    let vet = VeteranRate::from_parts(1_500_000_000);
    assert_eq!(rad_dose_hp(100, 200, 500, vet, 1500), 4);
    // Zero verse / factor / level skip without negative.
    assert_eq!(rad_dose_hp(100, 200, 0, VeteranRate::ONE, 1000), 0);
    assert_eq!(rad_dose_hp(0, 200, 1000, VeteranRate::ONE, 1000), 0);
    // A zero packet stays zero even on vulnerable armor.
    assert_eq!(rad_dose_hp(3, 200, 1000, VeteranRate::ONE, 1000), 0);
    assert_eq!(rad_dose_hp(3, 200, 2000, VeteranRate::ONE, 1000), 0);
}

#[test]
fn live_dose_applies_armor_veteran_crate_once_after_decay() {
    let mut b = Battle::new(
        6,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 1),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 3, 1),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 5, 3),
        ],
        open_map(6, 4),
    );
    let mut abilities = AbilityGlobals::default();
    abilities.veteran.armor = VeteranRate::from_parts(1_500_000_000);
    b.set_ability_globals(abilities);
    let mut verses = [1000i32; 11];
    verses[0] = 1500;
    b.set_rad_site_warhead(verses, true, false);
    b.set_radiation_rules(RadiationRules {
        application_delay: 0,
        level_factor: 200,
        level_max: 500,
        level_delay: 90,
        ..RadiationRules::default()
    });
    for id in [1u32, 2, 3] {
        assert!(b.configure(
            id,
            UnitSpec {
                max_hp: default_hp(KIND_INFANTRY),
                targets: 1,
                range_256: 256,
                damage: 0,
                rof: 15,
                speed: 4,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            },
        ));
    }
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            cost: 100,
            trainable: true,
            veteran_bits: ability_bits::STRONGER,
            elite_bits: ability_bits::STRONGER,
            initial_level: VeteranLevel::Veteran,
            ..UnitAbilityBind::default()
        },
    ));
    // Armor crate on an empty cell; move unit 3 onto it, then back to the site.
    assert!(b.field_spawn_crate(3, 2, PowerupKind::Armor, 1500, false, false));
    let ui3 = b.index_of(3).unwrap();
    b.units[ui3].x = 3;
    b.units[ui3].y = 2;
    b.rebuild_occupancy();
    assert_eq!(b.field_pickup_crate(3), Some(PowerupKind::Armor));
    assert_eq!(b.field_crate_bonuses(3).armor_1000, 1500);
    b.units[ui3].x = 3;
    b.units[ui3].y = 1;
    b.rebuild_occupancy();

    assert!(b.create_rad_site(1, 1, 7, 1));
    assert!(b.create_rad_site(2, 1, 7, 1));
    assert!(b.create_rad_site(3, 1, 7, 1));
    b.tick_field(); // dose
    let start = default_hp(KIND_INFANTRY);
    assert_eq!(
        start - b.units[b.index_of(1).unwrap()].hp,
        1,
        "the warhead receives one point before verses"
    );
    assert_eq!(
        start - b.units[b.index_of(2).unwrap()].hp,
        1,
        "STRONGER divides after verses"
    );
    assert_eq!(
        start - b.units[b.index_of(3).unwrap()].hp,
        1,
        "crate armor divides after verses"
    );

    // The next sample retains the same modifier order.
    let hp1 = b.units[b.index_of(1).unwrap()].hp;
    b.tick_field();
    assert_eq!(
        hp1 - b.units[b.index_of(1).unwrap()].hp,
        rad_dose_hp(7, 200, 1500, VeteranRate::ONE, 1000),
        "each dose uses the same armor profile"
    );

    // Immunity still skips entirely (no modifier path).
    assert!(b.field_set_rad_immune(1, true));
    let frozen = b.units[b.index_of(1).unwrap()].hp;
    b.tick_field();
    b.tick_field();
    assert_eq!(b.units[b.index_of(1).unwrap()].hp, frozen);
}

#[test]
fn modifiers_are_not_double_applied_through_power_pipeline() {
    let mut b = Battle::new(
        4,
        4,
        vec![
            u(1, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
            u(8, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
        ],
        open_map(4, 4),
    );
    let mut verses = [1000i32; 11];
    verses[0] = 500;
    b.set_rad_site_warhead(verses, true, false);
    b.set_radiation_rules(RadiationRules {
        application_delay: 0,
        level_factor: 1000,
        level_max: 500,
        ..RadiationRules::default()
    });
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: default_hp(KIND_INFANTRY),
            targets: 1,
            range_256: 256,
            damage: 0,
            rof: 15,
            speed: 4,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        },
    ));
    assert!(b.create_rad_site(1, 1, 100, 1));
    b.tick_field();
    // 100 × 50% once → 50. Double-versing would yield 25.
    assert_eq!(
        default_hp(KIND_INFANTRY) - b.units[b.index_of(1).unwrap()].hp,
        50
    );
}
