use super::super::abilities::UnitAbilityBind;
use super::*;
use crate::battle::{
    KIND_INFANTRY, KIND_TANK, NavalProfile, SIDE_ENEMY, SIDE_PLAYER, Unit, VeteranLevel, default_hp,
};
use alloc::vec;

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

fn open(w: i32, h: i32) -> alloc::vec::Vec<bool> {
    vec![false; (w * h) as usize]
}

fn cloak_bind() -> UnitAbilityBind {
    UnitAbilityBind {
        cloakable: true,
        ..UnitAbilityBind::default()
    }
}

fn submerged_veteran() -> Battle {
    let mut b = Battle::new(
        16,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 3, 1),
            u(2, SIDE_ENEMY, KIND_TANK, 5, 1),
            u(3, 4, KIND_TANK, 6, 1),
            u(4, 5, KIND_TANK, 7, 1),
        ],
        open(16, 4),
    );
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 1), (SIDE_ENEMY, 2), (4, 2), (5, 0)]));
    assert!(b.configure_naval(
        2,
        NavalProfile {
            naval: true,
            underwater: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            trainable: true,
            cost: 100,
            initial_level: VeteranLevel::Veteran,
            needs_submerge: true,
            ..cloak_bind()
        }
    ));
    b.tick_abilities();
    assert!(b.is_cloaked(2));
    b.clear_ability_pulses();
    b
}

fn check_sub_view(b: &Battle, viewer: u8, visible: bool) {
    let target = b.index_of(2).unwrap();
    assert!(b.is_cloaked(2) && b.is_submerged(2));
    assert_eq!(b.cloak_detected_by(viewer, target), visible);
    assert_eq!(b.body_visible_at(viewer, target), visible);
    assert_eq!(b.insignia_for(viewer, 2).is_some(), visible);
}

#[test]
fn sensor_contacts_follow_the_viewer_without_exposing_the_cloaked_body() {
    let mut b = submerged_veteran();
    let sensor = SensorBind {
        sensors: true,
        sensor_range: 4,
        ..Default::default()
    };
    for id in [1, 4] {
        assert!(b.configure_sensors(id, sensor));
    }
    b.tick_detection();
    let contact = b.index_of(2).unwrap();
    assert!(b.sensed_enemies(SIDE_PLAYER).eq([contact]));
    assert!(b.sensed_enemies(5).eq([contact]));
    assert!(b.sensed_enemies(SIDE_ENEMY).next().is_none());
    assert!(b.sensed_enemies(4).next().is_none());
    assert!(b.set_detection_observer(5, true));
    assert!(b.sensed_enemies(5).next().is_none());
    for (x, present) in [(12, false), (3, true)] {
        assert!(b.power_relocate(1, x, 1));
        b.tick_detection();
        assert_eq!(b.sensed_enemies(SIDE_PLAYER).next().is_some(), present);
        check_sub_view(&b, SIDE_PLAYER, present);
    }
    assert!(b.ability_pulses().is_empty());
}

#[test]
fn sonar_reveals_only_to_its_viewer_until_the_detector_leaves() {
    let mut b = submerged_veteran();
    check_sub_view(&b, SIDE_ENEMY, true);
    check_sub_view(&b, 4, true);
    check_sub_view(&b, SIDE_PLAYER, false);
    check_sub_view(&b, 5, false);
    assert!(b.configure_sensors(
        1,
        SensorBind {
            sensors: true,
            sensor_range: 4,
            ..Default::default()
        }
    ));
    b.tick_detection();
    let sub = b.index_of(2).unwrap();
    let detector = b.index_of(1).unwrap();
    let other = b.index_of(4).unwrap();
    check_sub_view(&b, SIDE_PLAYER, true);
    check_sub_view(&b, 5, false);
    assert!(b.auto_target_visible(detector, sub));
    assert!(!b.auto_target_visible(other, sub));
    assert!(b.set_detection_observer(5, true));
    check_sub_view(&b, 5, true);
    assert!(b.set_detection_observer(5, false));
    assert!(b.power_relocate(1, 12, 1));
    b.tick_detection();
    assert_eq!(b.sensor_count_at(SIDE_PLAYER, 5, 1), 0);
    check_sub_view(&b, SIDE_PLAYER, false);
    check_sub_view(&b, 5, false);
    assert!(!b.tracked_target_visible(detector, sub));
    assert!(b.ability_pulses().is_empty());
    assert!(b.drain_radar_pulses().is_empty());
}

