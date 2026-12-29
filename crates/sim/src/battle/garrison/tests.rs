use super::door::dist_to_rect;
use super::*;
use crate::battle::{KIND_INFANTRY, KIND_TANK, SIDE_ENEMY, Unit, default_hp};
use alloc::{vec, vec::Vec};

/// Drain paced door evacuate until empty or `budget` ticks.
fn drain_door_evac(b: &mut Battle, shelter: u32, budget: u32) {
    for _ in 0..budget {
        if b.shelter_cargo_count(shelter) == 0 {
            return;
        }
        b.tick = b.tick.saturating_add(1);
        b.tick_garrisons();
    }
}

fn quarters_building(cap: u8, fire: bool, red: u8) -> Quarters {
    Quarters {
        capacity: cap,
        can_fire: fire,
        red_percent: red,
        ..Quarters::default()
    }
}

fn quarters_map(cap: u8, fire: bool, red: u8) -> Quarters {
    Quarters {
        capacity: cap,
        can_fire: fire,
        red_percent: red,
        map_garrison: true,
        ..Quarters::default()
    }
}

fn quarters_occupier(range_cells: i32, damage: i32) -> Quarters {
    Quarters {
        occupier: true,
        weapon: Some(WeaponSpec {
            targets: 1,
            range_256: range_cells.saturating_mul(256),
            damage,
            rof: 8,
            verses: [1000; 11],
        }),
        ..Quarters::default()
    }
}

/// Next unused unit id (legal positive id that does not collide).
fn next_free_id(units: &[Unit]) -> u32 {
    let mut id = units
        .iter()
        .map(|u| u.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    if id == 0 {
        id = 1;
    }
    while units.iter().any(|u| u.id == id) {
        id = id.saturating_add(1);
        if id == 0 {
            id = 1;
        }
    }
    id
}

/// Far corner cell free of existing footprints (8×8 skirmish map).
fn far_free_cell(units: &[Unit]) -> (i32, i32) {
    const CANDIDATES: [(i32, i32); 4] = [(7, 7), (0, 7), (7, 0), (0, 0)];
    for &(x, y) in &CANDIDATES {
        if !units.iter().any(|u| u.x == x && u.y == y) {
            return (x, y);
        }
    }
    for y in (0..8).rev() {
        for x in (0..8).rev() {
            if !units.iter().any(|u| u.x == x && u.y == y) {
                return (x, y);
            }
        }
    }
    (7, 7)
}

/// Living player + enemy so `Battle::new` does not set an immediate winner.
fn ensure_skirmish_sides(units: &mut Vec<Unit>) {
    let mut has_player = false;
    let mut has_enemy = false;
    for u in units.iter() {
        if u.hp <= 0 {
            continue;
        }
        match u.side {
            SIDE_PLAYER => has_player = true,
            SIDE_ENEMY => has_enemy = true,
            _ => {}
        }
    }
    if !has_enemy {
        let (x, y) = far_free_cell(units);
        let id = next_free_id(units);
        units.push(Unit {
            id,
            side: SIDE_ENEMY,
            x,
            y,
            hp: default_hp(KIND_INFANTRY),
            kind: KIND_INFANTRY,
        });
    }
    if !has_player {
        let (x, y) = far_free_cell(units);
        let id = next_free_id(units);
        units.push(Unit {
            id,
            side: SIDE_PLAYER,
            x,
            y,
            hp: default_hp(KIND_INFANTRY),
            kind: KIND_INFANTRY,
        });
    }
}

fn open_battle(mut units: Vec<Unit>) -> Battle {
    ensure_skirmish_sides(&mut units);
    let w = 8;
    let h = 8;
    let b = Battle::new(w, h, units, vec![false; (w * h) as usize]);
    assert!(
        b.winner().is_none(),
        "open_battle must keep both skirmish sides alive"
    );
    b
}

#[test]
fn configure_and_is_shelter() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 3,
            y: 3,
            hp: default_hp(KIND_BASE),
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 3,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(5, true, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 12)));
    assert!(b.is_shelter(1));
    assert!(!b.is_shelter(2));
}

#[test]
fn garrison_rejects_capacity_overflow_without_mutation() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(1, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(!b.garrison(&[2, 3], 1));
    assert!(b.agents[b.index_of(2).unwrap()].garrison_target.is_none());
    assert!(b.agents[b.index_of(3).unwrap()].garrison_target.is_none());
}

#[test]
fn adjacent_garrison_embarks_and_claims_neutral() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, true, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 15)));
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    let bi = b.index_of(1).unwrap();
    assert_eq!(b.units[bi].side, SIDE_PLAYER);
    assert!(b.is_carried(2));
    assert_eq!(b.shelter_cargo_count(1), 1);
}

#[test]
fn several_occupants_generate_one_claim_and_one_departure() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 4,
            y: 3,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, true, 25)));
    for id in [2, 3] {
        assert!(b.configure_quarters(id, quarters_occupier(5, 15)));
        assert!(b.garrison(&[id], 1));
        b.tick_garrisons();
    }
    assert_eq!(b.shelter_cargo_count(1), 2);
    assert!(b.evacuate(1));
    drain_door_evac(&mut b, 1, 8);
    let changes = b
        .drain_garrison_cues()
        .map(|c| (c.side, c.entering))
        .collect::<Vec<_>>();
    assert_eq!(changes, [(SIDE_PLAYER, true), (SIDE_PLAYER, false)]);
    assert!(b.drain_garrison_cues().next().is_none());
}

#[test]
fn evacuate_restores_neutral_when_space() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    b.set_campaign(true);
    b.configure_mission_houses(Some(4), []);
    b.assign_mission_house(1, 7);
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert_eq!(
        b.mission_house(1),
        Some(4),
        "the building belongs to its guests"
    );
    let first = b.drain_garrison_cues().collect::<Vec<_>>();
    assert_eq!(
        first,
        [GarrisonCue {
            tick: 0,
            building: 1,
            side: SIDE_PLAYER,
            entering: true,
            x: 3,
            y: 4
        }]
    );
    assert!(b.evacuate(1));
    assert!(b.drain_garrison_cues().next().is_none());
    assert!(b.is_carried(2), "normal evacuate arms; exit on tick");
    drain_door_evac(&mut b, 1, 8);
    let bi = b.index_of(1).unwrap();
    assert_eq!(b.units[bi].side, SIDE_NEUTRAL);
    assert_eq!(b.mission_house(1), Some(7));
    assert!(!b.is_carried(2));
    let exit = b.drain_garrison_cues().collect::<Vec<_>>();
    assert_eq!(
        exit,
        [GarrisonCue {
            tick: b.tick_count(),
            building: 1,
            side: SIDE_PLAYER,
            entering: false,
            x: 4,
            y: 4
        }]
    );
    assert!(b.drain_garrison_cues().next().is_none());
    assert_eq!(b.units[b.index_of(2).unwrap()].side, SIDE_PLAYER);
}

#[test]
fn evacuate_prefers_south_ring_not_behind_building() {
    // 1×1 shelter at (4,4). South-first door is (5,5).
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_body_turn(2, 0));
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert!(b.is_carried(2));
    assert!(b.evacuate(1));
    drain_door_evac(&mut b, 1, 8);
    let ui = b.index_of(2).unwrap();
    let (x, y) = (b.units[ui].x, b.units[ui].y);
    // Door cell (5,5) or one outward clear step — never the north ring.
    assert!(
        y >= 4,
        "evacuee must not prefer the north/behind ring, got {x},{y}"
    );
    assert!(
        dist_to_rect(x, y, 4, 4, 1, 1) >= 1,
        "must leave the footprint, got {x},{y}"
    );
    if let Some(body) = b.agents[ui].body {
        assert_ne!(body.yaw32, 0, "evacuee faces outward from shelter");
    }
}

