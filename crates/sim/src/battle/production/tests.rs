use super::*;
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

fn open_map(w: i32, h: i32) -> Vec<bool> {
    vec![false; (w * h) as usize]
}

fn duel_bases() -> Battle {
    let w = 8;
    let h = 8;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 6, 6),
        ],
        open_map(w, h),
    );
    b.enable_production(false);
    b
}

#[test]
fn airlift_door_checks_passenger_speed_on_overridden_land() {
    use crate::battle::{FieldOverlay, MOBILITY_LAND};
    use crate::map::terrain::{Grid, LandKind, LandSpeeds, OverlayLand, SpeedClass};
    let mut b = duel_bases();
    let mut grid = Grid::default();
    grid.resize(8, 8);
    let mut speeds = LandSpeeds::default();
    speeds.set(LandKind::Rock, SpeedClass::Foot, 0);
    speeds.set(LandKind::Rock, SpeedClass::Hover, 800);
    grid.set_land_speeds(speeds);
    assert!(b.bind_terrain(grid));
    b.bind_overlay_land(&[Some(OverlayLand::Replace(LandKind::Rock))]);
    assert!(b.airlift_outlet_open(3, 3, MOBILITY_LAND, KIND_INFANTRY));
    assert!(b.field_add_overlay(FieldOverlay {
        x: 3,
        y: 3,
        overlay_id: 0,
        value: 0,
        wall_hp: 0,
    }));
    assert!(!b.airlift_outlet_open(3, 3, MOBILITY_LAND, KIND_INFANTRY));
    assert!(b.airlift_outlet_open_for(3, 3, MOBILITY_LAND, KIND_INFANTRY, Some(SpeedClass::Hover)));
    assert!(b.airlift_outlet_open(4, 3, MOBILITY_LAND, KIND_INFANTRY));
    assert!(b.field_clear_overlay(3, 3));
    assert!(b.airlift_outlet_open(3, 3, MOBILITY_LAND, KIND_INFANTRY));
}

#[test]
fn sale_crew_share_the_site_and_scatter_without_replacing_the_foundation() {
    let mut b = duel_bases();
    let mode = super::super::MOBILITY_LAND;
    let crew = |id| u(id, SIDE_PLAYER, KIND_INFANTRY, 0, 0);
    assert!(!b.spawn_sale_crew(crew(3), mode, 1));
    assert!(b.begin_buildup_for(1, 48));
    let cell = b.cell_index(1, 1).unwrap();
    for id in 3..=4 {
        assert!(b.spawn_sale_crew(crew(id), mode, 1));
        let u = b.units[b.index_of(id).unwrap()];
        assert_eq!((u.x, u.y), (1, 1));
        assert_eq!(b.occ_covered.get(&cell), Some(&1));
    }
    assert_ne!(b.unit_sub_cell(3), b.unit_sub_cell(4));
    b.scatter_sale_crew(3, 1);
    assert!(!b.order_idle(3));
    assert!(!b.spawn_cell_open(1, 1, mode));
}

#[test]
fn sale_crew_can_use_a_clear_apron_but_cannot_replace_a_vehicle() {
    let mode = super::super::MOBILITY_LAND;
    let mut visited_apron = false;
    for seed in 1..=24 {
        let mut b = duel_bases();
        b.seed_scenario(seed);
        assert!(b.reserve_starting_factory(1, 5, 3));
        assert!(b.begin_buildup_for(1, 48));
        for id in 3..=7 {
            let crew = u(id, SIDE_PLAYER, KIND_INFANTRY, 0, 0);
            assert!(b.spawn_sale_crew(crew, mode, 1));
            let placed = b.units[b.index_of(id).unwrap()];
            if b.is_factory_apron_cell(1, placed.x, placed.y) {
                visited_apron = true;
                let cell = b.cell_index(placed.x, placed.y).unwrap();
                assert!(!b.occ_covered.contains_key(&cell));
            }
        }
    }
    assert!(visited_apron);
    let mut b = duel_bases();
    assert!(b.reserve_starting_factory(1, 5, 3));
    assert!(b.begin_buildup_for(1, 48));
    assert!(b.reinforce_exact(u(3, SIDE_PLAYER, KIND_TANK, 5, 2), mode));
    assert!(!b.reinforce_at(
        u(4, SIDE_PLAYER, KIND_INFANTRY, 5, 2),
        mode,
        Some(Interior::Selling(1)),
        None
    ));
    assert_eq!(b.power_occupant(5, 2), Some(3));
}