#[test]
fn campaign_ally_needs_own_sonar_even_with_a_detecting_partner() {
    let mut b = submerged_veteran();
    b.set_campaign(true);
    assert!(b.set_campaign_alliance(SIDE_PLAYER, SIDE_ENEMY, true));
    assert!(b.set_campaign_alliance(SIDE_PLAYER, 4, true));
    assert!(b.configure_sensors(
        3,
        SensorBind {
            sensors: true,
            sensor_range: 5,
            ..Default::default()
        }
    ));
    b.tick_detection();
    check_sub_view(&b, SIDE_ENEMY, true);
    check_sub_view(&b, 4, true);
    check_sub_view(&b, SIDE_PLAYER, false);
    assert!(b.configure_sensors(
        1,
        SensorBind {
            sensors: true,
            sensor_range: 4,
            ..Default::default()
        }
    ));
    b.tick_detection();
    check_sub_view(&b, SIDE_PLAYER, true);
    assert!(b.configure_sensors(1, SensorBind::default()));
    check_sub_view(&b, SIDE_PLAYER, false);
}

#[test]
fn granted_sonar_and_explicit_sonar_use_the_same_cell_disk() {
    for granted in [false, true] {
        let mut b = submerged_veteran();
        if granted {
            assert!(b.configure_abilities(
                1,
                UnitAbilityBind {
                    sensors: true,
                    sensor_range: 4,
                    ..Default::default()
                }
            ));
        } else {
            assert!(b.configure_sensors(
                1,
                SensorBind {
                    sensors: true,
                    sensor_range: 4,
                    ..Default::default()
                }
            ));
        }
        b.tick_detection();
        check_sub_view(&b, SIDE_PLAYER, true);
        check_sub_view(&b, 5, false);
        assert!(b.power_relocate(1, 9, 1));
        b.tick_detection();
        check_sub_view(&b, SIDE_PLAYER, false);
        assert!(b.power_relocate(1, 3, 1));
        b.tick_detection();
        check_sub_view(&b, SIDE_PLAYER, true);
        assert!(b.configure_sensors(
            1,
            SensorBind {
                sensors: true,
                sensor_range: 1,
                ..Default::default()
            }
        ));
        check_sub_view(&b, SIDE_PLAYER, false);
    }
}

fn disguise_bind(side: u8) -> UnitAbilityBind {
    UnitAbilityBind {
        can_disguise: true,
        perma_disguise: true,
        house_side: side,
        ..UnitAbilityBind::default()
    }
}

#[test]
fn sensor_enables_targeting_only_for_the_detecting_house() {
    let mut b = Battle::new(
        16,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
            u(3, SIDE_PLAYER, KIND_BASE, 2, 0),
        ],
        open(16, 4),
    );
    b.abilities.ensure_len(b.units().len());
    assert!(b.configure_abilities(2, cloak_bind()));
    // delay 0 → engage on first abilities tick.
    b.tick_abilities();
    assert!(b.is_cloaked(2));
    let ei = b.index_of(2).unwrap();
    let pi = b.index_of(1).unwrap();
    assert!(!b.auto_target_visible(pi, ei));

    assert!(b.configure_sensors(
        3,
        SensorBind {
            sensors: true,
            sensor_range: 5,
            needs_power: true,
            ..Default::default()
        }
    ));
    b.detection_set_power(SIDE_PLAYER, true);
    b.tick_detection();
    assert!(b.is_cloaked(2));
    assert_eq!(b.mobile_opacity(2), 128);
    assert!(!b.cloak_detected_by(4, ei));
    assert!(b.auto_target_visible(pi, ei));
}