#[test]
fn rejects_vehicle_and_enemy_house() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_ENEMY,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_TANK,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(5, false, 25)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(!b.garrison(&[2], 1));
    assert!(!b.garrison(&[3], 1));
}

#[test]
fn scenario_evict_unloads_shelter_spares_vehicle_and_gates() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 1,
            y: 1,
            hp: 200,
            kind: KIND_TANK,
        },
        Unit {
            id: 4,
            side: SIDE_PLAYER,
            x: 0,
            y: 1,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert!(b.is_carried(2));
    assert!(b.board(&[(4, 1)], 3, 4, 1));
    assert!(
        b.is_carried(4),
        "adjacent vehicle cargo embarks immediately"
    );

    // Non-campaign leaves both cargos alone.
    assert!(b.scenario_evict(&[1, 3, 1, 99]).is_empty());
    assert!(b.is_carried(2));
    assert!(b.is_carried(4));

    b.set_campaign(true);
    let hit = b.scenario_evict(&[3, 1, 1, 99, 3]);
    assert_eq!(hit, vec![1], "only shelter ids; sorted dedup");
    assert!(b.is_carried(2), "script evict arms paced door exit");
    drain_door_evac(&mut b, 1, 8);
    assert!(!b.is_carried(2));
    // Door unload lands on the shared perimeter cell → re-garrison stays adjacent.
    let bi = b.index_of(1).unwrap();
    assert_eq!(b.units[bi].side, SIDE_NEUTRAL);
    assert!(b.is_carried(4), "vehicle transport untouched");

    // Ordinary evacuate still requires a player-owned loaded shelter.
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert!(b.is_carried(2));
    let bi = b.index_of(1).unwrap();
    assert_eq!(b.units[bi].side, SIDE_PLAYER);
    b.units[bi].side = SIDE_NEUTRAL;
    assert!(!b.evacuate(1), "player evacuate stays side-gated");
    assert!(b.is_carried(2));

    // scenario_evict does not gate on shelter side; ended campaign rejects even with cargo.
    b.end_campaign(SIDE_PLAYER);
    assert!(b.scenario_evict(&[1]).is_empty());
    assert!(b.is_carried(2), "ended campaign rejects evict");
    assert!(b.is_carried(4), "vehicle cargo still spared");
}

#[test]
fn can_garrison_matches_static_admission_and_cancel_clears_approach() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 1,
            y: 1,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.can_garrison(&[2], 1));
    assert!(b.garrison(&[2], 1));
    let ui = b.index_of(2).unwrap();
    assert_eq!(b.agents[ui].garrison_target, Some(1));
    b.cancel_garrison(&[2]);
    let ui = b.index_of(2).unwrap();
    assert!(b.agents[ui].garrison_target.is_none());
    assert!(!b.is_carried(2));
}

#[test]
fn sold_fort_releases_existing_ids_from_one_exit_for_either_sale_path() {
    for campaign in [false, true] {
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 2,
                y: 3,
                hp: 80,
                kind: KIND_INFANTRY,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                x: 2,
                y: 4,
                hp: 92,
                kind: KIND_INFANTRY,
            },
            Unit {
                id: 3,
                side: SIDE_PLAYER,
                x: 3,
                y: 3,
                hp: 800,
                kind: KIND_BASE,
            },
            Unit {
                id: 4,
                side: SIDE_ENEMY,
                x: 7,
                y: 7,
                hp: 800,
                kind: KIND_BASE,
            },
        ]);
        b.set_campaign(campaign);
        assert!(b.reserve_structure(3, 2, 2));
        assert!(b.configure_quarters(
            3,
            Quarters {
                map_garrison: false,
                ..quarters_building(2, true, 25)
            }
        ));
        for id in [1, 2] {
            assert!(b.configure_quarters(id, quarters_occupier(5, 10)));
        }
        assert!(b.garrison(&[1, 2], 3));
        b.tick_garrisons();
        assert_eq!(b.shelter_cargo_count(3), 2);
        assert!(!b.is_temporary_garrison(3));
        if campaign {
            assert_eq!(b.scenario_sell(&[3, 3]), [3]);
        } else {
            assert!(b.scenario_sell(&[3]).is_empty());
            assert_eq!(b.sell_owned_structures(SIDE_PLAYER, &[3, 3, 4]), [3]);
            assert!(b.scenario_sell(&[4]).is_empty());
        }
        let exits: Vec<_> = b.drain_shelter_exits().collect();
        assert_eq!(exits.len(), 2);
        assert!(exits.iter().all(|&(_, x, y)| (x, y) == (5, 5)));
        for (id, hp) in [(1, 80), (2, 92)] {
            assert!(!b.is_carried(id));
            assert_eq!(b.units[b.index_of(id).unwrap()].hp, hp);
        }
        assert!(b.index_of(3).is_none());
        assert!(b.index_of(4).is_some());
    }
}

#[test]
fn map_garrison_red_auto_evac_faction_bunker_keeps_owner() {
    // TechLevel=-1 map shelter: red HP auto-evac → neutral.
    let mut map = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(map.configure_quarters(1, quarters_map(3, false, 25)));
    assert!(map.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(map.garrison(&[2], 1));
    map.tick_garrisons();
    assert!(map.is_carried(2));
    let bi = map.index_of(1).unwrap();
    map.units[bi].hp = 200; // 200/800 = 25% → at red
    map.tick_garrisons();
    assert!(!map.is_carried(2));
    let bi = map.index_of(1).unwrap();
    assert_eq!(map.units[bi].side, SIDE_NEUTRAL);

    // Faction bunker (not map_garrison): empty keeps player owner; red does not auto-evac.
    let mut bunker = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(bunker.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(bunker.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(bunker.garrison(&[2], 1));
    bunker.tick_garrisons();
    assert!(bunker.is_carried(2));
    let bi = bunker.index_of(1).unwrap();
    bunker.units[bi].hp = 200;
    bunker.tick_garrisons();
    assert!(bunker.is_carried(2), "faction bunker skips red auto-evac");
    assert!(bunker.evacuate(1));
    drain_door_evac(&mut bunker, 1, 8);
    let bi = bunker.index_of(1).unwrap();
    assert_eq!(
        bunker.units[bi].side, SIDE_PLAYER,
        "faction bunker keeps owner"
    );
}

#[test]
fn first_occupant_side_gates_admission_and_embark() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert!(b.is_carried(2));
    // Campaign cargo side rewrite: first occupant becomes enemy → reject joiners.
    b.set_campaign(true);
    assert_eq!(b.scenario_cargo(&[2], Some(SIDE_ENEMY)), vec![2]);
    assert!(!b.can_garrison(&[3], 1));
    assert!(!b.garrison(&[3], 1));
    assert!(!b.is_carried(3));
}

#[test]
fn shelter_death_clears_cargo_and_pending_approach() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert!(b.is_carried(2));
    assert!(b.garrison(&[3], 1));
    let ui = b.index_of(3).unwrap();
    assert_eq!(b.agents[ui].garrison_target, Some(1));
    // Destroy shelter: cargo culled with the building.
    let bi = b.index_of(1).unwrap();
    b.units[bi].hp = 0;
    b.cull_dead();
    b.cull_passengers();
    assert!(!b.is_carried(2));
    assert!(b.index_of(1).is_none());
    // Pending approach target vanished → tick clears reservation.
    b.tick_garrisons();
    if let Some(ui) = b.index_of(3) {
        assert!(b.agents[ui].garrison_target.is_none());
    }
}

#[test]
fn script_garrison_non_player_embarks_and_claims_neutral() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    assert!(b.configure_quarters(1, quarters_building(3, true, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 15)));
    // Player path still rejects enemy occupants.
    assert!(!b.can_garrison(&[2], 1));
    assert!(!b.garrison(&[2], 1));
    assert!(b.script_garrison_ok(2, 1));
    assert!(b.script_garrison(2, 1));
    assert_eq!(b.garrison_target_of(2), Some(1));
    b.tick_garrisons();
    let bi = b.index_of(1).unwrap();
    assert_eq!(b.units[bi].side, SIDE_ENEMY);
    assert!(b.is_carried(2));
    assert_eq!(b.shelter_cargo_count(1), 1);
}

