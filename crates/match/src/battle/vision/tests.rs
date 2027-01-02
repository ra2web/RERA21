use super::*;
use crate::battle::{BattleResponse, BattleSession};
use crate::mission::SightEffect;
use serde_json::json;

fn handle(session: &mut BattleSession, value: &serde_json::Value) -> BattleResponse {
    session.handle(&serde_json::to_vec(value).unwrap())
}

fn shroud_start(player: (i32, i32), enemy: (i32, i32), sight: u16) -> serde_json::Value {
    json!({
        "op": "start",
        "profileId": "ra2",
        "shroud": true,
        "width": 12,
        "height": 10,
        "blocked": [],
        "units": [
            {"id": 1, "side": 0, "kind": 0, "x": player.0, "y": player.1, "hp": 100, "sight": sight},
            {"id": 2, "side": 1, "kind": 0, "x": enemy.0, "y": enemy.1, "hp": 100}
        ]
    })
}

fn decode_bits(bits: &str, cells: usize) -> Vec<bool> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(bits.as_bytes())
        .expect("valid base64");
    assert_eq!(raw.len(), cells.div_ceil(8));
    let mut out = vec![false; cells];
    for (i, cell) in out.iter_mut().enumerate() {
        *cell = (raw[i / 8] >> (i % 8)) & 1 != 0;
    }
    out
}

fn all_explored(vision: &VisionState, value: bool) -> bool {
    vision.explored.all_eq(value)
}

#[test]
fn airport_uses_the_profile_ring_after_reading_the_configured_sight() {
    for profile in ["ra2", "yuri"] {
        for (sight, lit) in [(0u16, 0), (6, 121), (10, 309), (11, 309), (13, 309)] {
            let mut session = BattleSession::new();
            let start = json!({
                "op": "start", "profileId": profile, "shroud": true,
                "width": 40, "height": 40, "blocked": [],
                "rules": {
                    "BuildingTypes": [["0", "CAAIRP"]],
                    "CAAIRP": [["Strength", "800"], ["NeedsEngineer", "yes"],
                               ["Sight", sight.to_string()]]
                },
                "types": {"1": "CAAIRP"},
                "units": [
                    {"id": 1, "side": 0, "kind": 2, "x": 15, "y": 15, "hp": 800},
                    {"id": 2, "side": 1, "kind": 1, "x": 35, "y": 35, "hp": 240}
                ]
            });
            let state = handle(&mut session, &start);
            assert!(matches!(state, BattleResponse::State { .. }), "{state:?}");
            assert_eq!(session.unit_meta[&1].sight, Some(sight));
            for layer in [
                session.vision.as_ref().unwrap(),
                &session.screen_sight.as_ref().unwrap().plane,
            ] {
                let count: u32 = layer.explored_bytes().iter().map(|b| b.count_ones()).sum();
                assert_eq!(count, lit, "{profile} sight {sight}");
                assert_eq!(layer.is_explored(19, 20), sight > 6);
                assert_eq!(layer.is_explored(25, 15), sight >= 10);
                assert!(!layer.is_explored(26, 15));
            }
        }
    }
}

#[test]
fn height_steps_are_applied_before_selecting_the_observation_ring() {
    let rings = ObserverRings::for_profile("yuri", 2000);
    assert_eq!(rings.elevated(5, 1999), 5);
    assert_eq!(rings.elevated(5, 2000), 5);
    assert_eq!(rings.elevated(5, 4000), 6);
    assert_eq!(rings.elevated(0, 4000), 0);
    assert_eq!(rings.ring(rings.elevated(10, 4000)), 10);
    assert_eq!(ObserverRings::default().elevated(9, 6000), 9);
}

#[test]
fn script_reveals_and_other_profiles_can_exceed_the_classic_observation_table() {
    let battle = super::super::Battle::new(40, 40, vec![], vec![false; 1600]);
    let rings = ObserverRings::for_profile("custom", 0);
    assert_eq!(rings.radius(&battle, 1, Some(13), 0), 13);
    let mut vision = VisionState::new(40, 40);
    vision.apply_effect(SightEffect::Reveal {
        x: 15,
        y: 15,
        radius: 13,
    });
    assert!(vision.is_explored(28, 15));
    assert!(!vision.is_explored(29, 15));
}

#[test]
fn temporary_weapon_disclosure_expires_without_erasing_later_exploration() {
    let mut plane = VisionState::new(10, 10);
    let first = plane.dto();
    assert!(plane.expose(44));
    assert!(plane.expose(45));
    assert!(!plane.expose(45));
    plane.invalidate_snapshot();
    let exposed = plane.dto();
    assert_ne!(first.bits, exposed.bits);
    assert!(plane.is_explored(4, 4) && plane.is_explored(5, 4));
    assert_eq!(plane.explored_bytes(), exposed.bits.packed());
    let mut ally = VisionState::new(10, 10);
    assert!(!ally.merge_explored_from(&plane));
    assert!(!ally.is_explored(4, 4));
    plane.refresh_from(&[SightSource::observer(4, 4, 0)]);
    plane.expire_fire();
    assert!(plane.is_explored(4, 4));
    assert!(!plane.is_explored(5, 4));
    assert_ne!(plane.dto().bits, exposed.bits);
    assert_eq!(exposed.bits.packed()[5] & 48, 48);
    assert!(plane.expose(72));
    plane.invalidate_snapshot();
    assert!(plane.hide_disk(2, 7, 1));
    assert!(!plane.is_explored(2, 7));
    assert!(plane.expose(72));
    plane.apply_effect(SightEffect::Reset);
    assert_eq!(plane.dto().bits, first.bits);
}

