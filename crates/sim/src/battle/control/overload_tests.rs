use super::*;
use crate::battle::{
    CampaignEvent, CombatVisualKind, KIND_INFANTRY, KIND_TANK, SIDE_ENEMY, Shot, TARGETS_GROUND,
    Unit, UnitAbilityBind, UnitSpec,
};
use alloc::vec;

fn spark_profile() -> SparkProfile {
    SparkProfile {
        cap: 6,
        duration: 1,
        probability: 1_000_000,
        gravity: 6,
        life: 500,
        spread: [10, 10, 15],
        lift: 40,
        speed: 130_000,
        colors: vec![[255; 3], [200, 200, 80], [200, 10, 10], [0; 3]],
        light: 15,
        damaging: false,
    }
}

fn ready(held: u32) -> Battle {
    let mut units = vec![Unit {
        id: 1,
        side: SIDE_PLAYER,
        x: 0,
        y: 1,
        kind: KIND_TANK,
        hp: 500,
    }];
    units.extend((1..=held).map(|i| Unit {
        id: i + 1,
        side: SIDE_ENEMY,
        x: i as i32,
        y: 1,
        kind: KIND_INFANTRY,
        hp: 100,
    }));
    let mut b = Battle::new(16, 3, units, vec![false; 48]);
    b.set_campaign(true);
    b.set_overload(Overload::default().with_sparks(spark_profile()));
    b.seed_scenario(42);
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 500,
            targets: TARGETS_GROUND,
            range_256: 15 * 256,
            damage: 3,
            rof: 10,
            speed: 4,
            armor: 5,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_special(
        1,
        Special {
            capacity: 3,
            infinite: true,
            ..Special::default()
        }
    ));
    b
}

fn loaded(held: u32) -> Battle {
    let mut b = ready(held);
    for index in 1..=held as usize {
        assert!(b.control_fire(0, index));
    }
    b
}

#[test]
fn taking_control_rearms_once_before_invisible_contact_and_scatter() {
    for seed in [42, 73] {
        let mut b = ready(1);
        b.seed_scenario(seed);
        b.agents[0].ballistics[0].fire_once = true;
        b.agents[0].ballistics[0].inviso = true;
        b.agents[0].ballistics[0].cluster = Some(1);
        b.agents[0].order = Order::Attack { target: 2 };
        b.shot_buf.push(Shot {
            from: 1,
            to: 2,
            tick: b.tick,
            x: 0,
            y: 1,
            tx: 1,
            ty: 1,
            flight: 0,
            style: 0,
            anim: [0; 16],
            slot: 0,
            yaw32: 0,
            hull_yaw32: 0,
            beam: None,
            effect: Default::default(),
        });
        let mut expected = b.scenario_rng.clone();
        let delay = 10 + expected.range(0..=2) as u16;
        assert!(b.enqueue_shot(0, 0, 0, 1));
        assert_eq!(b.agents[0].order, Order::Idle);
        assert_eq!(b.agents[0].cooldown, delay);
        assert_eq!(b.scenario_rng, expected);
        assert_eq!(b.units[1].side, SIDE_ENEMY);

        b.visit_projectiles(0);
        expected.next_u32();
        expected.range(256..=512);
        expected.next_u32();
        assert_eq!(b.units[1].side, SIDE_PLAYER);
        assert_eq!(b.agents[0].cooldown, delay);
        assert_eq!(b.scenario_rng, expected);
    }
}

#[test]
fn guard_controller_rearms_before_the_next_actor_but_defers_contact() {
    let mut b = ready(1);
    b.agents[0].ballistics[0].inviso = true;
    b.agents[0].order = Order::Guard { target: 2 };
    b.scenario_ground_guard(2, 26);
    b.tick = 1;
    let mut expected = b.scenario_rng.clone();
    let reload = 10 + expected.range(0..=2) as u16;
    let revisit = b.tick + 26 + expected.range(0..=2);
    b.visit_mobile_mission(0, &|_, _, _| true);
    assert_eq!(b.agents[0].cooldown, reload);
    assert_eq!(b.units[1].side, SIDE_ENEMY);
    b.visit_mobile_mission(1, &|_, _, _| true);
    assert_eq!(b.agents[1].scan.visit, revisit);
    assert_eq!(b.scenario_rng, expected);
    b.resolve_combat();
    assert_eq!(b.shot_buf.len(), 1);
    b.visit_projectiles(0);
    assert_eq!(b.units[1].side, SIDE_PLAYER);
}