#[test]
fn script_garrison_rejects_enemy_house_building_for_player_side_mismatch() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_ENEMY,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_ENEMY,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    assert!(b.configure_quarters(1, quarters_building(5, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    // Player APIs reject enemy shelters; script admits same-side enemy only.
    assert!(!b.can_garrison(&[2], 1));
    assert!(!b.script_garrison_ok(2, 1));
    assert!(b.script_garrison_ok(3, 1));
    assert!(b.script_garrison(3, 1));
    b.tick_garrisons();
    assert!(b.is_carried(3));
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_ENEMY);
}

#[test]
fn script_garrison_capacity_counts_reservations() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_ENEMY,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    assert!(b.configure_quarters(1, quarters_building(1, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.script_garrison(2, 1));
    assert!(!b.script_garrison_ok(3, 1), "reservation fills capacity");
    assert!(!b.script_garrison(3, 1));
    assert!(b.garrison_target_of(3).is_none());
}

#[test]
fn strict_default_off_matches_ra2_loose_admission() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.begin_buildup(1, 8));
    assert!(b.buildup(1).is_some());
    b.set_garrison_sale_pending(1, true);
    assert!(!b.can_garrison(&[2], 1));
    b.set_garrison_sale_pending(1, false);
    // Default (RA2): buildup does not block garrison.
    assert!(b.can_garrison(&[2], 1));
    assert!(b.garrison(&[2], 1));
    assert_eq!(b.garrison_target_of(2), Some(1));
}

#[test]
fn strict_blocks_buildup_until_ready_player_and_script() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_ENEMY,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    b.set_strict_garrison(true);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.begin_buildup(1, 3));
    assert!(!b.can_garrison(&[2], 1));
    assert!(!b.garrison(&[2], 1));
    assert!(!b.script_garrison_ok(3, 1));
    assert!(!b.script_garrison(3, 1));
    // Advance past buildup window (start+total inclusive still building).
    for _ in 0..4 {
        b.tick = b.tick.saturating_add(1);
    }
    assert!(b.buildup(1).is_none());
    assert!(b.can_garrison(&[2], 1));
    assert!(b.script_garrison_ok(3, 1));
    assert!(b.garrison(&[2], 1));
    assert_eq!(b.garrison_target_of(2), Some(1));
}

#[test]
fn strict_center_playable_vs_anchor_fallback() {
    // 4×4 footprint at (2,2) → center (3,3). Anchor (2,2) stays playable alone.
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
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
            side: SIDE_ENEMY,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    b.set_strict_garrison(true);
    assert!(b.configure_quarters(1, quarters_building(5, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));

    let mut mask = vec![false; 64];
    mask[2 * 8 + 2] = true; // anchor only
    assert!(b.set_playable(mask));

    // No footprint → center falls back to anchor → admit.
    assert!(b.can_garrison(&[2], 1));
    assert!(b.script_garrison_ok(3, 1));

    assert!(b.reserve_structure(1, 4, 4));
    let bi = b.index_of(1).unwrap();
    assert_eq!(b.shelter_center_cell(bi), (3, 3));
    // Center (3,3) outside playable → reject; anchor alone is not enough.
    assert!(!b.can_garrison(&[2], 1));
    assert!(!b.script_garrison_ok(3, 1));

    // Restore center playable → both paths agree again.
    let mut ok = vec![false; 64];
    ok[2 * 8 + 2] = true;
    ok[3 * 8 + 3] = true;
    // set_playable only at tick 0 — already tick 0.
    assert!(b.set_playable(ok));
    assert!(b.can_garrison(&[2], 1));
    assert!(b.script_garrison_ok(3, 1));
}

#[test]
fn strict_arrival_cancels_when_buildup_starts() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_strict_garrison(true);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2], 1));
    assert_eq!(b.garrison_target_of(2), Some(1));
    // Approach in flight: shelter enters buildup → arrival recheck clears.
    assert!(b.begin_buildup(1, 8));
    b.tick_garrisons();
    assert!(b.garrison_target_of(2).is_none());
    assert!(!b.is_carried(2));
}

#[test]
fn loose_mode_ignores_unplayable_center() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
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
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.reserve_structure(1, 4, 4));
    let mut mask = vec![false; 64];
    mask[2 * 8 + 2] = true; // anchor only; center (3,3) unplayable
    assert!(b.set_playable(mask));
    // Strict off (RA2): playable gate not applied.
    assert!(b.can_garrison(&[2], 1));
    assert!(b.garrison(&[2], 1));
}

#[test]
fn campaign_garrison_enter_then_owner_on_claim_and_restore() {
    use crate::battle::CampaignEvent;
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));

    // Order only — no embark yet.
    assert!(b.garrison(&[2], 1));
    assert!(b.campaign_events().is_empty());
    b.tick_garrisons();
    assert_eq!(
        b.campaign_events(),
        &[
            CampaignEvent::Enter {
                target: 1,
                actor: 2
            },
            CampaignEvent::OwnerChanged { id: 1 },
        ]
    );
    b.clear_campaign_events();

    // Second occupant: Enter only (house already player).
    assert!(b.garrison(&[3], 1));
    b.tick_garrisons();
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Enter {
            target: 1,
            actor: 3
        }]
    );
    b.clear_campaign_events();

    assert!(b.evacuate(1));
    assert!(b.campaign_events().is_empty(), "arm only — no restore yet");
    drain_door_evac(&mut b, 1, 16);
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::OwnerChanged { id: 1 }],
        "last exit restores neutral"
    );
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_NEUTRAL);
}

#[test]
fn campaign_garrison_same_owner_first_claim_skips_owner_changed() {
    use crate::battle::CampaignEvent;
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Enter {
            target: 1,
            actor: 2
        }],
        "same-house bunker claim must not OwnerChanged"
    );
    b.clear_campaign_events();
    assert!(b.evacuate(1));
    drain_door_evac(&mut b, 1, 8);
    assert!(
        b.campaign_events().is_empty(),
        "faction bunker keeps owner — no restore event"
    );
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_PLAYER);
}

#[test]
fn campaign_garrison_reject_and_cancel_emit_nothing() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 1,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    assert!(b.configure_quarters(1, quarters_building(1, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(!b.garrison(&[2, 3], 1), "capacity reject");
    assert!(b.campaign_events().is_empty());
    assert!(b.garrison(&[2], 1));
    assert!(b.campaign_events().is_empty(), "approach only");
    b.cancel_garrison(&[2]);
    assert!(b.campaign_events().is_empty());
    assert!(!b.is_carried(2));
}

#[test]
fn non_campaign_garrison_emits_no_lifecycle_events() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert!(b.is_carried(2));
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_PLAYER);
    assert!(b.campaign_events().is_empty());
    assert!(b.evacuate(1));
    drain_door_evac(&mut b, 1, 8);
    assert!(b.campaign_events().is_empty());
}