#[test]
fn physical_round_from_shroud_has_artwork_without_an_identifiable_launcher() {
    let mut body = shroud_start((2, 4), (8, 4), 2);
    body["rules"] = json!({
        "InfantryTypes":[["0","GUARD"],["1","GUNNER"]],
        "GUARD":[["Strength","100"],["Sight","2"]],
        "GUNNER":[["Strength","100"],["Primary","Cannon"],["Sight","9"]],
        "Cannon":[["Damage","1"],["Range","9"],["ROF","150"],["Warhead","Payload"],
                  ["Speed","18"],["Projectile","Shell"],["RevealOnFire","no"]],
        "Shell":[["Arcing","yes"]],
        "Payload":[["Verses","100%"]]
    });
    body["types"] = json!({"1":"GUARD","2":"GUNNER"});
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let battle = session.battle.as_mut().unwrap();
    battle.set_campaign(true);
    battle.script_attack(1, &[2], 1);
    let mut launched = false;
    for _ in 0..30 {
        let BattleResponse::State {
            units,
            shots,
            impacts,
            ..
        } = session.step(3, &[])
        else {
            panic!()
        };
        assert!(shots.is_empty());
        assert!(units.iter().all(|u| u.id != 2));
        let batch = session.round_batch();
        assert!(batch.weapon_cues().next().is_none());
        assert!(batch.visible.is_empty());
        for launch in batch.masked_launches() {
            let (shot, name) = (launch.shot, launch.type_id);
            assert!(!launch.muzzle);
            assert!(name.eq_ignore_ascii_case("GUNNER"));
            assert!(shot.flight > 0);
            assert_eq!(shot.to, 0);
            assert!(!launched);
            launched = true;
        }
        if let Some(hit) = impacts.as_ref().and_then(|hits| hits.first()) {
            assert_eq!(hit.from, 0);
            assert_eq!(hit.to, 1);
            assert!(launched);
            return;
        }
    }
    panic!("the shot never landed");
}

#[test]
fn visible_muzzle_facing_a_dark_cell_remains_local_to_its_shooter() {
    let mut body = shroud_start((2, 4), (8, 4), 2);
    body["rules"] = json!({
        "InfantryTypes":[["0","GUARD"],["1","GUNNER"]],
        "GUARD":[["Strength","100"],["Sight","2"]],
        "GUNNER":[["Strength","100"],["Primary","Cannon"],["Sight","9"]],
        "Cannon":[["Damage","1"],["Range","9"],["ROF","150"],["Warhead","Payload"],
                  ["Speed","18"],["Projectile","Shell"],["RevealOnFire","no"]],
        "Shell":[["Arcing","yes"]],
        "Payload":[["Verses","100%"]]
    });
    body["types"] = json!({"1":"GUNNER","2":"GUARD"});
    body["rules"]["GUNNER"][2] = json!(["Sight", "2"]);
    let mut session = BattleSession::new();
    assert!(matches!(
        handle(&mut session, &body),
        BattleResponse::State { .. }
    ));
    let battle = session.battle.as_mut().unwrap();
    battle.set_campaign(true);
    battle.script_attack(0, &[1], 2);
    for _ in 0..30 {
        let BattleResponse::State { units, shots, .. } = session.step(1, &[]) else {
            panic!()
        };
        assert!(shots.is_empty());
        assert!(units.iter().all(|u| u.id != 2));
        let batch = session.round_batch();
        if let Some(release) = batch.masked_launches().next() {
            assert!(release.muzzle);
            assert_eq!(release.shot.from, 1);
            assert_eq!(release.shot.to, 0);
            return;
        }
    }
    panic!("the visible shooter did not animate");
}

#[test]
fn weapon_disclosure_tracks_visible_target_without_disclosing_a_hidden_controller() {
    for reveal in [false, true] {
        let mut body = shroud_start((2, 4), (8, 4), 2);
        body["rules"] = json!({
            "InfantryTypes":[["0","SOLDIER"],["1","CAPTOR"]],
            "SOLDIER":[["Strength","100"],["Sight","2"]],
            "CAPTOR":[["Strength","100"],["Primary","Link"],["Sight","9"]],
            "Link":[["Damage","1"],["Range","9"],["ROF","150"],["Warhead","Wave"],
                    ["RevealOnFire", if reveal {"yes"} else {"no"}]],
            "Wave":[["MindControl","yes"],["Verses","100%"]]
        });
        body["types"] = json!({"1":"SOLDIER","2":"CAPTOR","3":"SOLDIER"});
        body["units"].as_array_mut().unwrap().push(json!(
            {"id":3, "side":0,"kind":0,"x":1,"y":4,"hp":100,"sight":2}
        ));
        let mut session = BattleSession::new();
        assert!(matches!(
            handle(&mut session, &body),
            BattleResponse::State { .. }
        ));
        assert!(session.visible_body(2).is_none());
        let battle = session.battle.as_mut().unwrap();
        battle.set_campaign(true);
        assert_eq!(battle.control_load(2).unwrap().capacity, 1);
        battle.script_attack(1, &[2], 1);
        for _ in 0..100 {
            battle.tick();
            if battle.is_controlled(1) {
                break;
            }
        }
        assert!(battle.is_controlled(1));
        session.refresh_session_vision();
        assert_eq!(
            session.visible_control_markers().next(),
            Some((reveal.then_some(2), 1, 0))
        );
        assert_eq!(session.visible_control_links().count(), usize::from(reveal));
        let mut ports = std::collections::HashMap::new();
        let arc = session
            .control_arcs(&[], Some(3), &mut ports)
            .next()
            .unwrap();
        assert_eq!(arc.start.visible_id, reveal.then_some(2));
        assert_eq!(arc.end.visible_id, Some(1));
        assert_eq!(session.control_arcs(&[], None, &mut ports).count(), 0);
        assert_eq!(session.control_arcs(&[], Some(0), &mut ports).count(), 0);
        assert_eq!(session.control_arcs(&[1], Some(0), &mut ports).count(), 1);
        assert_eq!(session.control_arcs(&[1], None, &mut ports).count(), 0);
        assert_eq!(session.control_arcs(&[2], None, &mut ports).count(), 1);
        assert_eq!(
            session
                .screen_sight
                .as_ref()
                .unwrap()
                .plane
                .is_explored(8, 4),
            reveal
        );
        let battle = session.battle.as_mut().unwrap();
        while battle.tick_count() < 122 {
            battle.tick();
        }
        session.refresh_session_vision();
        assert!(session.visible_body(2).is_none());
        assert_eq!(session.visible_control_markers().next().unwrap().0, None);
        assert!(
            !session
                .screen_sight
                .as_ref()
                .unwrap()
                .plane
                .is_explored(8, 4)
        );
    }
}