#[test]
fn unpowered_building_sensor_does_not_pierce() {
    let mut b = Battle::new(
        12,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open(12, 2),
    );
    b.abilities.ensure_len(b.units().len());
    assert!(b.configure_abilities(2, cloak_bind()));
    b.tick_abilities();
    assert!(b.configure_sensors(
        1,
        SensorBind {
            sensors: true,
            sensor_range: 4,
            needs_power: true,
            ..Default::default()
        }
    ));
    b.detection_set_power(SIDE_PLAYER, false);
    b.tick_detection();
    assert!(b.is_cloaked(2));
    b.detection_set_power(SIDE_PLAYER, true);
    b.detection_refresh_power(SIDE_PLAYER);
    assert!(b.is_cloaked(2));
    assert!(b.cloak_detected_by(SIDE_PLAYER, 1));
    b.detection_set_power(SIDE_PLAYER, false);
    b.detection_refresh_power(SIDE_PLAYER);
    assert!(!b.cloak_detected_by(SIDE_PLAYER, 1));
}

#[test]
fn disguise_detection_is_private_even_with_allied_sight() {
    let mut b = Battle::new(
        16,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, 4, KIND_BASE, 1, 0),
        ],
        open(16, 2),
    );
    assert!(b.set_skirmish_teams(&[(0, 1), (1, 0), (4, 1)]));
    b.abilities.ensure_len(b.units().len());
    let mut g = *b.ability_globals();
    g.infantry_disguise[1] = 9;
    b.set_ability_globals(g);
    assert!(b.configure_abilities(2, disguise_bind(SIDE_ENEMY)));
    assert!(b.is_disguised(2));
    assert!(b.configure_sensors(
        3,
        SensorBind {
            detect_disguise: true,
            detect_disguise_range: 5,
            ..Default::default()
        }
    ));
    b.tick_detection();
    assert!(b.disguise_detected_by(4, 2));
    assert!(!b.disguise_detected_by(SIDE_PLAYER, 2));
    assert!(b.configure_abilities(
        1,
        UnitAbilityBind {
            detect_disguise: true,
            detect_disguise_range: 5,
            ..Default::default()
        }
    ));
    assert!(b.configure_sensors(
        1,
        SensorBind {
            detect_disguise: true,
            detect_disguise_range: 5,
            ..Default::default()
        }
    ));
    b.tick_detection();
    assert!(b.attacker_has_detect_disguise(0));
    assert!(!b.disguise_detected_by(SIDE_PLAYER, 2));
    b.detection_forget(3);
    assert!(!b.disguise_detected_by(4, 2));
}

#[test]
fn detection_disks_use_the_center_exclude_the_rim_and_unstamp_independently() {
    let mut b = Battle::new(
        36,
        36,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 15, 15),
            u(2, SIDE_ENEMY, KIND_TANK, 30, 16),
            u(3, SIDE_ENEMY, KIND_TANK, 31, 16),
            u(4, SIDE_ENEMY, KIND_TANK, 25, 28),
            u(5, SIDE_ENEMY, KIND_TANK, 27, 27),
            u(6, SIDE_PLAYER, KIND_BASE, 30, 15),
        ],
        open(36, 36),
    );
    assert!(b.configure_sensors(
        1,
        SensorBind {
            sensors: true,
            sensor_range: 3,
            detect_disguise: true,
            detect_disguise_range: 15,
            needs_power: true,
            footprint_w: 2,
            footprint_h: 2
        }
    ));
    assert!(b.disguise_detected_by(SIDE_PLAYER, 2));
    for id in 3..=5 {
        assert!(!b.disguise_detected_by(SIDE_PLAYER, id));
    }
    assert_eq!(b.sensor_count_at(SIDE_PLAYER, 30, 16), 0);
    assert!(b.configure_sensors(
        6,
        SensorBind {
            detect_disguise: true,
            detect_disguise_range: 2,
            ..Default::default()
        }
    ));
    b.detection_set_power(SIDE_PLAYER, false);
    b.detection_refresh_power(SIDE_PLAYER);
    assert!(b.disguise_detected_by(SIDE_PLAYER, 2));
    b.detection_forget(6);
    assert!(!b.disguise_detected_by(SIDE_PLAYER, 2));
    b.detection_set_power(SIDE_PLAYER, true);
    b.detection_refresh_power(SIDE_PLAYER);
    assert!(b.disguise_detected_by(SIDE_PLAYER, 2));
}