#[test]
fn normal_evacuate_releases_group_at_one_door() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2, 3], 1));
    b.tick_garrisons();
    assert_eq!(b.shelter_cargo_count(1), 2);
    assert!(b.evacuate(1));
    b.tick_garrisons();
    assert_eq!(b.shelter_cargo_count(1), 0);
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_NEUTRAL);
    let exits: Vec<_> = b.drain_shelter_exits().collect();
    assert_eq!(exits.len(), 2);
    for (id, x, y) in exits {
        assert_eq!((x, y), (5, 5));
        let u = b.units[b.index_of(id).unwrap()];
        assert_eq!(chebyshev(u.x, u.y, x, y), 1);
        assert_ne!((u.x, u.y), (4, 4));
    }
}

#[test]
fn damage_releases_both_sides_from_one_door_before_and_after_culling() {
    for side in [SIDE_PLAYER, SIDE_ENEMY] {
        for (hp, culled) in [(200, false), (0, false), (0, true)] {
            let mut units = vec![Unit {
                id: 6,
                side,
                x: 5,
                y: 5,
                hp: 800,
                kind: KIND_BASE,
            }];
            for id in 1..=5 {
                units.push(Unit {
                    id,
                    side,
                    x: 4,
                    y: id as i32 + 2,
                    hp: 80,
                    kind: KIND_INFANTRY,
                });
            }
            units.push(Unit {
                id: 7,
                side: if side == SIDE_PLAYER {
                    SIDE_ENEMY
                } else {
                    SIDE_PLAYER
                },
                x: 14,
                y: 14,
                hp: 100,
                kind: KIND_INFANTRY,
            });
            units.sort_by_key(|u| u.id);
            let mut b = Battle::new(16, 16, units, vec![false; 256]);
            b.set_campaign(true);
            assert!(b.reserve_structure(6, 3, 3));
            assert!(b.configure_quarters(6, quarters_map(5, false, 25)));
            for id in 1..=5 {
                assert!(b.configure(
                    id,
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
                assert!(b.configure_locomotor(id, crate::battle::LocomotorKind::Foot));
                assert!(b.configure_motion(id, 100));
                assert!(b.configure_quarters(id, quarters_occupier(5, 10)));
                b.embark_at(b.index_of(id).unwrap(), 1, 6, true);
            }
            b.clear_campaign_events();
            b.units[0].hp = hp;
            if culled {
                b.cull_dead();
                b.cull_passengers();
            } else {
                b.tick();
            }
            assert_eq!(b.shelter_cargo_count(6), 0);
            assert_eq!(b.index_of(6).is_none(), hp == 0);
            if hp == 0 {
                assert!(
                    !b.campaign_events()
                        .contains(&crate::battle::CampaignEvent::OwnerChanged { id: 6 })
                );
            } else {
                assert_eq!(b.units[b.index_of(6).unwrap()].side, SIDE_NEUTRAL);
            }
            let exits: Vec<_> = b.drain_shelter_exits().collect();
            assert_eq!(exits.len(), 5);
            let mut destinations = Vec::new();
            for (id, x, y) in exits {
                assert_eq!((x, y), (8, 8));
                let ui = b.index_of(id).unwrap();
                let u = b.units[ui];
                assert_eq!((u.side, u.hp), (side, 80));
                assert!(b.stride_ticks(id) > 1);
                assert_eq!(b.object_center(id), Some([8 * 256, 8 * 256, 0]));
                assert_eq!(chebyshev(u.x, u.y, x, y), 1);
                assert_ne!(dist_to_rect(u.x, u.y, 5, 5, 3, 3), 0);
                let spot = (u.x, u.y, b.unit_sub_cell(id));
                assert!(!destinations.contains(&spot));
                destinations.push(spot);
            }
            for _ in 0..40 {
                b.tick();
            }
            for id in 1..=5 {
                assert_eq!(b.stride_ticks(id), 0);
                assert_ne!(b.object_center(id), Some([8 * 256, 8 * 256, 0]));
            }
        }
    }
}

#[test]
fn emergency_exit_tries_the_east_wall_before_the_south_wall() {
    let mut b = open_battle(vec![]);
    let first = |b: &mut Battle| door::first_free_ring(b, 2, 2, 3, 3, MOBILITY_LAND);
    assert_eq!(first(&mut b), Some((5, 5)));
    for y in (1..=5).rev() {
        assert_eq!(first(&mut b), Some((5, y)));
        let cell = b.cell_index(5, y).unwrap();
        b.blocked[cell] = true;
    }
    assert_eq!(first(&mut b), Some((4, 5)));
    b.blocked.fill(true);
    assert_eq!(first(&mut b), None);
}

#[test]
fn trapped_party_survives_together_and_keeps_every_receiver() {
    for health in [0, 200] {
        let mut b = surrounded_door(health);
        let cell = b.cell_index(8, 8).unwrap();
        let mut ids = Vec::new();
        let all: Vec<_> = (1..=10).collect();
        assert_eq!(b.shelter_cargo_count(11), 0);
        let exits: Vec<_> = b.drain_shelter_exits().collect();
        assert_eq!(exits.len(), 10);
        assert!(exits.iter().all(|&(_, x, y)| (x, y) == (8, 8)));
        for rebuild in [false, true] {
            if rebuild {
                b.occ_dirty = true;
                b.ensure_occupancy();
            }
            b.collect_layers_at_cell(8, 8, &mut ids);
            assert_eq!(ids, all);
            assert_eq!(b.crowded_door(cell).len(), 5);
            assert_eq!(b.occ_subs.sub_slots(8, 8).unwrap().occupied_count(), 5);
        }
        let stamp = b.sync_stamp();
        b.door_crowds.get_mut(&cell).unwrap().reverse();
        assert_ne!(stamp, b.sync_stamp());
        b.detonate_power(
            SIDE_ENEMY,
            12,
            (8, 8),
            crate::combat::debris::Blast {
                damage: 10,
                spread_256: 256,
                edge_1000: 1000,
                verses: [1000; 11],
                ..Default::default()
            },
            Default::default(),
        );
        for &id in &ids {
            assert_eq!(b.units[b.index_of(id).unwrap()].hp, 70, "id={id}");
        }
        b.power_crush_at(8, 8, 12, 12);
        b.cull_dead();
        b.collect_layers_at_cell(8, 8, &mut ids);
        assert!(ids.is_empty());
        assert!(b.door_crowds.is_empty());
    }
}

#[test]
fn leaving_the_threshold_frees_only_the_departing_soldiers_spot() {
    let mut b = surrounded_door(200);
    let cell = b.cell_index(8, 8).unwrap();
    b.blocked.fill(false);
    let mut ids = Vec::new();
    for (id, expected) in [(1, 4), (10, 3)] {
        assert_eq!(b.order_move(&[id], 12, 8, false), 1);
        for _ in 0..100 {
            b.tick();
            let u = b.units[b.index_of(id).unwrap()];
            if (u.x, u.y) != (8, 8) {
                break;
            }
        }
        b.collect_layers_at_cell(8, 8, &mut ids);
        assert!(!ids.contains(&id));
        assert_eq!(ids.len(), 5 + expected);
        assert_eq!(b.crowded_door(cell).len(), expected);
        assert_eq!(b.occ_subs.sub_slots(8, 8).unwrap().occupied_count(), 5);
    }
}

fn surrounded_door(health: i32) -> Battle {
    let mut units: Vec<_> = (1..=10)
        .map(|id| Unit {
            id,
            side: SIDE_PLAYER,
            x: 4,
            y: id as i32 + 1,
            hp: 80,
            kind: KIND_INFANTRY,
        })
        .collect();
    units.push(Unit {
        id: 11,
        side: SIDE_PLAYER,
        x: 5,
        y: 5,
        hp: 800,
        kind: KIND_BASE,
    });
    units.push(Unit {
        id: 12,
        side: SIDE_ENEMY,
        x: 14,
        y: 14,
        hp: 100,
        kind: KIND_TANK,
    });
    let mut b = Battle::new(16, 16, units, vec![false; 256]);
    b.set_campaign(true);
    assert!(b.reserve_structure(11, 3, 3));
    assert!(b.configure_quarters(11, quarters_map(10, false, 25)));
    for id in 1..=10 {
        assert!(b.configure(
            id,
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
        assert!(b.configure_locomotor(id, crate::battle::LocomotorKind::Foot));
        assert!(b.configure_motion(id, 100));
        assert!(b.configure_quarters(id, quarters_occupier(5, 10)));
        b.embark_at(b.index_of(id).unwrap(), 1, 11, true);
    }
    for x in 7..=9 {
        for y in 7..=9 {
            if (x, y) != (8, 8) && (x, y) != (7, 7) {
                let cell = b.cell_index(x, y).unwrap();
                b.blocked[cell] = true;
            }
        }
    }
    b.units[0].hp = health;
    b.tick();
    b
}

#[test]
fn approach_follows_center_bearing_instead_of_the_exit() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 7,
            y: 2,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.reserve_structure(1, 2, 2));
    assert!(b.garrison(&[2], 1));
    let ui = b.index_of(2).unwrap();
    let Order::Move { x, y } = b.agents[ui].order else {
        panic!("expected Move to the near edge");
    };
    assert_eq!((x, y), (4, 3), "keep the bearing of the center row");
    assert_eq!(
        b.garrison_display_cell(2),
        Some((2, 2)),
        "display aims at shelter interior, not the door path cell"
    );
    assert_ne!((x, y), (2, 2), "path and display stay separate");
}

#[test]
fn display_cell_shared_across_batch_cancel_block_and_death() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 2,
            y: 2,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 0,
            y: 1,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_PLAYER,
            x: 7,
            y: 0,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(5, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(4, quarters_occupier(5, 10)));
    assert!(b.reserve_structure(1, 4, 4));
    let center = b.shelter_center_cell(b.index_of(1).unwrap());
    assert_eq!(center, (3, 3));

    assert!(b.garrison(&[2, 3], 1));
    assert_eq!(b.garrison_display_cell(2), Some(center));
    assert_eq!(b.garrison_display_cell(3), Some(center));
    // Approaches can reach different edges while sharing a display target.
    let p2 = match b.agents[b.index_of(2).unwrap()].order {
        Order::Move { x, y } => (x, y),
        _ => panic!("expected approach Move"),
    };
    let p3 = match b.agents[b.index_of(3).unwrap()].order {
        Order::Move { x, y } => (x, y),
        _ => panic!("expected approach Move"),
    };
    assert_ne!(p2, center, "path stays on the perimeter / door");
    assert_ne!(p3, center, "path stays on the perimeter / door");

    // Cancel one applicant — the other keeps the interior aim.
    b.cancel_garrison(&[2]);
    assert!(b.garrison_display_cell(2).is_none());
    assert_eq!(b.garrison_display_cell(3), Some(center));

    // Blocked approach still holds the display aim while Move is pending.
    assert!(b.garrison(&[4], 1));
    assert_eq!(b.garrison_display_cell(4), Some(center));
    let ui = b.index_of(4).unwrap();
    assert!(matches!(b.agents[ui].order, Order::Move { .. }));

    // Shelter death drops display without waiting for embark.
    let bi = b.index_of(1).unwrap();
    b.units[bi].hp = 0;
    assert!(b.garrison_display_cell(3).is_none());
    assert!(b.garrison_display_cell(4).is_none());
    b.cull_dead();
    b.tick_garrisons();
    assert!(b.garrison_target_of(3).is_none());
    assert!(b.garrison_target_of(4).is_none());
}

#[test]
fn adjacent_idle_still_exposes_display_cell() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2], 1));
    let ui = b.index_of(2).unwrap();
    assert!(matches!(b.agents[ui].order, Order::Idle));
    assert_eq!(
        b.garrison_display_cell(2),
        Some((4, 4)),
        "adjacent wait still aims the overlay at the interior"
    );
    assert_eq!(
        b.player_order_target(2),
        None,
        "sim Move overlay stays edge-free"
    );
}