fn advance(b: &mut Battle, visits: u32) {
    for _ in 0..visits {
        b.tick += 1;
        b.tick_control();
    }
}

fn feedback(b: &Battle) -> (usize, usize) {
    let warnings = b
        .combat_visuals()
        .iter()
        .filter(|e| e.kind == CombatVisualKind::ControlOverload)
        .count();
    // These clock-only steps retain all pending emitters until the object pass.
    (warnings, b.control.sparks.len() / 5)
}

#[test]
fn threshold_boundaries_and_lethal_release_are_source_free() {
    for (held, hp) in [(3, 500), (4, 450), (6, 450), (7, 400), (10, 400), (11, 0)] {
        let mut b = loaded(held);
        advance(&mut b, 30);
        assert_eq!(b.units[0].hp, 500);
        advance(&mut b, 1);
        assert_eq!(b.units[0].hp, hp, "held {held}");
        assert_eq!(feedback(&b), if held > 3 { (1, 1) } else { (0, 0) });
        if hp == 0 {
            assert!(b.control_load(1).is_none());
            assert!(b.units[1..].iter().all(|u| u.side == SIDE_ENEMY));
            assert_eq!(
                b.campaign_events()
                    .iter()
                    .filter(|e| matches!(e, CampaignEvent::Destroyed { id: 1, attacker: 0 }))
                    .count(),
                1
            );
        }
    }
    assert_eq!(Overload::default().band(65536).0, 3);
}

#[test]
fn custom_count_list_drives_the_number_of_bands_and_overflow() {
    for (held, hp) in [(6, 500), (7, 0), (9, 0)] {
        let mut b = loaded(held);
        b.set_overload(Overload::from_columns(
            &[3, 4, 5, 6, 7],
            &[0, 0, 0, 0, 500],
            &[10; 5],
        ));
        advance(&mut b, 31);
        assert_eq!(b.units[0].hp, hp);
    }
    let mut b = loaded(7);
    b.set_overload(Overload::from_columns(&[3, 4], &[0, 500, 0, 0], &[10; 4]));
    advance(&mut b, 31);
    assert_eq!(b.units[0].hp, 0);
}

#[test]
fn absent_columns_inherit_but_partial_rows_do_not_invent_a_timer() {
    assert_eq!(Overload::from_columns(&[], &[], &[]), Overload::default());
    let inherited = Overload::from_columns(&[2, 4], &[], &[11, 17]);
    let (_, row) = inherited.band(7);
    assert_eq!((row.damage, row.frames), (50, 17));
    let counts = [3, 6, 10];
    for table in [
        Overload::from_columns(&counts, &[0, 13], &[11, 17, 23]),
        Overload::from_columns(&counts, &[0, 13, 21], &[11, 17]),
    ] {
        let (index, row) = table.band(7);
        assert_eq!((index, row.damage, row.frames), (1, 13, 17));
    }
}

#[test]
fn shield_blocks_damage_but_not_warning_rocking_or_rearming() {
    let mut b = loaded(4);
    assert!(b.power_arm_invulnerable(1, 32));
    advance(&mut b, 31);
    assert_eq!(b.units[0].hp, 500);
    assert!(b.control_load(1).unwrap().flashing);
    assert_eq!(feedback(&b), (1, 1));
    assert!(b.pending_health_changes().is_empty());
    assert!(b.combat_wounds().is_empty());
    advance(&mut b, 1);
    assert!(!b.status_invulnerable(1));
    assert_eq!(b.overload_roll_mrad_at(0).abs(), 15);
    advance(&mut b, 59);
    assert_eq!(b.units[0].hp, 500);
    advance(&mut b, 1);
    assert_eq!(b.units[0].hp, 450);
    assert_eq!(feedback(&b), (1, 2));
    assert_eq!(b.pending_health_changes(), &[(1, 500, 450, 500, true)]);
    assert_eq!(b.combat_wounds(), &[(1, SIDE_PLAYER, KIND_TANK, 0, 0, 50)]);
    assert!(b.hits().is_empty());
}

#[test]
fn explicit_zero_verses_armor_and_immunity_apply_to_self_damage() {
    let mut b = loaded(4);
    b.set_overload_verses([0; 11]);
    advance(&mut b, 31);
    assert_eq!(b.units[0].hp, 500);
    let mut verses = [0; 11];
    verses[5] = 500;
    b.set_overload_verses(verses);
    advance(&mut b, 61);
    assert_eq!(b.units[0].hp, 475);
    assert!(b.configure_abilities(
        1,
        UnitAbilityBind {
            damage_immune: true,
            ..Default::default()
        }
    ));
    advance(&mut b, 61);
    assert_eq!(b.units[0].hp, 475);
    assert_eq!(feedback(&b), (1, 3));
}