#[test]
fn satellite_tracks_live_ownership_without_granting_the_house_radar() {
    let mut b = Battle::new(
        8,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_PLAYER, KIND_BASE, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 7, 0),
        ],
        open(8, 2),
    );
    b.set_campaign(true);
    assert!(!b.configure_spy_sat(3, true));
    assert!(b.configure_spy_sat(2, true));
    assert!(b.configure_spy_sat(1, true));
    assert!(b.configure_spy_sat(1, true));
    assert!(b.detection_set_power(SIDE_PLAYER, false));
    assert!(b.spy_sat_active(SIDE_PLAYER));
    assert!(!b.radar_enabled(SIDE_PLAYER));
    assert_eq!(b.scenario_transfer(&[1], SIDE_ENEMY), vec![1]);
    assert!(b.spy_sat_active(SIDE_ENEMY));
    assert!(b.spy_sat_active(SIDE_PLAYER));
    assert!(b.begin_buildup(2, 3));
    assert!(!b.spy_sat_active(SIDE_PLAYER));
    assert!(b.configure_spy_sat(1, false));
    assert!(!b.spy_sat_active(SIDE_ENEMY));
}

#[test]
fn radar_tracks_owner_loss_and_culls_dead_providers() {
    let mut b = Battle::new(
        8,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 7, 1),
        ],
        open(8, 2),
    );
    assert!(b.configure_radar(1, true, false));
    assert!(b.radar_enabled(SIDE_PLAYER));
    b.drain_radar_pulses();
    b.units[0].side = SIDE_ENEMY;
    assert!(!b.radar_enabled(SIDE_PLAYER));
    assert!(b.radar_enabled(SIDE_ENEMY));
    b.tick_detection();
    let changes = b.drain_radar_pulses();
    assert!(
        changes
            .iter()
            .any(|p| p.side == SIDE_PLAYER && p.kind == RadarEventKind::RadarOff)
    );
    assert!(
        changes
            .iter()
            .any(|p| p.side == SIDE_ENEMY && p.kind == RadarEventKind::RadarOn)
    );
    b.units[0].hp = 0;
    assert!(!b.radar_enabled(SIDE_ENEMY));
    b.tick_detection();
    assert!(b.detection.radars.is_empty());
    assert!(
        b.drain_radar_pulses()
            .iter()
            .any(|p| { p.side == SIDE_ENEMY && p.kind == RadarEventKind::RadarOff })
    );
}

#[test]
fn radar_needs_powered_building_unless_free() {
    let mut b = Battle::new(8, 2, vec![u(1, SIDE_PLAYER, KIND_BASE, 0, 0)], open(8, 2));
    assert!(b.configure_radar(1, true, false));
    b.detection_set_power(SIDE_PLAYER, true);
    b.detection_refresh_power(SIDE_PLAYER);
    assert!(b.radar_enabled(SIDE_PLAYER));
    b.detection_set_power(SIDE_PLAYER, false);
    b.detection_refresh_power(SIDE_PLAYER);
    assert!(!b.radar_enabled(SIDE_PLAYER));
    assert!(b.set_free_radar(SIDE_PLAYER, true));
    assert!(b.radar_enabled(SIDE_PLAYER));
}

#[test]
fn gap_covers_reports_powered_radius() {
    let mut b = Battle::new(20, 4, vec![u(1, SIDE_ENEMY, KIND_BASE, 5, 1)], open(20, 4));
    assert!(b.configure_gap(1, 4, false));
    b.detection_set_power(SIDE_ENEMY, true);
    assert!(b.gap_covers_hostile(SIDE_ENEMY, 7, 1).is_some());
    assert!(b.gap_covers_hostile(SIDE_ENEMY, 12, 1).is_none());
    b.detection_set_power(SIDE_ENEMY, false);
    assert!(b.gap_covers_hostile(SIDE_ENEMY, 7, 1).is_none());
}