#[test]
fn group_exit_restores_neutral_once() {
    use crate::battle::CampaignEvent;
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2, 3], 1));
    b.tick_garrisons();
    assert_eq!(b.shelter_cargo_count(1), 2);
    b.clear_campaign_events();
    assert!(b.evacuate(1));
    assert_eq!(
        b.shelter_cargo_count(1),
        2,
        "arm only — first exit on next door tick"
    );
    b.tick_garrisons();
    assert_eq!(b.shelter_cargo_count(1), 0);
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_NEUTRAL);
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::OwnerChanged { id: 1 }],
        "last exit restores neutral after occupants left"
    );
    b.tick_garrisons();
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::OwnerChanged { id: 1 }]
    );
}

#[test]
fn blocked_door_retries_the_group_when_cleared() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2, 3], 1));
    b.tick_garrisons();
    let blocker = b.units.iter().position(|u| u.id != 1).unwrap();
    let saved = b.units[blocker];
    b.units[blocker].x = 5;
    b.units[blocker].y = 5;
    b.occ_dirty = true;
    assert!(b.begin_shelter_exit(1));
    assert_eq!(b.shelter_cargo_count(1), 2);
    b.units[blocker] = saved;
    b.occ_dirty = true;
    b.tick += 1;
    b.tick_garrisons();
    assert_eq!(b.shelter_cargo_count(1), 0);
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_NEUTRAL);
}

#[test]
fn red_and_ordered_evacuation_release_the_group_once() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_map(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2, 3], 1));
    b.tick_garrisons();
    assert!(b.evacuate(1), "pace latch armed");
    assert_eq!(b.shelter_cargo_count(1), 2);
    let bi = b.index_of(1).unwrap();
    b.units[bi].hp = 200;
    b.tick_garrisons();
    assert_eq!(b.shelter_cargo_count(1), 0);
    assert_eq!(b.drain_shelter_exits().count(), 2);
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_NEUTRAL);
}