#[test]
fn enable_starts_with_credits_and_empty_queue() {
    let b = duel_bases();
    assert_eq!(b.credits(), 2000);
    assert!(b.queue().is_empty());
    assert_eq!(b.remaining(), 0);
}

#[test]
fn produce_infantry_charges_and_completes() {
    let mut b = duel_bases();
    assert_eq!(b.produce(KIND_INFANTRY), Ok(()));
    assert_eq!(b.credits(), 1900);
    assert_eq!(b.queue(), &[KIND_INFANTRY]);
    assert_eq!(b.remaining(), 45);
    for _ in 0..45 {
        b.production_tick();
    }
    assert!(b.queue().is_empty());
    assert_eq!(b.remaining(), 0);
    let spawned = b.units().iter().find(|u| u.id == 3).unwrap();
    assert_eq!(spawned.side, SIDE_PLAYER);
    assert_eq!(spawned.kind, KIND_INFANTRY);
    assert!(b.units().windows(2).all(|w| w[0].id < w[1].id));
}

#[test]
fn produce_tank_costs_and_build_time() {
    let mut b = duel_bases();
    assert_eq!(b.produce(KIND_TANK), Ok(()));
    assert_eq!(b.credits(), 1500);
    assert_eq!(b.remaining(), 105);
    assert_eq!(b.produce(KIND_BASE), Err("invalid_kind"));
}

#[test]
fn cancel_refunds_tail_only() {
    let mut b = duel_bases();
    assert_eq!(b.produce(KIND_INFANTRY), Ok(()));
    assert_eq!(b.produce(KIND_TANK), Ok(()));
    assert_eq!(b.credits(), 1400);
    assert_eq!(b.queue(), &[KIND_INFANTRY, KIND_TANK]);
    let rem = b.remaining();
    assert_eq!(b.cancel(), Ok(()));
    assert_eq!(b.queue(), &[KIND_INFANTRY]);
    assert_eq!(b.remaining(), rem);
    assert_eq!(b.credits(), 1900);
    assert_eq!(b.cancel(), Ok(()));
    assert!(b.queue().is_empty());
    assert_eq!(b.remaining(), 0);
    assert_eq!(b.credits(), 2000);
    assert_eq!(b.cancel(), Err("empty_queue"));
}

#[test]
fn funded_queue_and_no_base() {
    let mut b = duel_bases();
    for _ in 0..9 {
        assert_eq!(b.produce(KIND_INFANTRY), Ok(()));
    }
    assert_eq!(b.production.as_ref().unwrap().queue.len(), 9);

    let w = 4;
    let h = 4;
    let mut lone = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 3, 3),
        ],
        open_map(w, h),
    );
    lone.enable_production(false);
    assert_eq!(lone.produce(KIND_INFANTRY), Err("no_base"));
}

#[test]
fn base_loss_refunds_queue() {
    let mut b = duel_bases();
    assert_eq!(b.produce(KIND_TANK), Ok(()));
    assert_eq!(b.credits(), 1500);
    // Destroy player base directly.
    if let Some(i) = b.units.iter().position(|u| u.id == 1) {
        b.units[i].hp = 0;
    }
    b.cull_dead();
    b.production_tick();
    assert!(b.queue().is_empty());
    assert_eq!(b.credits(), 2000);
}