#[test]
fn psychic_scan_uses_aim_radius_not_gunner() {
    // Detector (0,0) r=5. Aim-in / gun-out must light; gun-in / aim-out must not.
    let mut b = Battle::new(
        24,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 10, 0), // gun outside
            u(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0), // aim inside
            u(4, SIDE_ENEMY, KIND_INFANTRY, 2, 0),  // gun inside
            u(5, SIDE_PLAYER, KIND_INFANTRY, 10, 0), // aim outside
        ],
        open(24, 4),
    );
    b.set_campaign(true);
    assert!(b.configure_psychic(1, 5));
    b.detection_set_power(SIDE_PLAYER, true);
    b.script_attack(SIDE_ENEMY, &[2], 3);
    b.script_attack(SIDE_ENEMY, &[4], 5);
    assert!(matches!(
        b.agents[b.index_of(2).unwrap()].order,
        Order::Attack { target: 3 }
    ));
    assert!(matches!(
        b.agents[b.index_of(4).unwrap()].order,
        Order::Attack { target: 5 }
    ));
    assert_eq!(b.psychic_intent(SIDE_PLAYER, 2), Some([512, 0, 0]));
    assert_eq!(b.psychic_intent(SIDE_PLAYER, 4), None);
    assert_eq!(b.psychic_intent(SIDE_ENEMY, 2), None);
    b.script_stop(SIDE_ENEMY, &[2, 4]);
    b.script_move(SIDE_ENEMY, &[2], 3, 0);
    assert_eq!(b.psychic_intent(SIDE_PLAYER, 2), Some([768, 0, 0]));
    b.script_move(SIDE_ENEMY, &[2], 12, 0);
    assert_eq!(b.psychic_intent(SIDE_PLAYER, 2), None);
}

#[test]
fn psychic_boundary_and_cancel_are_live() {
    let mut b = Battle::new(
        20,
        12,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 10, 0),
        ],
        open(20, 12),
    );
    b.set_campaign(true);
    assert!(b.configure_psychic(1, 5));
    b.detection_set_power(SIDE_PLAYER, true);
    b.script_move(SIDE_ENEMY, &[2], 3, 4);
    assert_eq!(b.psychic_intent(SIDE_PLAYER, 2), Some([768, 1024, 0]));
    b.script_move(SIDE_ENEMY, &[2], 4, 4);
    assert_eq!(b.psychic_intent(SIDE_PLAYER, 2), None);
    b.script_move(SIDE_ENEMY, &[2], 2, 3);
    assert!(b.psychic_intent(SIDE_PLAYER, 2).is_some());
    b.script_stop(SIDE_ENEMY, &[2]);
    assert_eq!(b.psychic_intent(SIDE_PLAYER, 2), None);
}

#[test]
fn psychic_power_recovery_and_target_death_do_not_wait_for_a_poll() {
    let mut b = Battle::new(
        20,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 8, 0),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
        ],
        open(20, 4),
    );
    b.set_campaign(true);
    assert!(b.configure_psychic(1, 5));
    b.script_attack(SIDE_ENEMY, &[2], 3);
    for on in [true, false, true] {
        b.detection_set_power(SIDE_PLAYER, on);
        assert_eq!(b.has_psychic_coverage(SIDE_PLAYER), on);
        assert_eq!(b.psychic_intent(SIDE_PLAYER, 2).is_some(), on);
        b.tick_detection();
        assert_eq!(b.psychic_intent(SIDE_PLAYER, 2).is_some(), on);
    }
    b.units[2].hp = 0;
    assert_eq!(b.psychic_intent(SIDE_PLAYER, 2), None);
    assert!(b.configure_psychic(1, 0));
    assert!(!b.has_psychic_coverage(SIDE_PLAYER));
}

#[test]
fn sensor_cell_counts_stamp_and_power_gate() {
    let mut b = Battle::new(
        12,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 2, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 4, 1),
        ],
        open(12, 4),
    );
    b.abilities.ensure_len(b.units().len());
    assert!(b.configure_sensors(
        1,
        SensorBind {
            sensors: true,
            sensor_range: 3,
            needs_power: true,
            ..Default::default()
        }
    ));
    b.detection_set_power(SIDE_PLAYER, true);
    b.tick_detection();
    assert!(b.sensor_count_at(SIDE_PLAYER, 4, 1) > 0);
    assert!(b.sensor_cell_covers(SIDE_PLAYER, 4, 1));
    b.detection_set_power(SIDE_PLAYER, false);
    b.detection_refresh_power(SIDE_PLAYER);
    assert_eq!(b.sensor_count_at(SIDE_PLAYER, 4, 1), 0);
}