#[test]
fn shroud_hides_enemy_and_rejects_attack_until_revealed() {
    let mut session = BattleSession::new();
    // Sight 1 around (1,1) cannot reach enemy at (10,8).
    let started = handle(&mut session, &shroud_start((1, 1), (10, 8), 1));
    let BattleResponse::State { units, vision, .. } = &started else {
        panic!("expected state, got {started:?}");
    };
    assert!(vision.is_some());
    assert!(units.iter().any(|u| u.id == 1));
    assert!(units.iter().all(|u| u.id != 2));
    assert_eq!(
        handle(
            &mut session,
            &json!({"op": "attack", "ids": [1], "target": 2})
        ),
        BattleResponse::error("invalid_request")
    );

    // Walk into range: sight 2 from (8,7) covers (10,8) (dx²+dy²=5 <= 2²+1).
    assert!(matches!(
        handle(
            &mut session,
            &json!({"op": "move", "ids": [1], "x": 8, "y": 7})
        ),
        BattleResponse::State { .. }
    ));
    // Movement is async in sim; place a fresh session with player already adjacent.
    let mut near = BattleSession::new();
    let visible = handle(&mut near, &shroud_start((8, 7), (10, 8), 2));
    let BattleResponse::State { units, .. } = &visible else {
        panic!("expected state, got {visible:?}");
    };
    assert!(units.iter().any(|u| u.id == 2));
    assert!(matches!(
        handle(&mut near, &json!({"op": "attack", "ids": [1], "target": 2})),
        BattleResponse::State { .. }
    ));
}

#[test]
fn paint_disk_radius_zero_is_centre_only() {
    let mut vision = VisionState::new(5, 5);
    vision.apply_effect(SightEffect::Reveal {
        x: 2,
        y: 2,
        radius: 0,
    });
    assert!(vision.is_explored(2, 2));
    for (x, y) in [
        (1, 2),
        (3, 2),
        (2, 1),
        (2, 3),
        (1, 1),
        (3, 3),
        (1, 3),
        (3, 1),
    ] {
        assert!(!vision.is_explored(x, y), "r=0 must not cover ({x},{y})");
    }
}

#[test]
fn paint_disk_radius_one_keeps_eight_neighbours() {
    let mut vision = VisionState::new(5, 5);
    vision.apply_effect(SightEffect::Reveal {
        x: 2,
        y: 2,
        radius: 1,
    });
    for (x, y) in [
        (2, 2),
        (1, 2),
        (3, 2),
        (2, 1),
        (2, 3),
        (1, 1),
        (3, 1),
        (1, 3),
        (3, 3),
    ] {
        assert!(vision.is_explored(x, y), "r=1 must cover ({x},{y})");
    }
    assert!(!vision.is_explored(0, 2));
    assert!(!vision.is_explored(4, 2));
    assert!(!vision.is_explored(2, 0));
    assert!(!vision.is_explored(2, 4));
}

#[test]
fn paint_disk_radius_four_is_round_not_square() {
    let mut vision = VisionState::new(11, 11);
    let cx = 5;
    let cy = 5;
    vision.apply_effect(SightEffect::Reveal {
        x: cx,
        y: cy,
        radius: 4,
    });
    // Orthogonal extent and soft corner stay in (r²+1=17).
    assert!(vision.is_explored(cx + 4, cy));
    assert!(vision.is_explored(cx + 4, cy + 1));
    assert!(vision.is_explored(cx + 3, cy + 2));
    // Bounding-box corner and (4,2) fall outside the Euclidean disk.
    assert!(!vision.is_explored(cx + 4, cy + 4));
    assert!(!vision.is_explored(cx + 4, cy + 2));
    assert!(!vision.is_explored(cx + 3, cy + 3));
}

#[test]
fn paint_disk_clips_at_map_edge() {
    let mut vision = VisionState::new(4, 3);
    vision.apply_effect(SightEffect::Reveal {
        x: 0,
        y: 0,
        radius: 2,
    });
    assert!(vision.is_explored(0, 0));
    assert!(vision.is_explored(2, 0));
    assert!(vision.is_explored(0, 2));
    // (2,2): 4+4=8 > 2²+1=5 → outside disk even before clip.
    assert!(!vision.is_explored(2, 2));
    // Negative / beyond-map cells stay false via is_explored.
    assert!(!vision.is_explored(-1, 0));
    assert!(!vision.is_explored(0, -1));
    assert!(!vision.is_explored(4, 0));
    assert!(!vision.is_explored(0, 3));
}