#[test]
fn blocked_egress_keeps_order() {
    let w = 3;
    let h = 3;
    // Every cell blocked except the two base tiles, so player egress cannot place.
    let mut blocked = vec![true; (w * h) as usize];
    blocked[w as usize] = false; // player base
    blocked[(w + 2) as usize] = false; // enemy base
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
        ],
        blocked,
    );
    b.enable_production(false);
    assert_eq!(b.produce(KIND_INFANTRY), Ok(()));
    for _ in 0..45 {
        b.production_tick();
    }
    assert_eq!(b.queue(), &[KIND_INFANTRY]);
    assert_eq!(b.remaining(), 0);
    assert_eq!(
        b.units().iter().filter(|u| u.side == SIDE_PLAYER).count(),
        1
    );
}

#[test]
fn building_repair_rejects_infantry_and_stop_clears_orders() {
    let mut b = duel_bases();
    // Add a wounded infantry.
    let pos = b.units.partition_point(|u| u.id < 3);
    b.units.insert(
        pos,
        Unit {
            id: 3,
            side: SIDE_PLAYER,
            x: 2,
            y: 1,
            hp: 40,
            kind: KIND_INFANTRY,
        },
    );
    b.agents.insert(pos, super::super::idle_agent());
    b.agents[pos].order = Order::Move { x: 5, y: 5 };
    b.rebuild_occupancy();
    // Refresh next_id after manual insert.
    if let Some(p) = b.production.as_mut() {
        p.next_id = 4;
    }

    assert_eq!(b.repair(3), Err("invalid_target"));
    assert_eq!(b.credits(), 2000);
    assert_eq!(b.units[pos].hp, 40);

    b.stop(&[3]);
    let i = b.units.iter().position(|u| u.id == 3).unwrap();
    assert_eq!(b.agents[i].order, Order::Idle);
}

#[test]
fn stock_mode_income_and_spend_order() {
    let mut b = duel_bases();
    b.enable_production(true);
    assert_eq!(b.credits(), 2000);
    // Drain cash via produces so stock receives income alone.
    for _ in 0..20 {
        let _ = b.produce(KIND_INFANTRY);
    }
    // Cancel everything to clear queue without waiting; refund restores balance.
    while b.cancel().is_ok() {}
    // Spend down balance near zero then watch stock fill.
    // Re-enable clean stock scenario:
    b.enable_production(true);
    assert_eq!(b.produce(KIND_TANK), Ok(())); // 1500 left in balance, stock 0
    assert_eq!(b.credits(), 1500);
    for _ in 0..60 {
        b.production_tick();
    }
    // Income 100 went to stock first; credits = balance + stock.
    assert_eq!(b.credits(), 1600);
    let stock = b.production.as_ref().unwrap().stock;
    let balance = b.production.as_ref().unwrap().ledger.balance;
    assert_eq!(stock, 100);
    assert_eq!(balance, 1500);

    // Fill stock to cap then overflow to balance.
    b.enable_production(true);
    for _ in 0..(STOCK_CAP as u32 / INCOME_AMOUNT as u32) {
        for _ in 0..INCOME_INTERVAL {
            b.production_tick();
        }
    }
    assert_eq!(b.production.as_ref().unwrap().stock, STOCK_CAP);
    let credits_at_cap = b.credits();
    for _ in 0..INCOME_INTERVAL {
        b.production_tick();
    }
    assert_eq!(b.production.as_ref().unwrap().stock, STOCK_CAP);
    assert_eq!(b.credits(), credits_at_cap + INCOME_AMOUNT as u32);

    // Payment spends stock before balance.
    b.enable_production(true);
    // Inject stock without touching balance.
    b.production.as_mut().unwrap().stock = 80;
    let bal_before = b.production.as_ref().unwrap().ledger.balance;
    assert_eq!(b.produce(KIND_INFANTRY), Ok(())); // cost 100
    let p = b.production.as_ref().unwrap();
    assert_eq!(p.stock, 0);
    assert_eq!(p.ledger.balance, bal_before - 20);
}