#[test]
fn gap_pulse_emits_on_refresh_and_list_disks() {
    let mut b = Battle::new(16, 4, vec![u(1, SIDE_ENEMY, KIND_BASE, 5, 1)], open(16, 4));
    assert!(b.configure_gap(1, 3, true));
    b.detection_set_power(SIDE_ENEMY, true);
    let disks = b.list_gap_disks(SIDE_ENEMY);
    assert_eq!(disks.len(), 1);
    assert_eq!(disks[0].3, 3);
    assert!(disks[0].4);
    // Force refresh fire on next tick.
    b.tick_detection();
    let pulses = b.drain_gap_pulses();
    assert!(
        pulses
            .iter()
            .any(|&(_, id, _, _, radius, powered, _)| id == 1 && powered && radius == 3),
        "first refresh must emit gap pulse"
    );
}

fn storm_battle() -> Battle {
    let mut b = Battle::new(
        8,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 4, 0),
        ],
        open(8, 2),
    );
    b.set_campaign(true);
    b
}

#[test]
fn storm_snapshots_allies_and_covers_late_radar() {
    let mut b = storm_battle();
    assert!(b.set_free_radar(SIDE_ENEMY, true));
    b.begin_storm_outage(SIDE_ENEMY, 2);
    assert!(b.radar_enabled(SIDE_ENEMY));
    b.tick();
    assert!(b.configure_radar(1, true, false));
    assert!(b.set_campaign_alliance(SIDE_ENEMY, SIDE_PLAYER, true));
    b.detection_refresh_diplomacy();
    assert!(b.radar_jammed(SIDE_PLAYER));
    b.begin_storm_outage(SIDE_ENEMY, 6);
    b.tick();
    assert!(b.radar_enabled(SIDE_PLAYER));
    assert!(b.set_campaign_alliance(SIDE_ENEMY, SIDE_PLAYER, false));
    b.detection_refresh_diplomacy();
    assert!(b.radar_enabled(SIDE_PLAYER));
}

#[test]
fn storm_exempts_teammates_observers_and_defeated_seats() {
    let mut b = Battle::new(8, 2, vec![], open(8, 2));
    let seats = [(SIDE_PLAYER, 1), (SIDE_ENEMY, 2), (4, 1), (5, 2), (6, 2)];
    assert!(b.set_skirmish_teams(&seats));
    assert!(b.set_detection_observer(5, true));
    b.mark_skirmish_eliminated(6);
    for (side, _) in seats {
        assert!(b.set_free_radar(side, true));
    }
    b.begin_storm_outage(SIDE_PLAYER, 5);
    for (side, _) in seats {
        assert_eq!(b.radar_enabled(side), side != SIDE_ENEMY);
    }
}

#[test]
fn storm_restarts_one_outage_without_spurious_radar_edges() {
    let mut b = storm_battle();
    assert!(b.configure_radar(1, true, false));
    b.drain_radar_pulses();
    assert!(b.blackout_radar(SIDE_PLAYER, 10));
    b.tick();
    b.begin_storm_outage(SIDE_ENEMY, 2);
    b.tick();
    assert!(b.radar_jammed(SIDE_PLAYER));
    b.tick();
    assert!(b.radar_enabled(SIDE_PLAYER));
    let edges = b.drain_radar_pulses();
    assert_eq!(edges.len(), 2);
    assert_eq!(edges[0].kind, RadarEventKind::RadarOff);
    assert_eq!(edges[1].kind, RadarEventKind::RadarOn);
}