#[test]
fn scaled_adjacent_walks_inside_before_embark() {
    // Bound motion: adjacent does not vanish; real strides enter the footprint
    // first, soft-stacking the shelter mark, then embark.
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.reserve_structure(1, 1, 1));
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 100,
            targets: 1,
            range_256: 5 * 256,
            damage: 10,
            rof: 8,
            speed: 12,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_motion(2, 100));
    assert!(b.garrison(&[2], 1));
    let ui = b.index_of(2).unwrap();
    assert_eq!(
        b.agents[ui].order,
        Order::Move { x: 4, y: 4 },
        "scaled adjacent starts Move-Inside to center"
    );
    assert!(!b.is_carried(2), "must not embark on the order tick");
    b.tick_garrisons();
    assert!(!b.is_carried(2), "still outside after idle garrison tick");
    assert_eq!(b.garrison_display_cell(2), Some((4, 4)));

    let bi = b.index_of(1).unwrap();
    let shelter_mark = (bi as u32).saturating_add(1);
    let mut embarked = false;
    let mut saw_stride = false;
    let mut saw_soft = false;
    for _ in 0..64 {
        b.tick();
        if b.stride_ticks(2) > 0 {
            saw_stride = true;
        }
        if let Some(ui) = b.index_of(2)
            && b.on_shelter_footprint(ui, bi)
            && let Some(c) = b.cell_index(b.units[ui].x, b.units[ui].y)
            && b.occ_covered.get(&c).copied() == Some(shelter_mark)
        {
            saw_soft = true;
        }
        if b.is_carried(2) {
            embarked = true;
            break;
        }
    }
    assert!(saw_stride, "ingress must commit a real move stride");
    assert!(
        saw_soft,
        "shelter occupancy must soft-stack under the entrant"
    );
    assert!(embarked, "embark only after the landing stride finishes");
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_PLAYER);
    // Building mark restored after embark (no permanent pollution).
    let c = b.cell_index(4, 4).unwrap();
    let bi = b.index_of(1).unwrap();
    assert_eq!(
        b.layer_mark(c, MOBILITY_LAND),
        (bi as u32).saturating_add(1)
    );
    assert!(!b.occ_covered.contains_key(&c));
}

#[test]
fn a_group_contesting_the_last_seat_waits_outside_on_the_near_side() {
    for capacity in [1, 2] {
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_NEUTRAL,
                kind: KIND_BASE,
                x: 3,
                y: 3,
                hp: 800,
            },
            Unit {
                id: 2,
                side: SIDE_PLAYER,
                kind: KIND_INFANTRY,
                x: 2,
                y: 3,
                hp: 100,
            },
            Unit {
                id: 3,
                side: SIDE_PLAYER,
                kind: KIND_INFANTRY,
                x: 2,
                y: 4,
                hp: 100,
            },
            Unit {
                id: 4,
                side: SIDE_PLAYER,
                kind: KIND_INFANTRY,
                x: 2,
                y: 5,
                hp: 100,
            },
        ]);
        assert!(b.reserve_structure(1, 3, 3));
        assert!(b.configure_quarters(1, quarters_building(capacity, false, 25)));
        for id in 2..=4 {
            assert!(b.configure_quarters(id, quarters_occupier(5, 10)));
            assert!(b.configure(
                id,
                UnitSpec {
                    max_hp: 100,
                    targets: 0,
                    range_256: 0,
                    damage: 0,
                    rof: 0,
                    speed: if id == 2 { 4 } else { 8 },
                    armor: 0,
                    verses: [1000; 11],
                    secondary: None,
                }
            ));
            assert!(b.configure_locomotor(id, crate::battle::LocomotorKind::Foot));
            assert!(b.configure_motion(id, 100));
        }
        assert_eq!(b.order_group_target(vec![4, 3, 2], 1).len(), 3);
        for _ in 0..96 {
            b.tick();
            for id in u32::from(capacity) + 2..=4 {
                let u = b.units[b.index_of(id).expect("overflow must remain on the map")];
                assert_eq!(
                    (u.x, u.y),
                    (2, id as i32 + 1),
                    "waiting walker crossed a wall"
                );
            }
            if b.shelter_cargo_count(1) == u32::from(capacity) {
                break;
            }
        }
        assert_eq!(b.shelter_cargo_count(1), u32::from(capacity));
        b.tick();
        assert_eq!(b.garrison_target_of(4), None);
        assert!(b.is_carried(2));
    }
}

#[test]
fn scaled_ingress_cancel_ejects_and_destroys_clear() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.reserve_structure(1, 1, 1));
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 100,
            targets: 1,
            range_256: 1280,
            damage: 10,
            rof: 8,
            speed: 12,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    assert!(b.configure_motion(2, 100));
    assert!(b.configure_motion(3, 100));
    assert!(b.garrison(&[2, 3], 1));
    b.tick_garrisons();
    // Drive unit 2 onto the footprint without the embark tick.
    for _ in 0..64 {
        if let Some(ui) = b.index_of(2) {
            b.agents[ui].move_cooldown = 0;
        }
        b.ensure_occupancy();
        b.resolve_movement();
        if b.index_of(2)
            .is_some_and(|ui| b.on_shelter_footprint(ui, b.index_of(1).unwrap()))
        {
            break;
        }
    }
    let ui = b.index_of(2).unwrap();
    assert!(
        b.on_shelter_footprint(ui, b.index_of(1).unwrap()),
        "setup: unit must stand on the shelter"
    );
    assert!(!b.is_carried(2));
    b.cancel_garrison(&[2]);
    assert!(b.garrison_target_of(2).is_none());
    let ui = b.index_of(2).unwrap();
    assert!(
        !b.on_shelter_footprint(ui, b.index_of(1).unwrap()),
        "cancel ejects off the footprint"
    );
    let c = b.cell_index(4, 4).unwrap();
    let bi = b.index_of(1).unwrap();
    assert_eq!(
        b.layer_mark(c, MOBILITY_LAND),
        (bi as u32).saturating_add(1),
        "shelter mark restored after eject"
    );

    // Peer still ingressing; shelter death clears its reservation.
    assert_eq!(b.garrison_target_of(3), Some(1));
    b.units[bi].hp = 0;
    b.cull_dead();
    b.tick_garrisons();
    assert!(b.garrison_target_of(3).is_none());
}

#[test]
fn occupied_firing_port_revisits_readiness_without_a_rotating_turret() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_ENEMY,
            x: 7,
            y: 7,
            hp: 300,
            kind: KIND_TANK,
        },
    ]);
    b.guard_aa_ticks = Some(1);
    assert!(b.configure_quarters(1, quarters_building(3, true, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    let i = b.index_of(1).unwrap();
    assert!(b.agents[i].turret.is_none());
    assert!(b.visit_mount(i, 3));
    b.note_turret_fire(i);
    b.tick += 1;
    assert!(b.visit_mount(i, 3));
    b.tick += 1;
    assert!(!b.visit_mount(i, 3));
    b.tick += 1;
    assert!(b.visit_mount(i, 3));
    b.clear_occupy_fire(i);
    assert_eq!(b.agents[i].scan.firing_at_id, 0);
}

#[test]
fn garrison_launch_captures_each_occupant_before_rotation() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 4,
            y: 3,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 7,
            y: 7,
            hp: 300,
            kind: KIND_TANK,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, true, 25)));
    for id in [2, 3] {
        assert!(b.configure_abilities(
            id,
            crate::battle::UnitAbilityBind {
                type_key: id as u16,
                ..Default::default()
            }
        ));
        let i = b.index_of(id).unwrap();
        b.agents[i].report_variant = 50 + id as u16;
        if id == 3 {
            b.abilities.rows[i].veteran.level = crate::battle::VeteranLevel::Elite;
        }
        assert!(b.configure_quarters(id, quarters_occupier(5, 10)));
        assert!(b.garrison(&[id], 1));
        b.tick_garrisons();
    }
    let shelter = b.index_of(1).unwrap();
    for key in [2, 3, 2] {
        b.agents[shelter].cooldown = 0;
        b.shot_buf.clear();
        b.collect_shot(shelter, 4, 7, 7);
        b.fire_collected_shots(0);
        let shot = b.shots()[0];
        assert_eq!(shot.from, 1);
        assert_eq!(shot.effect.report, Some((key, 50 + key)));
        assert_eq!(shot.effect.occupant_elite, Some(key == 3));
    }
    b.agents[shelter]
        .quarters
        .as_mut()
        .unwrap()
        .building_reports = true;
    b.agents[shelter].cooldown = 0;
    b.shot_buf.clear();
    b.collect_shot(shelter, 4, 7, 7);
    b.fire_collected_shots(0);
    let shot = b.shots()[0];
    assert_eq!(shot.effect.occupant_elite, None);
    assert_eq!(
        shot.effect.report,
        Some((
            b.abilities.rows[shelter].type_key,
            b.agents[shelter].report_variant
        ))
    );
}