#[test]
fn income_every_sixty_frames_classic() {
    let mut b = duel_bases();
    for _ in 0..59 {
        b.production_tick();
        assert_eq!(b.credits(), 2000);
    }
    b.production_tick();
    assert_eq!(b.credits(), 2100);
}

#[test]
fn stalemate_spawns_enemy_breaker() {
    let mut b = duel_bases();
    for _ in 0..STALEMATE_LIMIT {
        b.production_tick();
    }
    assert!(
        b.units()
            .iter()
            .any(|u| u.side == SIDE_ENEMY && u.kind == KIND_TANK),
        "enemy tank should break base-only stalemate"
    );
}

#[test]
fn reinforcements_continue_while_cells_are_available() {
    let mut b = duel_bases();
    for _ in 0..(ENEMY_REINFORCE_INTERVAL * 20) {
        b.production_tick();
    }
    assert!(b.enemy_mobile_count() > 6);
}

#[test]
fn disabled_without_enable() {
    let w = 4;
    let h = 4;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 3, 3),
        ],
        open_map(w, h),
    );
    assert_eq!(b.credits(), 0);
    assert_eq!(b.produce(KIND_INFANTRY), Err("disabled"));
    assert_eq!(b.cancel(), Err("disabled"));
    assert_eq!(b.repair(1), Err("disabled"));
    b.production_tick(); // no-op
}

#[test]
fn spawn_cell_open_and_reinforce_exact_keep_spiral_defaults() {
    let mut b = duel_bases();
    let land = super::super::MOBILITY_LAND;
    // Bases occupy (1,1) and (6,6); open cell stays exact.
    assert!(b.spawn_cell_open(3, 3, land));
    assert!(!b.spawn_cell_open(1, 1, land), "base cell closed");
    let exact = u(3, SIDE_PLAYER, KIND_INFANTRY, 3, 3);
    assert!(b.reinforce_exact(exact, land));
    let placed = b.units().iter().find(|u| u.id == 3).unwrap();
    assert_eq!((placed.x, placed.y), (3, 3));
    // Occupied request: exact fails; reinforce_as still spirals (default unchanged).
    let blocked = u(4, SIDE_PLAYER, KIND_INFANTRY, 3, 3);
    assert!(!b.reinforce_exact(blocked, land));
    assert!(b.reinforce_as(u(4, SIDE_PLAYER, KIND_INFANTRY, 3, 3), land));
    let shifted = b.units().iter().find(|u| u.id == 4).unwrap();
    assert_ne!(
        (shifted.x, shifted.y),
        (3, 3),
        "spiral path still relocates"
    );
}

#[test]
fn reinforce_places_nearby_rejects_bad_ids_and_bumps_next_id() {
    let mut b = duel_bases();
    let occupied = Unit {
        id: 3,
        side: SIDE_PLAYER,
        x: 1,
        y: 1,
        hp: default_hp(KIND_INFANTRY),
        kind: KIND_INFANTRY,
    };
    // Base already on (1,1); request same cell — must shift to a free neighbor.
    assert!(b.reinforce(occupied));
    let placed = b.units().iter().find(|u| u.id == 3).unwrap();
    assert_ne!((placed.x, placed.y), (1, 1));
    assert!(b.units().windows(2).all(|w| w[0].id < w[1].id));
    assert_eq!(b.production.as_ref().unwrap().next_id, 4);

    assert!(!b.reinforce(u(3, SIDE_PLAYER, KIND_INFANTRY, 2, 2))); // duplicate
    assert!(!b.reinforce(u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2))); // not > max
    assert!(!b.reinforce(Unit {
        id: 10,
        side: SIDE_PLAYER,
        x: 2,
        y: 2,
        hp: 0,
        kind: KIND_INFANTRY,
    }));
    assert!(b.reinforce(u(10, SIDE_PLAYER, KIND_INFANTRY, 2, 2)));
    assert_eq!(b.production.as_ref().unwrap().next_id, 11);
    // Later produce must not reuse reinforced ids.
    assert_eq!(b.produce(KIND_INFANTRY), Ok(()));
    for _ in 0..45 {
        b.production_tick();
    }
    assert!(b.units().iter().any(|u| u.id == 11));
    assert!(b.units().windows(2).all(|w| w[0].id < w[1].id));
}