#[test]
fn outage_expiry_respects_low_grid_power() {
    let mut b = storm_battle();
    assert!(b.configure_radar(1, true, false));
    b.begin_storm_outage(SIDE_ENEMY, 1);
    b.detection_set_power(SIDE_PLAYER, false);
    b.detection_refresh_power(SIDE_PLAYER);
    b.drain_radar_pulses();
    b.tick();
    assert!(b.radar_jammed(SIDE_PLAYER));
    assert!(b.drain_radar_pulses().is_empty());
    b.detection_set_power(SIDE_PLAYER, true);
    b.detection_refresh_power(SIDE_PLAYER);
    assert!(b.radar_enabled(SIDE_PLAYER));
    let edges = b.drain_radar_pulses();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].kind, RadarEventKind::RadarOn);
}

#[test]
fn sensor_reveals_every_sub_cell_infantry_on_tile() {
    let mut b = Battle::new(
        12,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open(12, 2),
    );
    b.abilities.ensure_len(b.units().len());
    // Stack both hostiles on the sensor cell with distinct sub-cells.
    b.units[1].x = 2;
    b.units[1].y = 0;
    b.units[2].x = 2;
    b.units[2].y = 0;
    b.reseed_infantry_subs();
    assert!(b.configure_abilities(2, cloak_bind()));
    assert!(b.configure_abilities(3, cloak_bind()));
    b.tick_abilities();
    assert!(b.is_cloaked(2));
    assert!(b.is_cloaked(3));
    assert!(b.configure_sensors(
        1,
        SensorBind {
            sensors: true,
            sensor_range: 5,
            needs_power: true,
            ..Default::default()
        }
    ));
    b.detection_set_power(SIDE_PLAYER, true);
    b.tick_detection();
    for id in [2, 3] {
        assert!(b.is_cloaked(id));
        assert!(b.cloak_detected_by(SIDE_PLAYER, b.index_of(id).unwrap()));
    }
}

#[test]
fn transfer_moves_the_sensor_disk_before_same_step_contact_queries() {
    let mut b = submerged_veteran();
    b.set_campaign(true);
    let probe = SensorBind {
        sensors: true,
        sensor_range: 4,
        ..Default::default()
    };
    assert!(b.configure_sensors(2, probe));
    b.tick_detection();
    let contact = b.index_of(2).unwrap();
    assert_eq!(b.sensor_count_at(SIDE_ENEMY, 5, 1), 1);
    for other in [false, true] {
        if other {
            assert!(b.configure_sensors(1, probe));
        }
        assert_eq!(b.scenario_transfer(&[2], SIDE_PLAYER), [2]);
        assert_eq!(b.sensor_count_at(SIDE_ENEMY, 5, 1), 0);
        assert_eq!(b.sensor_count_at(SIDE_PLAYER, 5, 1), 1 + i16::from(other));
        assert!(b.sensed_enemies(SIDE_PLAYER).next().is_none());
        assert_eq!(b.scenario_transfer(&[2], SIDE_ENEMY), [2]);
        assert_eq!(b.sensor_count_at(SIDE_PLAYER, 5, 1), i16::from(other));
        assert_eq!(
            b.sensed_enemies(SIDE_PLAYER).next(),
            other.then_some(contact)
        );
        b.tick_detection();
        assert_eq!(b.sensor_count_at(SIDE_PLAYER, 5, 1), i16::from(other));
    }
}

#[test]
fn contact_is_private_and_only_entry_next_to_a_hostile_sensor_breaks_cloak() {
    let mut b = Battle::new(
        12,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
            u(3, 4, KIND_INFANTRY, 6, 1),
            u(4, SIDE_ENEMY, KIND_INFANTRY, 4, 1),
        ],
        open(12, 5),
    );
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 1), (SIDE_ENEMY, 2), (4, 1)]));
    for id in [2, 4] {
        assert!(b.configure_abilities(id, cloak_bind()));
    }
    b.tick_abilities();
    assert!(b.configure_sensors(
        1,
        SensorBind {
            sensors: true,
            sensor_range: 3,
            ..Default::default()
        }
    ));
    b.tick_detection();
    assert!(b.cloak_detected_by(SIDE_PLAYER, 1));
    assert!(!b.cloak_detected_by(4, 1));
    assert!(!b.cloak_detected_by(SIDE_PLAYER, 3));
    assert!(b.is_cloaked(2));
    b.on_cell_entered(1, (2, 2), (2, 2));
    assert!(b.is_cloaked(2));
    b.on_cell_entered(1, (3, 2), (2, 2));
    assert!(!b.is_cloaked(2));
    assert_eq!(b.mobile_opacity(2), 255);
    assert!(b.cloak_detected_by(4, 1));
}