#[test]
fn self_healing_follows_nonlethal_damage_only() {
    for (held, hp) in [(4, 451), (11, 0)] {
        let mut b = loaded(held);
        let mut g = *b.ability_globals();
        g.repair.self_heal_period = 15;
        b.set_ability_globals(g);
        assert!(b.configure_abilities(
            1,
            UnitAbilityBind {
                self_healing: true,
                ..Default::default()
            }
        ));
        advance(&mut b, 31);
        b.tick_abilities();
        assert_eq!(b.units[0].hp, hp);
    }
}

#[test]
fn safe_visit_clears_the_warning_and_rearms_the_shorter_countdown() {
    let mut b = loaded(7);
    advance(&mut b, 32);
    assert_eq!(b.overload_roll_mrad_at(0).abs(), 30);
    b.release_owner_links(1);
    advance(&mut b, 60);
    assert_eq!(b.units[0].hp, 400);
    for index in 1..=4 {
        assert!(b.control_fire(0, index));
    }
    advance(&mut b, 30);
    assert_eq!(feedback(&b), (1, 1));
    advance(&mut b, 1);
    assert_eq!(b.units[0].hp, 350);
    assert_eq!(feedback(&b), (2, 2));
}

#[test]
fn a_brief_dip_or_a_lower_damaging_band_does_not_restart_the_warning() {
    for (held, restore, remaining_hp) in [(4, true, 400), (7, false, 350)] {
        let mut b = loaded(held);
        advance(&mut b, 31);
        assert_eq!(feedback(&b), (1, 1));
        b.release_controlled_target(2);
        advance(&mut b, 60);
        if restore {
            assert!(b.control_fire(0, 1));
        }
        advance(&mut b, 1);
        assert_eq!(feedback(&b), (1, 2));
        assert_eq!(b.units[0].hp, remaining_hp);
    }
}

#[test]
fn roll_reverses_smoothly_and_settles_without_crossing_level() {
    let mut b = loaded(4);
    let clock = &mut b.control.overload[0];
    for (rate, peak, duration) in [
        (15, 125, 19),
        (-15, -64, 14),
        (30, 354, 32),
        (-30, -240, 26),
    ] {
        clock.rate = rate;
        let mut maximum = 0;
        for _ in 1..duration {
            clock.advance_roll();
            assert_eq!(clock.roll.signum(), rate.signum());
            maximum = maximum.max(clock.roll.unsigned_abs());
        }
        assert_eq!(maximum, i16::unsigned_abs(peak));
        clock.advance_roll();
        assert_eq!((clock.roll, clock.rate), (0, 0));
    }
}

#[test]
fn pulse_sites_and_hull_reaction_precede_particle_resolution() {
    for seed in [42, 73] {
        let mut b = loaded(4);
        b.set_overload(Overload::default());
        b.seed_scenario(seed);
        let mut expected = b.scenario_rng.clone();
        for _ in 0..5 {
            expected.range(0..=400);
            expected.range(0..=400);
        }
        let sign = if expected.range(0..=100) < 50 { -1 } else { 1 };
        advance(&mut b, 31);
        assert_eq!(b.scenario_rng, expected);
        assert_eq!(b.control.overload[0].rate, sign * 15);
        assert!(b.control.sparks.is_empty());
        b.visit_projectiles(0);
        assert_eq!(b.scenario_rng, expected);
    }
}

fn first_pulse(b: &mut Battle) {
    b.units[0].x = 8;
    advance(b, 30);
    // Isolate the first four-link pulse at the recorded scenario cursor.
    let mut rng = crate::time::scenario::ScenarioRng::new(42);
    for _ in 0..767 {
        rng.next_u32();
    }
    b.scenario_rng = rng;
    advance(b, 1);
}