#[test]
fn reinforce_fails_when_no_free_cell() {
    let w = 1;
    let h = 1;
    let mut b = Battle::new(
        w,
        h,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(w, h),
    );
    assert!(!b.reinforce(u(2, SIDE_ENEMY, KIND_INFANTRY, 0, 0)));
    assert_eq!(b.units().len(), 1);
}

#[test]
fn campaign_production_has_no_auto_reinforce_or_extra_grant() {
    let mut b = duel_bases();
    b.set_campaign(true);
    let credits0 = b.credits();
    let n0 = b.units().len();
    for _ in 0..600 {
        b.tick += 1;
        b.production_tick();
    }
    // Campaign: credits frozen for 600 frames; no timed enemy trains.
    assert_eq!(b.credits(), credits0);
    assert_eq!(b.units().len(), n0);
    assert_eq!(b.enemy_mobile_count(), 0);
}

fn repair_battle(credits: u32) -> Battle {
    let mut b = duel_bases();
    b.set_economy(credits);
    b.abilities.globals.repair = crate::battle::RepairGlobals {
        self_heal_period: 14,
        repair_step: 8,
        repair_percent_1000: 150,
        ..Default::default()
    };
    b.units[0].hp = 787;
    assert!(b.configure_abilities(
        1,
        crate::battle::UnitAbilityBind {
            cost: 2000,
            purchase: 400,
            ..Default::default()
        }
    ));
    b
}

#[test]
fn building_repair_follows_global_pulses_and_pays_full_price_on_completion() {
    let mut b = repair_battle(20);
    b.tick();
    assert_eq!(b.repair(1), Ok(()));
    assert!(b.repairing_structure(1));
    assert_eq!((b.units[0].hp, b.credits()), (787, 20));
    for _ in 0..13 {
        b.tick();
    }
    assert_eq!((b.units[0].hp, b.credits()), (787, 20));
    b.tick();
    assert_eq!((b.units[0].hp, b.credits()), (795, 17));
    assert!(b.repairing_structure(1));
    for _ in 0..14 {
        b.tick();
    }
    assert_eq!((b.units[0].hp, b.credits()), (800, 14));
    let ledger = &b.production.as_ref().unwrap().ledger;
    assert_eq!((ledger.repairs, ledger.production), (6, 0));
    assert!(!b.repairing_structure(1));
    assert_eq!(b.repair(1), Err("full_health"));
    b.units[0].hp -= 1;
    assert!(!b.repairing_structure(1));
}

#[test]
fn building_repair_stops_on_click_owner_change_or_insufficient_balance() {
    let mut b = repair_battle(2);
    assert_eq!(b.repair(1), Ok(()));
    assert_eq!(b.repair(1), Ok(()));
    assert!(!b.repairing_structure(1));
    assert!(b.set_auto_repair(1, true));
    assert!(b.set_auto_repair(1, true));
    assert!(b.repairing_structure(1));
    b.tick();
    assert!(!b.repairing_structure(1));
    assert_eq!((b.units[0].hp, b.credits()), (787, 2));
    b.grant(30);
    assert!(!b.repairing_structure(1));
    assert!(b.set_auto_repair(1, true));
    b.campaign = true;
    assert_eq!(b.scenario_transfer(&[1], SIDE_ENEMY), [1]);
    assert_eq!(b.scenario_transfer(&[1], SIDE_PLAYER), [1]);
    assert!(!b.repairing_structure(1));
    assert!(b.set_auto_repair(1, true));
    assert!(b.scenario_heal_base(1));
    b.units[0].hp -= 1;
    assert!(!b.repairing_structure(1));
}