#[test]
fn a_sensor_disk_and_a_personal_detector_are_independent() {
    for (personal, radius) in [(false, 5), (true, 0), (true, 5), (false, 0)] {
        let mut b = Battle::new(
            8,
            4,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
                u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
            ],
            open(8, 4),
        );
        assert!(b.configure_abilities(2, cloak_bind()));
        b.tick_abilities();
        assert!(b.configure_sensors(
            1,
            SensorBind {
                sensors: personal,
                sensor_range: radius,
                ..Default::default()
            }
        ));
        b.tick_detection();
        assert_eq!(b.cloak_detected_by(SIDE_PLAYER, 1), radius > 0);
        assert!(b.is_cloaked(2));
        b.on_cell_entered(1, (3, 2), (2, 2));
        assert_eq!(b.is_cloaked(2), !personal);
    }
}

#[test]
fn submerged_entry_checks_personal_detectors_including_diagonals() {
    for (x, y, sensors, expose) in [
        (1, 1, true, false),
        (2, 1, true, false),
        (4, 2, false, false),
        (4, 2, true, true),
    ] {
        let mut b = submerged_veteran();
        assert!(b.power_relocate(1, x, y));
        assert!(b.configure_sensors(
            1,
            SensorBind {
                sensors,
                sensor_range: 4,
                ..Default::default()
            }
        ));
        b.tick_detection();
        check_sub_view(&b, SIDE_PLAYER, x != 1);
        let ui = b.index_of(2).unwrap();
        b.on_cell_entered(ui, (5, 2), (5, 1));
        assert_eq!(b.is_cloaked(2), !expose);
        assert_eq!(b.cloak_detected_by(5, ui), expose);
    }
}

#[test]
fn hostile_contact_surfaces_a_diver_and_restarts_its_dive_clock() {
    let mut b = submerged_veteran();
    b.set_campaign(true);
    b.script_stop(SIDE_ENEMY, &[2]);
    assert!(b.order_idle(2));
    use crate::battle::{LocomotorKind, MOBILITY_WATER, ShipRules, UnitSpec};
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 100,
            targets: 0,
            range_256: 0,
            damage: 0,
            rof: 0,
            speed: 6,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.set_mobility(2, MOBILITY_WATER));
    assert!(b.configure_naval(
        2,
        NavalProfile {
            ship: Some(ShipRules::new(true, 30_000, 2_000, 500)),
            naval: true,
            underwater: true,
            ..Default::default()
        }
    ));
    assert!(b.configure_locomotor(2, LocomotorKind::Drive));
    assert!(b.configure_motion(2, 65));
    assert!(b.configure_dive(2, 1, 9, 18));
    assert!(b.configure_sensors(
        1,
        SensorBind {
            sensors: true,
            sensor_range: 4,
            ..Default::default()
        }
    ));
    assert!(b.power_relocate(1, 4, 2));
    b.tick_detection();
    let i = b.index_of(2).unwrap();
    b.agents[i].motion.from_x = 5;
    b.agents[i].motion.from_y = 2;
    assert!(b.start_ship(i) > 0);
    b.on_cell_entered(i, (5, 2), (5, 1));
    assert!(b.is_cloaked(2) && b.is_submerged(2));
    for _ in 0..200 {
        if !b.advance_ship(i) {
            break;
        }
        assert!(b.is_cloaked(2) && b.is_submerged(2));
    }
    assert!(!b.is_cloaked(2) && !b.is_submerged(2));
    assert_eq!(b.mobile_opacity(2), 255);
    for _ in 0..17 {
        b.tick_dives();
        b.tick_abilities();
        assert!(!b.is_submerged(2));
    }
    for _ in 0..20 {
        b.tick_dives();
        b.tick_abilities();
    }
    assert!(b.is_submerged(2) && b.is_cloaked(2));
}