#[test]
fn firing_ports_preserve_boarding_order_use_live_rank_and_share_one_reload() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 4,
            y: 3,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 7,
            y: 7,
            hp: 300,
            kind: KIND_TANK,
        },
    ]);
    let mut quarters = quarters_building(4, true, 25);
    quarters.occupy_rof_1000 = 1500;
    assert!(b.configure_quarters(1, quarters));
    b.configure_passenger_ports(1, &[[-30, 0, 0], [30, 0, 0], [0, 100, 0]]);
    let mut elite = quarters_occupier(5, 37).weapon.unwrap();
    elite.rof = 18;
    b.configure_elite_occupant(3, elite, Ballistics::default());
    for id in [2, 3] {
        assert!(b.configure_abilities(
            id,
            crate::battle::UnitAbilityBind {
                type_key: id as u16,
                ..Default::default()
            }
        ));
        let i = b.index_of(id).unwrap();
        if id == 3 {
            b.abilities.rows[i].veteran.level = crate::battle::VeteranLevel::Elite;
        }
        assert!(b.configure_quarters(id, quarters_occupier(5, 10)));
        assert!(b.garrison(&[id], 1));
        b.tick_garrisons();
    }
    let shelter = b.index_of(1).unwrap();
    for (offset, damage, delay) in [(-128, 10, 2), (128, 37, 6), (-128, 10, 2)] {
        b.agents[shelter].cooldown = 0;
        b.shot_buf.clear();
        b.collect_shot(shelter, 4, 7, 7);
        b.fire_collected_shots(0);
        let shot = b.shots()[0];
        assert_eq!(shot.effect.damage, damage);
        assert_eq!(b.agents[shelter].cooldown, delay);
        assert_eq!(
            shot.effect.projectile_position,
            Some([896 + offset, 896 - offset, 0])
        );
        assert_eq!(
            b.passengers().map(|(_, u)| u.id).collect::<Vec<_>>(),
            [2, 3]
        );
    }
    // The next seat exits first. The remaining occupant now has the
    // first muzzle, their own weapon, and an unshared reload.
    assert!(b.exit_passenger(1, 4, 3));
    let shelter = b.index_of(1).unwrap();
    let q = b.agents[shelter].quarters.as_ref().unwrap();
    assert_eq!((q.firing_port, q.firing_count), (0, 1));
    b.agents[shelter].cooldown = 0;
    b.shot_buf.clear();
    b.collect_shot(shelter, 4, 7, 7);
    b.fire_collected_shots(0);
    assert_eq!(b.shots()[0].effect.damage, 10);
    assert_eq!(b.agents[shelter].cooldown, 5);
}

#[test]
fn garrison_award_uses_the_current_fire_slot_and_announces_on_exit() {
    use crate::battle::{AbilityPulse, UnitAbilityBind, VeteranLevel};
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 4,
            y: 3,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 4,
            side: SIDE_ENEMY,
            x: 7,
            y: 7,
            hp: 100,
            kind: KIND_TANK,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, true, 25)));
    for (id, cost) in [(1, 500), (2, 100), (3, 100), (4, 300)] {
        assert!(b.configure_abilities(
            id,
            UnitAbilityBind {
                cost,
                trainable: false,
                ..Default::default()
            }
        ));
    }
    for id in [2, 3] {
        assert!(b.configure_quarters(id, quarters_occupier(5, 10)));
        assert!(b.garrison(&[id], 1));
        b.tick_garrisons();
        assert!(b.is_carried(id));
    }
    let shelter = b.index_of(1).unwrap();
    b.rotate_garrison(shelter);
    assert!(b.abilities_award_kill(1, 4));
    assert_eq!(b.veteran_level(1), Some(VeteranLevel::None));
    b.tick_abilities();
    assert!(
        !b.ability_pulses()
            .iter()
            .any(|p| matches!(p, AbilityPulse::Promoted { .. }))
    );
    assert!(b.evacuate(1));
    drain_door_evac(&mut b, 1, 8);
    assert_eq!(b.veteran_level(2), Some(VeteranLevel::None));
    assert_eq!(b.veteran_level(3), Some(VeteranLevel::Veteran));
    b.tick_abilities();
    assert!(b.ability_pulses().contains(&AbilityPulse::Promoted {
        id: 3,
        level: VeteranLevel::Veteran
    }));
}

#[test]
fn unbound_adjacent_still_embarks_immediately() {
    // scale==0 keeps the prior adjacent-embark contract for scripts / tests.
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, true, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 15)));
    assert!(b.garrison(&[2], 1));
    assert!(matches!(
        b.agents[b.index_of(2).unwrap()].order,
        Order::Idle
    ));
    b.tick_garrisons();
    assert!(b.is_carried(2));
}

#[test]
fn bound_multi_evacuate_walks_door_stride() {
    assert_door_stride(&[2, 3]);
}

#[test]
fn lone_infantry_also_steps_out_from_the_threshold() {
    assert_door_stride(&[2]);
}

fn assert_door_stride(ids: &[u32]) {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.reserve_structure(1, 1, 1));
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.configure_quarters(3, quarters_occupier(5, 10)));
    let spec = UnitSpec {
        max_hp: 100,
        targets: 1,
        range_256: 5 * 256,
        damage: 10,
        rof: 8,
        speed: 12,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    };
    assert!(b.configure(2, spec));
    assert!(b.configure(3, spec));
    assert!(b.configure_motion(2, 100));
    assert!(b.configure_motion(3, 100));
    assert!(b.garrison(ids, 1));
    for _ in 0..128 {
        if b.shelter_cargo_count(1) as usize == ids.len() {
            break;
        }
        for id in [2u32, 3] {
            if let Some(ui) = b.index_of(id) {
                b.agents[ui].move_cooldown = 0;
            }
        }
        b.ensure_occupancy();
        b.resolve_movement();
        b.tick_garrisons();
    }
    assert_eq!(b.shelter_cargo_count(1) as usize, ids.len());
    assert!(b.begin_shelter_exit(1));
    assert_eq!(b.shelter_cargo_count(1), 0);
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_NEUTRAL);
    let exits: Vec<_> = b.drain_shelter_exits().collect();
    assert_eq!(exits.len(), ids.len());
    for (id, dx, dy) in exits {
        assert_eq!((dx, dy), (5, 5));
        let ui = b.index_of(id).unwrap();
        assert!(
            b.stride_ticks(id) > 1,
            "each soldier walks from the same threshold"
        );
        assert_eq!(b.agents[ui].order, Order::Idle);
        assert_eq!(chebyshev(b.units[ui].x, b.units[ui].y, dx, dy), 1);
    }
}