#[test]
fn building_repair_accepts_building_up_and_checks_funds_only_on_the_pulse() {
    let mut b = repair_battle(0);
    assert!(b.begin_buildup(1, 30));
    b.detection_set_power(SIDE_PLAYER, false);
    b.set_control_power(false);
    assert_eq!(b.repair(1), Ok(()));
    assert!(b.repairing_structure(1));
    b.tick();
    assert_eq!((b.units[0].hp, b.credits()), (787, 0));
    assert!(!b.repairing_structure(1));
    assert_eq!(b.repair(1), Ok(()));
    b.grant(3);
    for _ in 0..14 {
        b.tick();
    }
    assert!(b.buildup(1).is_some());
    assert_eq!((b.units[0].hp, b.credits()), (795, 0));
    assert!(b.repairing_structure(1));
}

#[test]
fn building_repair_rounds_base_cost_before_percentage_in_stable_order() {
    let mut b = repair_battle(1);
    for id in [2, 1] {
        let i = b.index_of(id).unwrap();
        b.units[i].side = SIDE_PLAYER;
        b.units[i].hp = 100;
        assert!(b.configure_abilities(
            id,
            crate::battle::UnitAbilityBind {
                cost: 1399,
                ..Default::default()
            }
        ));
        assert!(b.set_auto_repair(id, true));
    }
    // 1399 / (800 / 8) = 13. Then 15% of 13 costs one credit.
    b.tick = 1;
    b.tick_abilities();
    assert_eq!((b.units[0].hp, b.units[1].hp, b.credits()), (108, 100, 0));
    assert!(b.repairing_structure(1));
    assert!(!b.repairing_structure(2));
}

#[test]
fn reinforcement_above_four_thousand_obeys_occupancy() {
    let units = (0..4096)
        .map(|id| {
            u(
                id + 1,
                SIDE_PLAYER,
                KIND_TANK,
                (id % 64) as i32,
                (id / 64) as i32,
            )
        })
        .collect();
    let mut b = Battle::new(65, 64, units, open_map(65, 64));
    assert!(b.reinforce_as(
        u(4097, SIDE_PLAYER, KIND_TANK, 64, 0),
        crate::battle::MOBILITY_LAND
    ));
    assert_eq!(b.units().len(), 4097);
    assert!(!b.reinforce_as(
        u(4097, SIDE_PLAYER, KIND_TANK, 64, 1),
        crate::battle::MOBILITY_LAND
    ));
}

#[test]
fn set_economy_locks_income_reinforce_and_stalemate() {
    let mut b = duel_bases();
    b.set_economy(500);
    assert_eq!(b.credits(), 500);
    let n0 = b.units().len();
    for _ in 0..600 {
        b.production_tick();
    }
    assert_eq!(b.credits(), 500, "no timed income after set_economy");
    assert_eq!(b.units().len(), n0, "no auto reinforce / stalemate spawn");
    assert_eq!(b.enemy_mobile_count(), 0);
}

#[test]
fn set_economy_absent_production_still_exposes_balance() {
    let w = 4;
    let h = 4;
    let mut b = Battle::new(
        w,
        h,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 3, 3),
        ],
        open_map(w, h),
    );
    assert_eq!(b.credits(), 0);
    b.set_economy(1200);
    assert_eq!(b.credits(), 1200);
    assert!(b.spend(200));
    assert_eq!(b.credits(), 1000);
    assert!(!b.spend(5000));
    assert_eq!(b.credits(), 1000);
    b.grant(50);
    assert_eq!(b.credits(), 1050);
    assert!(b.spend(0));
}

#[test]
fn without_set_economy_classic_income_still_runs() {
    let mut b = duel_bases();
    for _ in 0..INCOME_INTERVAL {
        b.production_tick();
    }
    assert_eq!(b.credits(), 2100);
}

#[test]
fn spend_and_grant_require_production() {
    let mut b = Battle::new(
        2,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(2, SIDE_ENEMY, KIND_BASE, 1, 1),
        ],
        open_map(2, 2),
    );
    assert!(!b.spend(1));
    b.grant(99);
    assert_eq!(b.credits(), 0);
}