#[test]
fn paint_disk_off_map_negative_centre_still_covers_intersection() {
    let mut vision = VisionState::new(4, 4);
    vision.apply_effect(SightEffect::Reveal {
        x: -1,
        y: -1,
        radius: 1,
    });
    // Only (0,0) is on-map and inside r=1 (dx=dy=1 → 2 <= 2).
    assert!(vision.is_explored(0, 0));
    assert!(!vision.is_explored(1, 0));
    assert!(!vision.is_explored(0, 1));
    assert!(!vision.is_explored(1, 1));
}

#[test]
fn paint_disk_multicell_building_uses_each_footprint_cell() {
    let mut vision = VisionState::new(12, 12);
    vision.refresh_from(&[SightSource {
        x: 3,
        y: 3,
        radius: 1,
        footprint_w: 2,
        footprint_h: 2,
    }]);
    // Footprint cells and their 8-neighbourhoods.
    assert!(vision.is_explored(3, 3));
    assert!(vision.is_explored(4, 4));
    assert!(vision.is_explored(5, 4));
    assert!(vision.is_explored(4, 5));
    // Outside the union of the four r=1 disks.
    assert!(!vision.is_explored(1, 3));
    assert!(!vision.is_explored(6, 3));
    assert!(!vision.is_explored(3, 6));
}

#[test]
fn paint_disk_oversized_radius_does_not_panic_and_fills_map() {
    let mut vision = VisionState::new(3, 2);
    vision.apply_effect(SightEffect::Reveal {
        x: 1,
        y: 0,
        radius: i32::MAX,
    });
    assert!(all_explored(&vision, true));
    // Negative oversized radius clamps to 0 → centre only after reset.
    vision.apply_effect(SightEffect::Reset);
    assert!(all_explored(&vision, false));
    vision.apply_effect(SightEffect::Reveal {
        x: 1,
        y: 1,
        radius: i32::MIN,
    });
    assert!(vision.is_explored(1, 1));
    assert!(!vision.is_explored(0, 1));
    assert!(!vision.is_explored(2, 1));
}

#[test]
fn reveal_all_and_reset_still_toggle_whole_map() {
    let mut vision = VisionState::new(4, 3);
    vision.apply_effect(SightEffect::RevealAll);
    assert!(all_explored(&vision, true));
    let rev = vision.revision();
    vision.apply_effect(SightEffect::Reset);
    assert!(all_explored(&vision, false));
    assert!(vision.revision() > rev);
}

#[test]
fn explored_cells_persist_after_unit_leaves() {
    let mut vision = VisionState::new(8, 6);
    vision.refresh_from(&[SightSource {
        x: 2,
        y: 2,
        radius: 1,
        footprint_w: 1,
        footprint_h: 1,
    }]);
    assert!(vision.is_explored(2, 2));
    assert!(vision.is_explored(3, 2));
    let rev = vision.revision();
    // "Leave": refresh from a far cell only — prior cells stay explored.
    vision.refresh_from(&[SightSource {
        x: 7,
        y: 5,
        radius: 0,
        footprint_w: 1,
        footprint_h: 1,
    }]);
    assert!(vision.is_explored(2, 2));
    assert!(vision.is_explored(3, 2));
    assert!(vision.is_explored(7, 5));
    assert!(vision.revision() > rev);
}

#[test]
fn story_reveal_and_hide_adjust_explored_and_revision() {
    let mut vision = VisionState::new(5, 5);
    assert_eq!(vision.revision(), 0);
    vision.apply_effect(SightEffect::Reveal {
        x: 2,
        y: 2,
        radius: 1,
    });
    assert!(vision.is_explored(2, 2));
    assert!(vision.is_explored(3, 2));
    assert!(!vision.is_explored(0, 0));
    let after_reveal = vision.revision();
    assert!(after_reveal > 0);

    vision.apply_effect(SightEffect::Hide {
        x: 2,
        y: 2,
        radius: 1,
    });
    assert!(!vision.is_explored(2, 2));
    assert!(vision.revision() > after_reveal);

    vision.apply_effect(SightEffect::RevealAll);
    assert!(all_explored(&vision, true));
    vision.apply_effect(SightEffect::Reset);
    assert!(all_explored(&vision, false));
}

#[test]
fn bits_are_row_major_lsb_first_standard_base64() {
    let mut vision = VisionState::new(3, 2);
    // Explore only (0,0) and (2,1) → indices 0 and 5.
    vision.apply_effect(SightEffect::Reveal {
        x: 0,
        y: 0,
        radius: 0,
    });
    vision.apply_effect(SightEffect::Reveal {
        x: 2,
        y: 1,
        radius: 0,
    });
    let dto = vision.dto();
    let cells = decode_bits(&dto.bits, 6);
    assert!(cells[0]);
    assert!(!cells[1]);
    assert!(cells[5]);
    // 3×2 → 6 bits → 1 byte; rem=6 so high bits 6..7 must stay 0.
    let raw = base64::engine::general_purpose::STANDARD
        .decode(dto.bits.as_bytes())
        .unwrap();
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0] & 0b1100_0000, 0);
}

#[test]
fn building_footprint_extends_reveal() {
    let mut vision = VisionState::new(10, 10);
    vision.refresh_from(&[SightSource {
        x: 1,
        y: 1,
        radius: 0,
        footprint_w: 3,
        footprint_h: 2,
    }]);
    assert!(vision.is_explored(1, 1));
    assert!(vision.is_explored(3, 2));
    assert!(!vision.is_explored(4, 1));
}