#[test]
fn mission_control_permits_garrison_and_evacuation_without_a_house_transfer_to_player() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_ALLY,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_ALLY,
            x: 5,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    b.configure_mission_houses(Some(0), [(0, 1), (1, 0)]);
    b.assign_mission_house(2, 1);
    b.assign_mission_house(3, 1);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    for id in [2, 3] {
        assert!(b.configure_quarters(id, quarters_occupier(5, 10)));
    }
    assert!(!b.garrison(&[2], 1));
    b.set_mission_controlled_houses([1]);
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert_eq!(b.controlling_house(b.index_of(1).unwrap()), Some(1));
    assert!(b.garrison(&[3], 1));
    b.tick_garrisons();
    assert_eq!(b.shelter_cargo_count(1), 2);
    b.set_mission_controlled_houses([]);
    assert!(!b.evacuate(1));
    b.set_mission_controlled_houses([1]);
    assert!(b.evacuate(1));
    drain_door_evac(&mut b, 1, 30);
    assert_eq!(b.shelter_cargo_count(1), 0);
    assert_eq!(b.units[b.index_of(1).unwrap()].side, SIDE_NEUTRAL);
}

#[test]
fn permanent_footprint_on_first_door_advances_to_next_ring_cell() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_NEUTRAL,
            x: 5,
            y: 5,
            hp: 50,
            kind: KIND_BASE,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
    assert!(b.garrison(&[2], 1));
    b.tick_garrisons();
    assert_eq!(b.shelter_cargo_count(1), 1);
    assert!(b.begin_shelter_exit(1));
    assert_eq!(b.shelter_cargo_count(1), 0);
    let infantry = b.units[b.index_of(2).unwrap()];
    assert_eq!((infantry.x, infantry.y), (4, 5));
    let obstacle = b.units[b.index_of(3).unwrap()];
    assert_eq!((obstacle.x, obstacle.y, obstacle.hp), (5, 5, 50));
}

#[test]
fn exiting_occupants_can_share_the_only_clear_foot_tile() {
    let mut b = open_battle(vec![
        Unit {
            id: 1,
            side: SIDE_NEUTRAL,
            x: 4,
            y: 4,
            hp: 800,
            kind: KIND_BASE,
        },
        Unit {
            id: 2,
            side: SIDE_PLAYER,
            x: 3,
            y: 4,
            hp: 100,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 4,
            y: 3,
            hp: 100,
            kind: KIND_INFANTRY,
        },
    ]);
    assert!(b.configure_quarters(1, quarters_building(3, false, 25)));
    for id in [2, 3] {
        assert!(b.configure_quarters(id, quarters_occupier(5, 10)));
    }
    assert!(b.garrison(&[2, 3], 1));
    b.tick_garrisons();
    for (x, y) in [(4, 5), (4, 6), (5, 4), (5, 6), (6, 4), (6, 6)] {
        let cell = b.cell_index(x, y).unwrap();
        b.blocked[cell] = true;
    }
    assert!(b.begin_shelter_exit(1));
    assert_eq!(b.shelter_cargo_count(1), 0);
    for id in [2, 3] {
        let u = b.units[b.index_of(id).unwrap()];
        assert_eq!((u.x, u.y), (6, 5));
    }
    assert_ne!(b.unit_sub_cell(2), b.unit_sub_cell(3));
}

#[test]
fn occupied_building_selects_the_first_guests_house_and_preserves_the_shot_slot() {
    for (faction, slot, damage, rof) in [(0, 0, 30, 15), (1, 1, 20, 20)] {
        let mut b = open_battle(vec![
            Unit {
                id: 1,
                side: SIDE_NEUTRAL,
                kind: KIND_BASE,
                x: 4,
                y: 4,
                hp: 800,
            },
            Unit {
                id: 2,
                side: SIDE_ENEMY,
                kind: KIND_INFANTRY,
                x: 3,
                y: 4,
                hp: 100,
            },
            Unit {
                id: 3,
                side: SIDE_PLAYER,
                kind: KIND_INFANTRY,
                x: 7,
                y: 4,
                hp: 100,
            },
        ]);
        b.set_campaign(true);
        b.set_crew_quotes(SIDE_ENEMY, 1 - faction, []);
        b.set_mission_crew_quotes(17, faction, []);
        b.assign_mission_house(2, 17);
        let mut shelter = quarters_map(10, true, 25);
        shelter.building_reports = true;
        shelter.weapon = quarters_occupier(7, 30).weapon;
        shelter.weapon.as_mut().unwrap().rof = 15;
        let mut secondary = quarters_occupier(7, 20).weapon.unwrap();
        secondary.rof = 20;
        b.configure_shelter_secondary(
            0,
            secondary,
            Ballistics {
                impact_id: 8,
                ..Default::default()
            },
        );
        assert!(b.configure_quarters(1, shelter));
        assert!(b.configure_quarters(2, quarters_occupier(4, 5)));
        b.abilities.rows[1].veteran.level = crate::battle::VeteranLevel::Elite;
        assert!(b.script_garrison(2, 1));
        b.tick_garrisons();
        assert!(b.is_carried(2));
        b.collect_shot(0, 3, 7, 4);
        b.fire_collected_shots(0);
        let shot = b.shots()[0];
        assert_eq!((shot.slot, shot.effect.damage), (slot, damage));
        assert_eq!(shot.effect.profile, if slot == 1 { 8 } else { 0 });
        assert_eq!(b.agents[0].cooldown, rof);
    }
}

#[test]
fn shelter_search_rings_and_weapon_reach_use_distinct_origins() {
    use crate::battle::targeting::acquire_in_range;
    for (size, building_gun, east, west) in [(4, true, 4, 5), (2, true, 6, 6), (4, false, 5, 5)] {
        let mut b = Battle::new(
            24,
            24,
            vec![
                Unit {
                    id: 1,
                    side: SIDE_NEUTRAL,
                    kind: KIND_BASE,
                    x: 10,
                    y: 10,
                    hp: 800,
                },
                Unit {
                    id: 2,
                    side: SIDE_PLAYER,
                    kind: KIND_INFANTRY,
                    x: 9,
                    y: 10,
                    hp: 100,
                },
                Unit {
                    id: 3,
                    side: SIDE_ENEMY,
                    kind: KIND_TANK,
                    x: 21,
                    y: 10,
                    hp: 240,
                },
            ],
            vec![false; 24 * 24],
        );
        assert!(b.reserve_structure(1, size, size));
        let mut shelter = quarters_map(10, true, 25);
        shelter.building_reports = building_gun;
        shelter.weapon = quarters_occupier(7, 30).weapon;
        assert!(b.configure_quarters(1, shelter));
        assert!(b.configure_quarters(2, quarters_occupier(5, 10)));
        assert!(b.garrison(&[2], 1));
        b.tick_garrisons();
        assert!(b.is_carried(2));
        assert_eq!(b.current_weapon_range_256(1), Some(7 * 256));
        for (dx, dy, limit) in [(1, 0, east), (0, 1, east), (-1, 0, west), (0, -1, west)] {
            for d in [limit, limit + 1] {
                let axis = |direction: i32| {
                    10 + if direction == 0 {
                        size / 2
                    } else if direction < 0 {
                        -d
                    } else {
                        size - 1 + d
                    }
                };
                b.units[1].x = axis(dx);
                b.units[1].y = axis(dy);
                b.prepare_targeting_index();
                assert_eq!(
                    acquire_in_range(&mut b, 0, SIDE_ENEMY),
                    (d == limit).then_some(3),
                    "size {size}, building gun {building_gun}, direction ({dx},{dy}), distance {d}"
                );
                if building_gun && size == 4 && dx + dy == 1 && d == 5 {
                    assert!(
                        b.in_attack_range(0, 1, 8),
                        "designated contact still in physical range"
                    );
                }
            }
        }
    }
}