#[test]
fn expiring_capture_clips_defer_the_following_spark_system_in_object_order() {
    for ring_ticks in [0, 3] {
        let mut b = ready(4);
        for i in 1..4 {
            assert!(b.control_fire(0, i));
        }
        b.set_control_ring_clock(ring_ticks);
        b.set_muzzle_clocks(vec![vec![Some((42, 2))].into_boxed_slice()]);
        b.set_impact_clocks(vec![crate::battle::ImpactTiming {
            land: vec![(42, 2)],
            ..Default::default()
        }]);
        let gun = &mut b.agents[0].ballistics[0];
        gun.inviso = true;
        gun.muzzle_id = 1;
        gun.impact_id = 1;
        b.agents[0].order = Order::Attack { target: 5 };
        b.shot_buf.push(Shot {
            from: 1,
            to: 5,
            tick: b.tick,
            x: 0,
            y: 1,
            tx: 4,
            ty: 1,
            flight: 0,
            style: 0,
            anim: [0; 16],
            slot: 0,
            yaw32: 0,
            hull_yaw32: 0,
            beam: None,
            effect: Default::default(),
        });
        assert!(b.enqueue_shot(0, 0, 0, 4));
        for _ in 0..24 {
            b.visit_projectiles(0);
        }
        assert_eq!(b.units[4].side, SIDE_PLAYER);
        first_pulse(&mut b);
        for _ in 0..18 {
            b.visit_projectiles(0);
        }
        assert_eq!(b.control.sparks.len(), 1);
        let mut expected = b.scenario_rng.clone();
        b.visit_projectiles(0);
        // When a loop lies between the two expiring clips, the first clip
        // skips the loop and the second skips the last particle system.
        if ring_ticks != 0 {
            assert_eq!(b.scenario_rng, expected);
            assert_eq!(b.control.sparks.len(), 1);
            b.visit_projectiles(0);
        }
        expected.range(0..=i32::MAX as u32 - 1);
        assert_eq!(b.scenario_rng, expected);
        assert!(b.control.sparks.is_empty());
        let ring = b.control.links.last().unwrap().ring;
        assert_eq!(b.impact_age(ring).is_some(), ring_ticks != 0);
        b.release_controlled_target(5);
        b.visit_projectiles(0);
        assert!(b.impact_age(ring).is_none());
    }
}

#[test]
fn seeded_spark_burst_uses_the_object_pass_and_leaves_the_vehicle_behind() {
    let mut b = loaded(4);
    first_pulse(&mut b);
    let ([x, y, z], _) = b.surface_position_at(0);
    assert_eq!(b.overload_sparks().count(), 0);
    b.visit_projectiles(0);
    let samples: Vec<_> = b.overload_sparks().collect();
    assert_eq!(samples.iter().filter(|p| p.light > 0).count(), 5);
    assert_eq!(samples.iter().filter(|p| p.light == 0).count(), 20);
    let first = samples[1];
    assert_eq!(first.position, [x + 111, y - 59, z + 138]);
    assert_eq!(b.scenario_rng.clone().next_u32(), 3_507_379_584);
    let mut colors = b.scenario_rng.clone();
    for _ in 0..20 {
        colors.range(0..=i32::MAX as u32 - 1);
    }
    b.units[0].x = 11;
    b.visit_projectiles(0);
    assert_eq!(b.scenario_rng, colors);
    let next = b.overload_sparks().nth(1).unwrap();
    assert_eq!(next.position, [x + 113, y - 59, z + 170]);
    assert_ne!(first.color, next.color);
    for _ in 0..30 {
        b.visit_projectiles(0);
    }
    assert_eq!(b.overload_sparks().count(), 0);
    assert!(b.control.sparks.is_empty());
}

#[test]
fn consuming_visuals_each_step_does_not_change_the_scenario_stream() {
    let mut sampled = loaded(7);
    let mut queued = loaded(7);
    for _ in 0..280 {
        let first = queued.combat_visuals().len();
        sampled.combat_visuals.clear();
        advance(&mut sampled, 1);
        advance(&mut queued, 1);
        sampled.visit_projectiles(0);
        queued.visit_projectiles(0);
        let _ = sampled.overload_sparks().count();
        assert_eq!(sampled.scenario_rng, queued.scenario_rng);
        assert_eq!(sampled.combat_visuals(), &queued.combat_visuals()[first..]);
        assert_eq!(sampled.sync_stamp(), queued.sync_stamp());
    }
}

#[test]
fn parasite_sparks_stay_at_the_hit_site_without_the_overload_scatter() {
    let mut b = ready(1);
    b.units[1].kind = KIND_TANK;
    let hit = WarheadEffects {
        parasite: true,
        rocker: true,
        ..Default::default()
    };
    let (point, _) = b.surface_position_at(1);
    b.warhead_hit(0, 1, 1, 0, Some(hit));
    b.tick_status();
    assert_eq!(b.control.sparks.len(), 1);
    b.visit_projectiles(0);
    let glows: Vec<_> = b.overload_sparks().filter(|s| s.light > 0).collect();
    assert_eq!(glows.len(), 1);
    assert_eq!(glows[0].position, point);
}