#[test]
fn ally_side_shares_live_sight_enemy_does_not() {
    assert!(shares_live_sight(0));
    assert!(shares_live_sight(2));
    assert!(!shares_live_sight(1));
}

#[test]
fn default_off_omits_vision_field() {
    let mut session = BattleSession::new();
    let started = handle(
        &mut session,
        &json!({
            "op": "start",
            "profileId": "ra2",
            "width": 8,
            "height": 6,
            "blocked": [],
            "units": [
                {"id": 1, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
                {"id": 2, "side": 1, "kind": 0, "x": 6, "y": 4, "hp": 100}
            ]
        }),
    );
    let BattleResponse::State { vision, units, .. } = started else {
        panic!("expected state, got {started:?}");
    };
    assert!(vision.is_none());
    assert_eq!(units.len(), 2);
}

#[test]
fn revision_stable_when_refresh_adds_nothing() {
    let mut vision = VisionState::new(4, 4);
    vision.refresh_from(&[SightSource {
        x: 1,
        y: 1,
        radius: 1,
        footprint_w: 1,
        footprint_h: 1,
    }]);
    let rev = vision.revision();
    let bits = vision.dto().bits;
    vision.refresh_from(&[SightSource {
        x: 1,
        y: 1,
        radius: 1,
        footprint_w: 1,
        footprint_h: 1,
    }]);
    assert_eq!(vision.revision(), rev);
    assert_eq!(vision.dto().bits, bits);
    assert_eq!(vision.dto().revision, rev);
}

#[test]
fn shared_vision_merge_unions_explored() {
    let mut a = VisionState::new(4, 4);
    let mut b = VisionState::new(4, 4);
    a.apply_effect(SightEffect::Reveal {
        x: 0,
        y: 0,
        radius: 0,
    });
    b.apply_effect(SightEffect::Reveal {
        x: 3,
        y: 3,
        radius: 0,
    });
    assert!(a.merge_explored_from(&b));
    assert!(a.is_explored(0, 0));
    assert!(a.is_explored(3, 3));
    let rev = a.revision();
    assert!(!a.merge_explored_from(&b));
    assert_eq!(a.revision(), rev);
}

#[test]
fn hide_disk_clears_explored_cells() {
    let mut vision = VisionState::new(5, 5);
    vision.apply_effect(SightEffect::RevealAll);
    assert!(vision.hide_disk(2, 2, 0));
    assert!(!vision.is_explored(2, 2));
}

#[test]
fn vision_bank_per_side_no_cross_leak() {
    let mut bank = VisionBank::new(6, 6);
    bank.ensure(0).apply_effect(SightEffect::Reveal {
        x: 1,
        y: 1,
        radius: 0,
    });
    bank.ensure(1).apply_effect(SightEffect::Reveal {
        x: 4,
        y: 4,
        radius: 0,
    });
    assert!(bank.get(0).unwrap().is_explored(1, 1));
    assert!(!bank.get(0).unwrap().is_explored(4, 4));
    assert!(bank.get(1).unwrap().is_explored(4, 4));
    assert!(!bank.get(1).unwrap().is_explored(1, 1));
}

#[test]
fn reveal_building_paints_footprint_and_sight() {
    let mut vision = VisionState::new(10, 10);
    vision.reveal_building(2, 2, 2, 2, 0);
    assert!(vision.is_explored(2, 2));
    assert!(vision.is_explored(3, 3));
    assert!(!vision.is_explored(5, 5));
    let mut bank = VisionBank::new(10, 10);
    assert!(bank.reveal_building_for(0, 4, 4, 1, 1, 1));
    assert!(bank.get(0).unwrap().is_explored(4, 4));
    assert!(bank.get(0).unwrap().is_explored(5, 4));
}

#[test]
fn vision_bank_sync_shared_unions_both_ways() {
    let mut bank = VisionBank::new(5, 5);
    bank.ensure(0).apply_effect(SightEffect::Reveal {
        x: 0,
        y: 0,
        radius: 0,
    });
    bank.ensure(2).apply_effect(SightEffect::Reveal {
        x: 4,
        y: 4,
        radius: 0,
    });
    assert!(bank.sync_shared(0, &[0, 2]));
    assert!(bank.get(0).unwrap().is_explored(0, 0));
    assert!(bank.get(0).unwrap().is_explored(4, 4));
    assert!(bank.get(2).unwrap().is_explored(0, 0));
    assert!(bank.get(2).unwrap().is_explored(4, 4));
    // Idempotent — no revision churn when already synced.
    let rev = bank.get(0).unwrap().revision();
    assert!(!bank.sync_shared(0, &[0, 2]));
    assert_eq!(bank.get(0).unwrap().revision(), rev);
}

#[test]
fn bump_does_not_allocate_base64() {
    let mut vision = VisionState::new(8, 8);
    vision.apply_effect(SightEffect::Reveal {
        x: 2,
        y: 2,
        radius: 1,
    });
    // Paint bumped revision; dto is the first encode site.
    assert!(vision.revision() > 0);
    let bits = vision.dto().bits;
    assert!(!bits.is_empty());
    assert_eq!(vision.dto().bits, bits);
}

#[test]
fn span_paint_matches_cellwise_across_radii_and_edges() {
    let cases = [
        (5, 5, 2, 2, 0, true),
        (5, 5, 2, 2, 1, true),
        (11, 11, 5, 5, 4, true),
        (4, 3, 0, 0, 2, true),
        (4, 4, -1, -1, 1, true),
        (6, 6, 1, 1, 3, true),
        (8, 5, 7, 4, 2, true),
        (3, 2, 1, 0, i32::MAX, true),
        (7, 7, 3, 3, 2, false),
        (9, 4, 0, 2, 5, false),
    ];
    for (w, h, cx, cy, radius, value) in cases {
        let mut fast = VisionState::new(w, h);
        let mut slow = VisionState::new(w, h);
        if !value {
            // Seed explored so clear has something to flip.
            fast.set_all(true);
            slow.set_all(true);
        }
        let a = fast.paint_disk(cx, cy, radius, value);
        let b = slow.paint_disk_cellwise(cx, cy, radius, value);
        assert_eq!(a, b, "changed flag w={w} h={h} c=({cx},{cy}) r={radius}");
        assert_eq!(
            fast.explored.bytes, slow.explored.bytes,
            "bits w={w} h={h} c=({cx},{cy}) r={radius} value={value}"
        );
    }
}

#[test]
fn published_sight_is_shared_until_a_change_and_text_is_lazy() {
    let mut state = VisionState::new(128, 91);
    let sources = [SightSource {
        x: 44,
        y: 18,
        radius: 5,
        footprint_w: 2,
        footprint_h: 3,
    }];
    state.refresh_from(&sources);
    let first = state.dto();
    state.refresh_from(&sources);
    assert!(Arc::ptr_eq(&first.bits.0, &state.dto().bits.0));
    assert!(first.bits.0.encoded.get().is_none());
    let held = first.bits.packed().to_vec();
    assert!(state.hide_disk(44, 18, 2));
    assert_ne!(state.dto().bits.packed(), held);
    state.refresh_from(&sources);
    assert_eq!(state.dto().bits.packed(), held);
    assert!(!Arc::ptr_eq(&first.bits.0, &state.dto().bits.0));
    assert_eq!(first.bits.packed(), held);
    assert_eq!(
        serde_json::to_value(&first).unwrap()["bits"],
        encode_explored_bytes(&held)
    );
}

#[test]
fn changed_source_shape_reordered_and_recovered_after_reset() {
    let mut state = VisionState::new(40, 40);
    let a = SightSource {
        x: 6,
        y: 4,
        radius: 1,
        footprint_w: 1,
        footprint_h: 1,
    };
    let b = SightSource { x: 22, ..a };
    state.refresh_from(&[a, b]);
    let wider = SightSource {
        footprint_w: 6,
        ..a
    };
    state.refresh_from(&[b, wider]);
    assert!(state.is_explored(12, 4));
    state.apply_effect(SightEffect::Reset);
    assert!(!state.is_explored(12, 4));
    state.refresh_from(&[b, wider]);
    assert!(state.is_explored(12, 4));
    assert!(state.is_explored(23, 4));
}

#[test]
fn stationary_refresh_skips_revision_after_full_disk() {
    let source = SightSource {
        x: 4,
        y: 4,
        radius: 3,
        footprint_w: 1,
        footprint_h: 1,
    };
    let mut vision = VisionState::new(12, 12);
    vision.refresh_from(&[source]);
    let rev = vision.revision();
    let bits = vision.explored.bytes.clone();
    // Unmoved source: span OR sees all bits set → no revision churn.
    for _ in 0..8 {
        vision.refresh_from(&[source]);
    }
    assert_eq!(vision.revision(), rev);
    assert_eq!(vision.explored.bytes, bits);
}

#[test]
fn reshroud_then_stationary_source_re_reveals() {
    let source = SightSource {
        x: 5,
        y: 5,
        radius: 2,
        footprint_w: 1,
        footprint_h: 1,
    };
    let mut vision = VisionState::new(12, 12);
    vision.refresh_from(&[source]);
    assert!(vision.is_explored(5, 5));
    assert!(vision.is_explored(7, 5));
    // Gap-style clear must not freeze fog as permanently lit.
    assert!(vision.hide_disk(5, 5, 2));
    assert!(!vision.is_explored(5, 5));
    assert!(!vision.is_explored(7, 5));
    let rev = vision.revision();
    vision.refresh_from(&[source]);
    assert!(vision.is_explored(5, 5));
    assert!(vision.is_explored(7, 5));
    assert!(vision.revision() > rev);
}

#[test]
fn whole_map_footprints_survive_hide_and_reset() {
    let mut vision = VisionState::new(37, 29);
    let giant = SightSource {
        x: -1,
        y: -1,
        radius: 0,
        footprint_w: i32::MAX,
        footprint_h: i32::MAX,
    };
    vision.refresh_from(&[giant]);
    assert!(vision.explored.known_full);
    assert!(vision.explored.all_eq(true));
    let revision = vision.revision();
    let moving = SightSource {
        x: 20,
        y: 15,
        radius: i32::from(u16::MAX),
        footprint_w: 1,
        footprint_h: 1,
    };
    vision.refresh_from(&[moving]);
    assert_eq!(vision.revision(), revision);
    assert!(vision.hide_disk(8, 9, 1));
    assert!(!vision.is_explored(8, 9));
    vision.refresh_from(&[moving]);
    assert!(vision.explored.all_eq(true));
    vision.apply_effect(SightEffect::Reset);
    assert!(!vision.is_explored(8, 9));
    vision.refresh_from(&[moving]);
    assert!(vision.explored.all_eq(true));
}

#[test]
fn large_and_clipped_footprints_match_the_union_of_their_cells() {
    for (x, y, radius) in [
        (-4, -3, 1),
        (7, 9, 0),
        (-3, 3, 12),
        (24, 21, 20),
        (6, 4, 75),
    ] {
        let mut fast = VisionState::new(23, 19);
        let mut slow = VisionState::new(23, 19);
        fast.reveal_building(x, y, 7, 4, radius);
        for oy in 0..4 {
            for ox in 0..7 {
                slow.paint_disk_cellwise(x + ox, y + oy, radius, true);
            }
        }
        assert_eq!(fast.explored.bytes, slow.explored.bytes);
    }
}

#[test]
fn footprint_span_paint_matches_cellwise() {
    let mut fast = VisionState::new(14, 14);
    let mut slow = VisionState::new(14, 14);
    let source = SightSource {
        x: 3,
        y: 4,
        radius: 2,
        footprint_w: 3,
        footprint_h: 2,
    };
    assert_eq!(fast.paint_source(&source), {
        let mut changed = false;
        let radius = source.radius.max(0);
        let fw = source.footprint_w.max(1);
        let fh = source.footprint_h.max(1);
        for oy in 0..fh {
            for ox in 0..fw {
                let cx = source.x.saturating_add(ox);
                let cy = source.y.saturating_add(oy);
                if slow.paint_disk_cellwise(cx, cy, radius, true) {
                    changed = true;
                }
            }
        }
        changed
    });
    assert_eq!(fast.explored.bytes, slow.explored.bytes);
}

#[test]
fn shared_merge_and_hide_still_match_cellwise_seed() {
    let mut fast = VisionState::new(8, 8);
    let mut slow = VisionState::new(8, 8);
    for (cx, cy, r) in [(1, 1, 2), (6, 2, 1), (4, 5, 3)] {
        fast.paint_disk(cx, cy, r, true);
        slow.paint_disk_cellwise(cx, cy, r, true);
    }
    assert_eq!(fast.explored.bytes, slow.explored.bytes);
    fast.paint_disk(4, 5, 2, false);
    slow.paint_disk_cellwise(4, 5, 2, false);
    assert_eq!(fast.explored.bytes, slow.explored.bytes);
    let mut peer = VisionState::new(8, 8);
    peer.paint_disk_cellwise(0, 7, 1, true);
    assert_eq!(
        fast.merge_explored_from(&peer),
        slow.merge_explored_from(&peer)
    );
    assert_eq!(fast.explored.bytes, slow.explored.bytes);
}

fn broadcast_map(profile: &str, value: &str) -> BattleSession {
    broadcast_scenario(profile, value, false)
}

fn broadcast_scenario(profile: &str, value: &str, campaign: bool) -> BattleSession {
    let start = json!({
        "campaign":campaign,
        "op":"start", "profileId":profile, "width":48, "height":40, "blocked":[], "shroud":true,
        "rules":{
            "BuildingTypes":[["0","Beacon"],["1","Hidden"]],
            "Beacon":[["Strength","850"],["Sight","4"],["RevealToAll",value]],
            "Hidden":[["Strength","500"],["Sight","6"]],
            "VehicleTypes":[["0","Truck"]],
            "Truck":[["Strength","120"],["Sight","5"],["RevealToAll","yes"]]
        },
        "types":{"2":"Beacon","3":"Hidden","4":"Truck"},
        "units":[
            {"id":1,"side":0,"kind":0,"x":2,"y":2,"hp":100,"sight":1},
            {"id":2,"side":1,"kind":2,"x":16,"y":12,"hp":850},
            {"id":3,"side":1,"kind":2,"x":32,"y":24,"hp":500},
            {"id":4,"side":1,"kind":1,"x":20,"y":28,"hp":120}
        ]
    });
    let mut session = BattleSession::new();
    let state = handle(&mut session, &start);
    let BattleResponse::State { units, .. } = state else {
        panic!("{state:?}")
    };
    assert_eq!(units.iter().any(|u| u.id == 2), value == "yes");
    assert!(!units.iter().any(|u| matches!(u.id, 3 | 4)));
    session
}

#[test]
fn reveal_to_all_shares_one_observer_and_one_radar_announcement() {
    for profile in ["ra2", "yuri"] {
        let mut s = broadcast_map(profile, "yes");
        assert_eq!(
            s.drain_structure_announcements().collect::<Vec<_>>(),
            [(16, 12, 0)]
        );
        let b = s.battle.as_mut().unwrap();
        s.bindings.rebind_roster(b, s.rules.as_ref(), &s.unit_meta);
        s.refresh_session_vision();
        assert_eq!(s.drain_structure_announcements().count(), 0);
        let bank = s.bindings.vision_bank().unwrap();
        for layer in [
            s.vision.as_ref().unwrap(),
            &s.screen_sight.as_ref().unwrap().plane,
            bank.get(0).unwrap(),
            bank.get(1).unwrap(),
        ] {
            assert!(layer.is_explored(16, 12) && layer.is_explored(20, 12));
            assert!(!layer.is_explored(21, 12));
            assert!(!layer.is_explored(32, 24));
            assert!(!layer.is_explored(20, 28));
        }
        let mut hidden = broadcast_map(profile, "no");
        assert_eq!(hidden.drain_structure_announcements().count(), 0);
        assert!(!hidden.explored_cell(16, 12));
    }
}

#[test]
fn additional_campaign_control_does_not_grant_sight_or_post_an_alert() {
    let mut s = broadcast_map("yuri", "yes");
    drop(s.drain_structure_announcements());
    let b = s.battle.as_mut().unwrap();
    b.set_campaign(true);
    b.configure_mission_houses(Some(10), []);
    b.set_mission_controlled_houses([20]);
    b.assign_mission_house(2, 20);
    assert!(b.player_controls(2));
    s.vision.as_mut().unwrap().apply_effect(SightEffect::Reset);
    s.screen_sight
        .as_mut()
        .unwrap()
        .plane
        .apply_effect(SightEffect::Reset);
    s.bindings.apply_side_sight(0, false);
    s.refresh_session_vision();
    assert!(!s.explored_cell(16, 12));
    assert!(!s.screen_sight.as_ref().unwrap().plane.is_explored(16, 12));
    assert!(
        !s.bindings
            .vision_bank()
            .unwrap()
            .get(0)
            .unwrap()
            .is_explored(16, 12)
    );
    assert_eq!(s.drain_structure_announcements().count(), 0);
    s.battle.as_mut().unwrap().assign_mission_house(2, 30);
    s.refresh_session_vision();
    assert!(s.explored_cell(16, 12));
    assert_eq!(s.drain_structure_announcements().count(), 1);
}

#[test]
fn reveal_to_all_waits_for_completion_and_retires_without_erasing_exploration() {
    let mut s = broadcast_map("yuri", "yes");
    drop(s.drain_structure_announcements());
    assert!(s.battle.as_mut().unwrap().begin_buildup_for(2, 2));
    let clear = |s: &mut BattleSession| {
        s.vision.as_mut().unwrap().apply_effect(SightEffect::Reset);
        s.screen_sight
            .as_mut()
            .unwrap()
            .plane
            .apply_effect(SightEffect::Reset);
        s.bindings.apply_side_sight(1, false);
    };
    clear(&mut s);
    for age in 0..=2 {
        if age != 0 {
            s.battle.as_mut().unwrap().tick();
        }
        s.refresh_session_vision();
        assert_eq!(s.explored_cell(16, 12), age == 2);
        assert_eq!(
            s.screen_sight.as_ref().unwrap().plane.is_explored(16, 12),
            age == 2
        );
    }
    assert_eq!(
        s.drain_structure_announcements().collect::<Vec<_>>(),
        [(16, 12, 2)]
    );
    clear(&mut s);
    s.refresh_session_vision();
    assert!(s.explored_cell(16, 12));
    assert!(
        s.bindings
            .vision_bank()
            .unwrap()
            .get(1)
            .unwrap()
            .is_explored(16, 12)
    );
    assert_eq!(s.drain_structure_announcements().count(), 0);

    s.battle.as_mut().unwrap().set_campaign(true);
    assert_eq!(s.battle.as_mut().unwrap().scenario_transfer(&[2], 0), [2]);
    s.refresh_session_vision();
    assert_eq!(s.drain_structure_announcements().count(), 0);
    assert_eq!(s.battle.as_mut().unwrap().scenario_transfer(&[2], 1), [2]);
    s.refresh_session_vision();
    assert_eq!(s.drain_structure_announcements().count(), 1);
    assert!(s.battle.as_mut().unwrap().power_destroy(2, 0));
    s.refresh_session_vision();
    assert!(s.explored_cell(16, 12));
    clear(&mut s);
    s.refresh_session_vision();
    assert!(!s.explored_cell(16, 12));
    assert!(!s.screen_sight.as_ref().unwrap().plane.is_explored(16, 12));
}

#[test]
fn authored_mission_beacons_are_visible_without_an_opening_ping() {
    for profile in ["ra2", "yuri"] {
        let mut s = broadcast_scenario(profile, "yes", true);
        assert_eq!(s.drain_structure_announcements().count(), 0);
        assert!(s.explored_cell(16, 12));
        assert!(!s.explored_cell(32, 24));
        s.refresh_session_vision();
        assert_eq!(s.drain_structure_announcements().count(), 0);
    }
}

#[test]
fn hidden_observers_use_owner_sight_links_without_admitting_a_unit() {
    for profile in ["ra2", "yuri"] {
        for (country, ally, broadcast, disable, expected) in [
            ("Active", "PlayerA", "no", false, true),
            ("Active", "PlayerA", "no", true, false),
            ("Active", "", "no", false, false),
            ("Active", "", "yes", false, true),
            ("Passive", "PlayerA", "yes", false, false),
        ] {
            let mut session = BattleSession::new();
            let mut start = json!({
                "op":"start", "profileId":profile, "shroud":true, "campaign":true,
                "width":40, "height":40, "blocked":[],
                "units":[
                    {"id":1,"side":0,"kind":0,"x":2,"y":2,"hp":100,"sight":1},
                    {"id":2,"side":1,"kind":0,"x":38,"y":38,"hp":100,"sight":1}
                ],
                "rules":{
                    "General":[["AllyReveal","no"]],
                    "BuildingTypes":[["0","Observer"]],
                    "Observer":[["Strength","1"],["InvisibleInGame","yes"],["Sight","10"],["RevealToAll",broadcast]],
                    "Countries":[["0","Active"],["1","Passive"]],
                    "Passive":[["MultiplayPassive","yes"]]
                },
                "scenario":{"Basic":[["Player","PlayerA"]],"Houses":[["0","PlayerA"],["1","Other"]],
                    "PlayerA":[["Country","Active"]],"Other":[["Country",country],["Allies",ally]]},
                "hiddenSites":[{"origin":[18,18],"owner":"Other","foundation":[1,1],"type_id":"Observer","source_row":0}]
            });
            if disable {
                start["rules"]["AudioVisual"] = json!([["AllyReveal", "no"]]);
            }
            let state = handle(&mut session, &start);
            assert!(matches!(state, BattleResponse::State { .. }), "{state:?}");
            for layer in [
                session.vision.as_ref().unwrap(),
                &session.screen_sight.as_ref().unwrap().plane,
            ] {
                assert_eq!(
                    layer.is_explored(18, 18),
                    expected,
                    "{profile} {country} {ally} {broadcast} {disable}"
                );
                assert_eq!(layer.is_explored(28, 18), expected);
                assert!(!layer.is_explored(29, 18));
            }
        }
    }
}
