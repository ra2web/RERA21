use super::super::{
    KIND_BASE, KIND_INFANTRY, KIND_TANK, MOBILITY_FLY, Order, SIDE_ENEMY, SIDE_PLAYER, TARGETS_ALL,
    Unit, UnitSpec, WeaponSpec, default_hp,
};
use super::Maneuver;
use crate::battle::Battle;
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

fn armed(range_cells: i32, damage: i32, rof: u16) -> UnitSpec {
    UnitSpec {
        max_hp: 100,
        targets: TARGETS_ALL,
        range_256: range_cells.saturating_mul(256),
        damage,
        rof,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    }
}

fn unarmed_mobile() -> UnitSpec {
    UnitSpec {
        max_hp: 100,
        targets: 0,
        range_256: 0,
        damage: 0,
        rof: 0,
        speed: 4,
        armor: 0,
        verses: [0; 11],
        secondary: None,
    }
}

#[test]
fn ai_wave_shoots_en_route_ignores_ally_and_resumes_its_formation() {
    let mut defender = u(1, SIDE_PLAYER, KIND_INFANTRY, 4, 0);
    defender.hp = 40;
    let mut b = Battle::new(
        12,
        2,
        vec![
            defender,
            u(2, 4, KIND_INFANTRY, 0, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 0, 1),
            u(4, SIDE_PLAYER, KIND_BASE, 11, 1),
        ],
        open_map(12, 2),
    );
    assert!(b.set_skirmish_teams(&[(SIDE_PLAYER, 1), (SIDE_ENEMY, 2), (4, 2)]));
    b.manage_skirmish_end();
    b.set_base_ai(true);
    assert!(b.configure(2, armed(2, 20, 3)));
    for id in [1, 3, 4] {
        assert!(b.configure(id, unarmed_mobile()));
    }
    assert_eq!(b.ai_attack_move_for(4, &[2], 8, 0), 1);
    let mut fired = false;
    let mut resumed = false;
    for _ in 0..100 {
        b.tick();
        let i = b.index_of(2).unwrap();
        for shot in b.shots().iter().filter(|s| s.from == 2) {
            assert_eq!(shot.to, 1);
            assert!(shot.x < 8);
            fired = true;
        }
        if fired && b.agents[i].order == (Order::Move { x: 8, y: 0 }) {
            resumed = true;
        }
        if b.units[i].x == 8 && b.units[i].y == 0 {
            break;
        }
    }
    assert!(fired && resumed);
    assert!(b.index_of(1).is_none());
    let i = b.index_of(2).unwrap();
    assert_eq!((b.units[i].x, b.units[i].y), (8, 0));
    assert_eq!(b.agents[i].maneuver, Maneuver::None);
}

#[test]
fn direct_assault_respects_manual_weapon_and_contact_limits() {
    let mut b = Battle::new(
        24,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 17, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, 4, KIND_TANK, 3, 0),
            u(4, SIDE_PLAYER, KIND_TANK, 4, 0),
            u(5, SIDE_ENEMY, KIND_INFANTRY, 2, 1),
        ],
        open_map(24, 2),
    );
    assert!(b.set_skirmish_teams(&[(0, 1), (1, 2), (4, 2)]));
    for id in [2, 5] {
        assert!(b.configure(id, armed(3, 10, 4)));
    }
    assert!(b.configure_guard(2, 0, true));
    assert!(!b.can_ai_attack_move(SIDE_ENEMY, 2));
    assert!(!b.direct_assault_member(SIDE_ENEMY, 5, 5, [4].into_iter()));
    assert!(!b.direct_assault_member(SIDE_ENEMY, 2, 5, [1, 3].into_iter()));
    assert!(b.direct_assault_member(SIDE_ENEMY, 2, 5, [1, 3, 4].into_iter()));
    assert!(b.ai_team_attacking(SIDE_ENEMY, 2, 4));
    assert!(!b.direct_assault_member(SIDE_ENEMY, 2, 20, [1].into_iter()));
    assert!(b.ai_team_attacking(SIDE_ENEMY, 2, 4));
    assert!(b.agents[1].no_passive);
}

#[test]
fn ai_wave_counts_only_idle_armed_recipients_and_preserves_other_orders() {
    let mut b = Battle::new(
        16,
        2,
        (1..=10)
            .map(|id| {
                let side = match id {
                    1 => SIDE_PLAYER,
                    8 => 4,
                    _ => SIDE_ENEMY,
                };
                u(id, side, KIND_INFANTRY, id as i32, 0)
            })
            .collect(),
        open_map(16, 2),
    );
    assert!(b.set_skirmish_teams(&[(0, 1), (1, 2), (4, 2)]));
    for id in 1..=10 {
        assert!(b.configure(id, armed(2, 10, 4)));
    }
    assert!(b.configure(3, unarmed_mobile()));
    b.set_worker(4, true);
    b.ai_move_for(SIDE_ENEMY, &[4, 6], 14, 1);
    let escort = b.index_of(5).unwrap();
    b.agents[escort].order = Order::Guard { target: 1 };
    let holder = b.index_of(7).unwrap();
    b.agents[holder].maneuver = Maneuver::Hold;
    let returning = b.index_of(9).unwrap();
    b.agents[returning].maneuver = Maneuver::Advance { x: 0, y: 0 };
    assert!(b.configure_guard(10, 0, true));
    let prior: Vec<_> = b.agents.iter().map(|a| (a.order, a.maneuver)).collect();
    assert_eq!(
        b.ai_attack_move_for(SIDE_ENEMY, &[10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 2, 99], 12, 0),
        1
    );
    for (i, unit) in b.units().iter().enumerate() {
        let a = &b.agents[i];
        if unit.id == 2 {
            assert_eq!(a.maneuver, Maneuver::Advance { x: 12, y: 0 });
            assert_eq!(a.order, Order::Move { x: 12, y: 0 });
        } else {
            assert_eq!((a.order, a.maneuver), prior[i]);
        }
    }
    assert_eq!(b.ai_attack_move_for(SIDE_ENEMY, &[2], 1, 0), 0);
}

#[test]
fn ai_wave_respects_playable_cells_and_legacy_enemy_direction() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 0, 0),
        ],
        open_map(8, 1),
    );
    assert!(b.configure(1, unarmed_mobile()));
    assert!(b.configure(2, armed(3, 1, 10)));
    assert!(b.set_playable(vec![true, true, true, true, true, true, true, false]));
    assert_eq!(b.ai_attack_move_for(SIDE_PLAYER, &[1], 6, 0), 0);
    assert_eq!(b.ai_attack_move_for(SIDE_ENEMY, &[2], 7, 0), 0);
    assert_eq!(b.ai_attack_move_for(SIDE_ENEMY, &[2], 0, 0), 0);
    assert!(b.order_idle(2));
    assert_eq!(b.ai_attack_move_for(SIDE_ENEMY, &[2], 6, 0), 1);
    b.tick();
    let i = b.index_of(2).unwrap();
    assert_eq!(b.agents[i].order, Order::Guard { target: 1 });
    assert!(b.shots().iter().any(|s| s.from == 2 && s.to == 1));
    b.tick();
    assert_eq!(b.agents[i].order, Order::Guard { target: 1 });
}

#[test]
fn attack_move_fires_then_resumes_and_clears_on_arrival() {
    let mut b = Battle::new(
        12,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
            u(9, SIDE_ENEMY, KIND_BASE, 11, 0),
        ],
        open_map(12, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, armed(2, 50, 4)));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 40,
            targets: 0,
            range_256: 0,
            damage: 0,
            rof: 0,
            speed: 0,
            armor: 0,
            verses: [0; 11],
            secondary: None,
        },
    ));

    b.attack_move(&[1], 8, 0);
    let i = b.index_of(1).unwrap();
    assert!(matches!(
        b.agents[i].maneuver,
        Maneuver::Advance { x: 8, y: 0 }
    ));
    assert!(matches!(b.agents[i].order, Order::Move { x: 8, y: 0 }));

    let mut saw_guard = false;
    let mut resumed = false;
    for _ in 0..80 {
        b.tick();
        let i = b.index_of(1).unwrap();
        if matches!(b.agents[i].order, Order::Guard { target: 2 }) {
            saw_guard = true;
        }
        if saw_guard && matches!(b.agents[i].order, Order::Move { x: 8, y: 0 }) {
            resumed = true;
        }
        if b.units().iter().find(|u| u.id == 1).unwrap().x == 8 {
            break;
        }
    }
    assert!(saw_guard, "attack-move must temporarily Guard in range");
    assert!(
        resumed,
        "must restore Advance destination after target dies"
    );
    let i = b.index_of(1).unwrap();
    assert_eq!(b.units[i].x, 8);
    assert_eq!(b.agents[i].maneuver, Maneuver::None);
}

#[test]
fn attack_move_unarmed_still_paths() {
    // 6x2 so the unarmed unit can path around a stationary blocker on row 0.
    let mut b = Battle::new(
        6,
        2,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(6, 2),
    );
    b.set_campaign(true);
    assert!(b.configure(1, unarmed_mobile()));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 100,
            targets: 0,
            range_256: 0,
            damage: 0,
            rof: 0,
            speed: 0,
            armor: 0,
            verses: [0; 11],
            secondary: None,
        },
    ));
    b.attack_move(&[1], 5, 0);
    let i = b.index_of(1).unwrap();
    assert!(matches!(
        b.agents[i].maneuver,
        Maneuver::Advance { x: 5, y: 0 }
    ));
    for _ in 0..40 {
        b.tick();
        if matches!(b.agents[b.index_of(1).unwrap()].order, Order::Guard { .. }) {
            panic!("unarmed advance must not open Guard");
        }
        if b.units().iter().find(|u| u.id == 1).unwrap().x == 5 {
            break;
        }
    }
    assert_eq!(b.units().iter().find(|u| u.id == 1).unwrap().x, 5);
    assert_eq!(b.agents[b.index_of(1).unwrap()].maneuver, Maneuver::None);
}

#[test]
fn guard_holds_and_does_not_chase() {
    let mut b = Battle::new(
        10,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
            u(3, SIDE_ENEMY, KIND_INFANTRY, 9, 0),
        ],
        open_map(10, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, armed(2, 12, 8)));
    b.guard(&[1]);
    assert_eq!(b.agents[b.index_of(1).unwrap()].maneuver, Maneuver::Hold);

    b.tick();
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].order,
        Order::Guard { target: 2 }
    ));
    let x0 = b.units().iter().find(|u| u.id == 1).unwrap().x;

    if let Some(i) = b.index_of(2) {
        b.units[i].x = 9;
    }
    b.tick();
    assert!(b.order_idle(1));
    assert_eq!(b.units().iter().find(|u| u.id == 1).unwrap().x, x0);
    assert_eq!(b.agents[b.index_of(1).unwrap()].maneuver, Maneuver::Hold);
    assert!(
        !matches!(
            b.agents[b.index_of(1).unwrap()].order,
            Order::Guard { target: 3 }
        ),
        "hold must not acquire out-of-range foe"
    );
}

#[test]
fn new_orders_cancel_advance() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 7, 0),
        ],
        open_map(8, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, armed(3, 12, 8)));
    b.attack_move(&[1], 6, 0);
    assert!(matches!(
        b.agents[b.index_of(1).unwrap()].maneuver,
        Maneuver::Advance { .. }
    ));

    b.move_to(&[1], 1, 0);
    assert_eq!(b.agents[b.index_of(1).unwrap()].maneuver, Maneuver::None);

    b.attack_move(&[1], 6, 0);
    b.attack(&[1], 2);
    assert_eq!(b.agents[b.index_of(1).unwrap()].maneuver, Maneuver::None);

    b.attack_move(&[1], 6, 0);
    b.stop(&[1]);
    assert_eq!(b.agents[b.index_of(1).unwrap()].maneuver, Maneuver::None);
    assert!(b.order_idle(1));
}

#[test]
fn rejects_foreign_id_and_oob_without_changes() {
    let mut b = Battle::new(
        6,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ],
        open_map(6, 1),
    );
    b.attack_move(&[1], 4, 0);
    let i = b.index_of(1).unwrap();
    let saved_order = b.agents[i].order;
    let saved_maneuver = b.agents[i].maneuver;

    b.attack_move(&[1, 2], 5, 0);
    assert_eq!(b.agents[i].order, saved_order);
    assert_eq!(b.agents[i].maneuver, saved_maneuver);

    b.guard(&[1, 2]);
    assert_eq!(b.agents[i].order, saved_order);
    assert_eq!(b.agents[i].maneuver, saved_maneuver);

    b.scatter(&[1, 2]);
    assert_eq!(b.agents[i].order, saved_order);
    assert_eq!(b.agents[i].maneuver, saved_maneuver);

    b.attack_move(&[1], 99, 0);
    assert_eq!(b.agents[i].order, saved_order);
    assert_eq!(b.agents[i].maneuver, saved_maneuver);

    b.attack_move(&[1], i32::MAX, 0);
    assert_eq!(b.agents[i].order, saved_order);
    assert_eq!(b.agents[i].maneuver, saved_maneuver);

    // Unplayable in-bounds destination must not cancel either.
    let mut mask = open_map(6, 1);
    mask[5] = false;
    for cell in mask.iter_mut().take(5) {
        *cell = true;
    }
    assert!(b.set_playable(mask));
    b.attack_move(&[1], 5, 0);
    assert_eq!(b.agents[i].order, saved_order);
    assert_eq!(b.agents[i].maneuver, saved_maneuver);
}

#[test]
fn scatter_is_stable_and_skips_fly_and_base() {
    let mut b = Battle::new(
        9,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(2, SIDE_PLAYER, KIND_TANK, 4, 4),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(4, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(5, SIDE_PLAYER, KIND_INFANTRY, 8, 8),
        ],
        open_map(9, 9),
    );
    // Player-only setup already won; campaign clears winner so scatter runs.
    b.set_campaign(true);
    assert!(b.set_mobility(5, MOBILITY_FLY));
    let i5 = b.index_of(5).unwrap();
    let i4 = b.index_of(4).unwrap();
    b.agents[i5].maneuver = Maneuver::Advance { x: 8, y: 8 };
    b.agents[i4].maneuver = Maneuver::Hold;

    b.scatter(&[1, 2, 3, 4, 5]);
    assert_eq!(b.agents[i5].maneuver, Maneuver::Advance { x: 8, y: 8 });
    assert_eq!(b.agents[i4].maneuver, Maneuver::Hold);

    let mut cells = Vec::new();
    for id in [1u32, 2, 3] {
        let i = b.index_of(id).unwrap();
        assert_eq!(b.agents[i].maneuver, Maneuver::None);
        let Order::Move { x, y } = b.agents[i].order else {
            panic!("ground mobile {id} must receive Move");
        };
        cells.push((x, y));
    }
    cells.sort_unstable();
    cells.dedup();
    assert_eq!(cells.len(), 3, "scatter destinations must not overlap");

    let first = cells;
    let mut b2 = Battle::new(
        9,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(2, SIDE_PLAYER, KIND_TANK, 4, 4),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(4, SIDE_PLAYER, KIND_BASE, 0, 0),
            u(5, SIDE_PLAYER, KIND_INFANTRY, 8, 8),
        ],
        open_map(9, 9),
    );
    b2.set_campaign(true);
    assert!(b2.set_mobility(5, MOBILITY_FLY));
    b2.scatter(&[1, 2, 3, 4, 5]);
    let mut second = Vec::new();
    for id in [1u32, 2, 3] {
        let Order::Move { x, y } = b2.agents[b2.index_of(id).unwrap()].order else {
            panic!("expected Move");
        };
        second.push((x, y));
    }
    second.sort_unstable();
    assert_eq!(first, second);
}

#[test]
fn attack_move_preempts_loco_carry() {
    let mut b = Battle::new(
        8,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 7, 0),
        ],
        open_map(8, 1),
    );
    b.set_campaign(true);
    let i = b.index_of(1).unwrap();
    b.agents[i].motion.carry = 9;
    b.agents[i].motion.pace = 4;
    b.attack_move(&[1], 5, 0);
    let i = b.index_of(1).unwrap();
    assert_eq!(b.agents[i].motion.carry, 0);
    assert_eq!(b.agents[i].motion.pace, 0);
    assert!(matches!(
        b.agents[i].maneuver,
        Maneuver::Advance { x: 5, y: 0 }
    ));
}

#[test]
fn clear_maneuver_by_index() {
    let mut b = Battle::new(
        4,
        1,
        vec![u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)],
        open_map(4, 1),
    );
    let i = b.index_of(1).unwrap();
    b.agents[i].maneuver = Maneuver::Hold;
    b.agents[i].motion.carry = 7;
    b.agents[i].motion.pace = 3;
    b.clear_maneuver(i);
    assert_eq!(b.agents[i].maneuver, Maneuver::None);
    assert_eq!(b.agents[i].motion.carry, 0);
    assert_eq!(b.agents[i].motion.pace, 0);
    b.clear_maneuver(999);
}

#[test]
fn worker_hold_does_not_cancel_dock_move() {
    // Harvest marks miners worker; Hold must not Idle their Move between economy ticks.
    let mut b = Battle::new(
        10,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 0),
        ],
        open_map(10, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, armed(3, 12, 8)));
    b.set_worker(1, true);
    let i = b.index_of(1).unwrap();
    b.agents[i].maneuver = Maneuver::Hold;
    b.agents[i].order = Order::Move { x: 8, y: 0 };
    b.tick();
    let i = b.index_of(1).unwrap();
    assert!(
        matches!(b.agents[i].order, Order::Move { x: 8, y: 0 }),
        "worker Hold must not cancel harvest/dock Move"
    );
    assert_eq!(b.agents[i].maneuver, Maneuver::Hold);
}

#[test]
fn worker_advance_does_not_steal_gather_move() {
    // Attack-move Advance on a worker must not rewrite harvest Move mid-route.
    let mut b = Battle::new(
        10,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 5, 0),
        ],
        open_map(10, 1),
    );
    b.set_campaign(true);
    assert!(b.configure(1, armed(3, 12, 8)));
    b.set_worker(1, true);
    let i = b.index_of(1).unwrap();
    b.agents[i].maneuver = Maneuver::Advance { x: 9, y: 0 };
    b.agents[i].order = Order::Move { x: 3, y: 0 };
    b.tick();
    let i = b.index_of(1).unwrap();
    assert!(
        matches!(b.agents[i].order, Order::Move { x: 3, y: 0 }),
        "worker Advance must not replace harvest gather Move"
    );
    assert_eq!(b.agents[i].maneuver, Maneuver::Advance { x: 9, y: 0 });
}

#[test]
fn attack_move_and_guard_keep_deployment_while_scatter_retracts_it() {
    // Secondary + brace so leave_stance / is_deployed are meaningful once stance lands.
    let mut b = Battle::new(
        9,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 3, 1),
        ],
        open_map(9, 3),
    );
    b.set_campaign(true);
    let dual = UnitSpec {
        max_hp: 100,
        targets: TARGETS_ALL,
        range_256: 3 * 256,
        damage: 10,
        rof: 8,
        speed: 4,
        armor: 0,
        verses: [1000; 11],
        secondary: Some(WeaponSpec {
            targets: TARGETS_ALL,
            range_256: 5 * 256,
            damage: 12,
            rof: 10,
            verses: [1000; 11],
        }),
    };
    assert!(b.configure(1, dual));
    assert!(b.configure(2, dual));
    assert!(b.configure(3, dual));
    assert!(b.configure_stance(1, true));
    assert!(b.configure_stance(2, true));
    assert!(b.configure_stance(3, true));
    assert!(b.toggle_stance(1));
    assert!(b.toggle_stance(2));
    assert!(b.toggle_stance(3));
    assert!(b.is_deployed(1));
    assert!(b.is_deployed(2));
    assert!(b.is_deployed(3));

    b.guard(&[1]);
    assert!(b.is_deployed(1), "guard must not undeploy");

    b.attack_move(&[2], 7, 1);
    assert!(b.is_deployed(2), "a ground advance cannot retract a post");
    assert_eq!(b.agents[1].order, Order::Idle);

    b.scatter(&[3]);
    assert!(!b.is_deployed(3), "scatter undeploys");
}

/// Scripted pick sequence: each call consumes the next value (no clamp).
struct Picks<'a> {
    values: &'a [u32],
    at: usize,
    calls: u32,
}

impl<'a> Picks<'a> {
    fn new(values: &'a [u32]) -> Self {
        Self {
            values,
            at: 0,
            calls: 0,
        }
    }

    fn call(&mut self, _n: u32) -> u32 {
        self.calls = self.calls.saturating_add(1);
        let v = self.values.get(self.at).copied().unwrap_or(0);
        self.at = self.at.saturating_add(1);
        v
    }
}

fn camp_open(w: i32, h: i32, units: Vec<Unit>) -> Battle {
    let mut b = Battle::new(w, h, units, open_map(w, h));
    b.set_campaign(true);
    b
}

fn order_xy(b: &Battle, id: u32) -> Option<(i32, i32)> {
    let i = b.index_of(id)?;
    match b.agents[i].order {
        Order::Move { x, y } => Some((x, y)),
        _ => None,
    }
}

#[test]
fn script_scatter_one_eight_directions_and_real_step() {
    // Offset index → (dx, dy) for radius-1 row-major pool.
    let dirs: [(u32, i32, i32); 8] = [
        (0, -1, -1),
        (1, 0, -1),
        (2, 1, -1),
        (3, -1, 0),
        (5, 1, 0),
        (6, -1, 1),
        (7, 0, 1),
        (8, 1, 1),
    ];
    for (offset, dx, dy) in dirs {
        let mut b = camp_open(
            7,
            7,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
                u(9, SIDE_ENEMY, KIND_BASE, 6, 6),
            ],
        );
        assert!(b.configure(1, unarmed_mobile()));
        // Non-zero scale selects the real ground 8-neighbor step path.
        assert!(b.configure_motion(1, 100));
        let pick_vals = [offset];
        let mut picks = Picks::new(&pick_vals);
        assert!(b.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));
        assert_eq!(order_xy(&b, 1), Some((3 + dx, 3 + dy)));
        // One legal step on open ground (including diagonals).
        b.tick();
        let u1 = b.units().iter().find(|x| x.id == 1).unwrap();
        assert_eq!((u1.x, u1.y), (3 + dx, 3 + dy));
    }
}

#[test]
fn script_scatter_one_discards_center_then_moves() {
    let mut b = camp_open(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
    );
    assert!(b.configure(1, unarmed_mobile()));
    // Draw center (index 4), then east (offset 5 now at index 4).
    let mut picks = Picks::new(&[4, 4]);
    assert!(b.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));
    assert_eq!(order_xy(&b, 1), Some((3, 2)));
    assert!(picks.calls >= 2);
}

#[test]
fn script_scatter_one_skips_oob_empty_draw_and_last_unsampled() {
    // Corner unit: NW pool cells are OOB; empty draw then a valid east cell.
    let mut b = camp_open(
        4,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(9, SIDE_ENEMY, KIND_BASE, 3, 3),
        ],
    );
    assert!(b.configure(1, unarmed_mobile()));
    // len=9 empty draw (9), then index 5 → offset 5 → (1,0).
    let mut picks = Picks::new(&[9, 5]);
    assert!(b.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));
    assert_eq!(order_xy(&b, 1), Some((1, 0)));

    // Last entry is taken without calling pick: corner unit, block the two
    // earlier in-bounds neighbors so only SE remains when len==1.
    let mut terrain = open_map(3, 3);
    terrain[1] = true; // (1,0)
    terrain[3] = true; // (0,1)
    let mut b2 = Battle::new(
        3,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(9, SIDE_ENEMY, KIND_BASE, 2, 2),
        ],
        terrain,
    );
    b2.set_campaign(true);
    assert!(b2.configure(1, unarmed_mobile()));
    // Remove 8 of 9 via head index; leave offset 8 → (1,1).
    let drain = [0u32, 0, 0, 0, 0, 0, 0, 0];
    let mut picks2 = Picks::new(&drain);
    let before = picks2.calls;
    assert!(b2.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks2.call(n)));
    assert_eq!(picks2.calls, before + 8);
    assert_eq!(order_xy(&b2, 1), Some((1, 1)));
}

#[test]
fn script_scatter_one_prefers_clear_over_blocked_and_fallback() {
    // (3,2) blocked terrain; (4,3) occupied; prefer clear (2,3) via pick order.
    let mut blocked = open_map(7, 7);
    blocked[2 * 7 + 3] = true; // (3,2)
    let mut b = Battle::new(
        7,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 4, 3),
            u(9, SIDE_ENEMY, KIND_BASE, 6, 6),
        ],
        blocked,
    );
    b.set_campaign(true);
    assert!(b.configure(1, unarmed_mobile()));
    assert!(b.configure(
        2,
        UnitSpec {
            max_hp: 100,
            targets: 0,
            range_256: 0,
            damage: 0,
            rof: 0,
            speed: 0,
            armor: 0,
            verses: [0; 11],
            secondary: None,
        },
    ));
    // First draw offset 1 → (3,2) blocked; then offset 5 → (4,3) occupied;
    // then offset 3 → (2,3) clear.
    // Pool shifts after each splice: pick 1 → offset 1; pick 4 → offset 5;
    // pick 2 → offset 3.
    let mut picks = Picks::new(&[1, 4, 2]);
    assert!(b.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));
    assert_eq!(order_xy(&b, 1), Some((2, 3)), "must prefer clear cell");

    // All yielded neighbors blocked/occupied → still issues Move to last draw.
    let mut wall = open_map(3, 3);
    for cell in wall.iter_mut() {
        *cell = true;
    }
    wall[4] = false; // only center free (1,1)
    let mut stuck = Battle::new(
        3,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(9, SIDE_ENEMY, KIND_BASE, 0, 0),
        ],
        wall,
    );
    stuck.set_campaign(true);
    // Enemy base sits on blocked cell occupancy; neighbors are blocked terrain.
    assert!(stuck.configure(1, unarmed_mobile()));
    // First draw east (offset 5); later default head draws (0) leave SE last.
    let mut picks_fb = Picks::new(&[5]);
    assert!(stuck.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks_fb.call(n)));
    assert_eq!(
        order_xy(&stuck, 1),
        Some((2, 2)),
        "default-0 drain keeps SE fallback"
    );

    // Explicit sequence leaves east as the unsampled final entry.
    let mut wall_e = open_map(3, 3);
    for cell in wall_e.iter_mut() {
        *cell = true;
    }
    wall_e[4] = false; // only center free (1,1)
    let mut leave_east = Battle::new(
        3,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(9, SIDE_ENEMY, KIND_BASE, 0, 0),
        ],
        wall_e,
    );
    leave_east.set_campaign(true);
    assert!(leave_east.configure(1, unarmed_mobile()));
    // [0,0,0,0,0,1,1,1] removes all but offset 5; len==1 takes east without pick.
    let leave = [0u32, 0, 0, 0, 0, 1, 1, 1];
    let mut picks_e = Picks::new(&leave);
    let before_e = picks_e.calls;
    assert!(leave_east.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks_e.call(n)));
    assert_eq!(picks_e.calls, before_e + 8, "final cell must not re-draw");
    assert_eq!(order_xy(&leave_east, 1), Some((2, 1)));
}

#[test]
fn script_scatter_one_rejects_fly_control_dead_side_and_no_cell() {
    let mut b = camp_open(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 1, 2),
            u(3, SIDE_PLAYER, KIND_INFANTRY, 3, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
    );
    assert!(b.configure(1, unarmed_mobile()));
    assert!(b.configure(2, unarmed_mobile()));
    assert!(b.configure(3, unarmed_mobile()));
    assert!(b.set_mobility(3, MOBILITY_FLY));

    let mut idle = Picks::new(&[5]);
    let order1 = b.agents[b.index_of(1).unwrap()].order;

    // Non-campaign / wrong side / missing / fly.
    b.set_campaign(false);
    assert!(!b.script_scatter_one(SIDE_PLAYER, 1, &mut |n| idle.call(n)));
    b.set_campaign(true);
    assert!(!b.script_scatter_one(SIDE_ENEMY, 1, &mut |n| idle.call(n)));
    assert!(!b.script_scatter_one(SIDE_PLAYER, 99, &mut |n| idle.call(n)));
    assert!(!b.script_scatter_one(SIDE_PLAYER, 3, &mut |n| idle.call(n)));
    assert_eq!(b.agents[b.index_of(1).unwrap()].order, order1);
    assert!(b.order_idle(3));

    // Dead.
    let i2 = b.index_of(2).unwrap();
    b.units[i2].hp = 0;
    assert!(!b.script_scatter_one(SIDE_ENEMY, 2, &mut |n| idle.call(n)));

    // Mind-controlled: side flips; old side rejected, new side may scatter.
    let mut mc = camp_open(
        6,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 1),
            u(9, SIDE_ENEMY, KIND_BASE, 5, 3),
        ],
    );
    let verses = [1000; 11];
    assert!(mc.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: TARGETS_ALL,
            range_256: 3 * 256,
            damage: 1,
            rof: 12,
            speed: 4,
            armor: 0,
            verses,
            secondary: None,
        },
    ));
    assert!(mc.configure_special(
        1,
        super::super::Special {
            capacity: 1,
            ..super::super::Special::default()
        },
    ));
    assert!(mc.configure(2, unarmed_mobile()));
    let ai = mc.index_of(1).unwrap();
    let ti = mc.index_of(2).unwrap();
    assert!(mc.control_fire(ai, ti));
    assert!(mc.is_controlled(2));
    assert_eq!(mc.units[mc.index_of(2).unwrap()].side, SIDE_PLAYER);
    let mut p_old = Picks::new(&[5]);
    assert!(!mc.script_scatter_one(SIDE_ENEMY, 2, &mut |n| p_old.call(n)));
    let mut p_new = Picks::new(&[5]);
    assert!(mc.script_scatter_one(SIDE_PLAYER, 2, &mut |n| p_new.call(n)));
    assert_eq!(order_xy(&mc, 2), Some((3, 1)));

    // 1×1 map: only center in pool → discarded → no cell.
    let mut tiny = camp_open(
        1,
        1,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            u(9, SIDE_ENEMY, KIND_BASE, 0, 0),
        ],
    );
    assert!(tiny.configure(1, unarmed_mobile()));
    let mut p_none = Picks::new(&[0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert!(!tiny.script_scatter_one(SIDE_PLAYER, 1, &mut |n| p_none.call(n)));
    assert!(tiny.order_idle(1));
}

#[test]
fn script_scatter_one_leaves_player_scatter_path_intact() {
    let mut b = camp_open(
        9,
        9,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(2, SIDE_PLAYER, KIND_INFANTRY, 4, 4),
            u(9, SIDE_ENEMY, KIND_BASE, 8, 8),
        ],
    );
    b.scatter(&[1, 2]);
    let mut cells = Vec::new();
    for id in [1u32, 2] {
        let Order::Move { x, y } = b.agents[b.index_of(id).unwrap()].order else {
            panic!("player scatter must still assign Move");
        };
        cells.push((x, y));
    }
    cells.sort_unstable();
    cells.dedup();
    assert_eq!(cells.len(), 2);

    // Script path is independent and does not use group-center scatter.
    let mut s = camp_open(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
    );
    assert!(s.configure(1, unarmed_mobile()));
    let mut picks = Picks::new(&[5]);
    assert!(s.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));
    assert_eq!(order_xy(&s, 1), Some((3, 2)));
    assert!(!s.agents[s.index_of(1).unwrap()].path_outside);
}

#[test]
fn script_scatter_one_immobile_and_ended_reject() {
    let mut b = camp_open(
        4,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(9, SIDE_ENEMY, KIND_BASE, 3, 3),
        ],
    );
    assert!(b.configure(
        1,
        UnitSpec {
            max_hp: 100,
            targets: 0,
            range_256: 0,
            damage: 0,
            rof: 0,
            speed: 0,
            armor: 0,
            verses: [0; 11],
            secondary: None,
        },
    ));
    let mut picks = Picks::new(&[5]);
    assert!(!b.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));

    let mut done = camp_open(
        4,
        4,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(9, SIDE_ENEMY, KIND_BASE, 3, 3),
        ],
    );
    assert!(done.configure(1, unarmed_mobile()));
    done.end_campaign(SIDE_PLAYER);
    assert!(!done.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));
}

#[test]
fn script_scatter_one_playable_mask_excludes_and_preserves_fallback() {
    // Non-rect mask: only a plus-shaped playable region around (2,2).
    // Neighbors NW/NE/SW/SE are in-bounds storage but unplayable.
    let mut mask = vec![false; 5 * 5];
    for &(x, y) in &[(2, 1), (1, 2), (2, 2), (3, 2), (2, 3)] {
        mask[(y as usize) * 5 + (x as usize)] = true;
    }
    let mut b = Battle::new(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
        open_map(5, 5),
    );
    b.set_campaign(true);
    assert!(b.set_playable(mask));
    assert!(b.configure(1, unarmed_mobile()));

    // Draw unplayable NW (offset 0) then playable east (offset 5).
    // Pool after removing offset 0: [1,2,3,4,5,6,7,8]; index 4 → offset 5.
    let mut picks = Picks::new(&[0, 4]);
    assert!(b.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));
    assert_eq!(order_xy(&b, 1), Some((3, 2)));
    assert!(!b.agents[b.index_of(1).unwrap()].path_outside);
    b.tick();
    let u1 = b.units().iter().find(|x| x.id == 1).unwrap();
    assert_eq!(
        (u1.x, u1.y),
        (3, 2),
        "must actually step onto playable cell"
    );

    // Sole legal neighbor: only east playable among the eight.
    let mut sole = vec![false; 5 * 5];
    sole[2 * 5 + 2] = true; // center
    sole[2 * 5 + 3] = true; // (3,2)
    let mut b_sole = Battle::new(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
        open_map(5, 5),
    );
    b_sole.set_campaign(true);
    assert!(b_sole.set_playable(sole));
    assert!(b_sole.configure(1, unarmed_mobile()));
    // Drain head until only offset 5 remains among playable draws; pick east early.
    let mut p_sole = Picks::new(&[5]);
    assert!(b_sole.script_scatter_one(SIDE_PLAYER, 1, &mut |n| p_sole.call(n)));
    assert_eq!(order_xy(&b_sole, 1), Some((3, 2)));

    // Center playable, every neighbor unplayable → no destination.
    let mut island = vec![false; 5 * 5];
    island[2 * 5 + 2] = true;
    let mut b_none = Battle::new(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
        open_map(5, 5),
    );
    b_none.set_campaign(true);
    assert!(b_none.set_playable(island));
    assert!(b_none.configure(1, unarmed_mobile()));
    let mut p_none = Picks::new(&[0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert!(!b_none.script_scatter_one(SIDE_PLAYER, 1, &mut |n| p_none.call(n)));
    assert!(b_none.order_idle(1));

    // Blocked playable fallback must survive later unplayable empty draws.
    // Only center + east are playable; east is blocked terrain. Other
    // in-bounds neighbors stay open but unplayable so later draws cannot
    // become a clear destination or overwrite the blocked fallback.
    let mut fb_mask = vec![false; 5 * 5];
    fb_mask[2 * 5 + 2] = true; // center
    fb_mask[2 * 5 + 3] = true; // (3,2)
    let mut fb_terrain = open_map(5, 5);
    fb_terrain[2 * 5 + 3] = true; // (3,2) blocked
    let mut b_fb = Battle::new(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
        fb_terrain,
    );
    b_fb.set_campaign(true);
    assert!(b_fb.set_playable(fb_mask));
    assert!(b_fb.configure(1, unarmed_mobile()));
    // First: offset 5 → (3,2) blocked playable fallback.
    // Then: offset 0 → (1,1) in-bounds unplayable open — must not replace.
    // Remaining draws exhaust without a clear playable cell.
    let mut p_fb = Picks::new(&[5, 0, 0, 0, 0, 0, 0, 0]);
    assert!(b_fb.script_scatter_one(SIDE_PLAYER, 1, &mut |n| p_fb.call(n)));
    assert_eq!(
        order_xy(&b_fb, 1),
        Some((3, 2)),
        "unplayable empty must not displace blocked playable fallback"
    );

    // Empty-draw budget must terminate (no infinite loop on stuck pick).
    let mut stuck_calls = 0u32;
    let mut b_loop = camp_open(
        3,
        3,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
            u(9, SIDE_ENEMY, KIND_BASE, 2, 2),
        ],
    );
    assert!(b_loop.configure(1, unarmed_mobile()));
    let _ = b_loop.script_scatter_one(SIDE_PLAYER, 1, &mut |_n| {
        stuck_calls = stuck_calls.saturating_add(1);
        255
    });
    assert!(
        stuck_calls <= 65,
        "empty-draw budget must bound pick retries, got {stuck_calls}"
    );
}

#[test]
fn script_scatter_pending_waits_completes_and_death() {
    let mut b = camp_open(
        7,
        7,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 3, 3),
            u(9, SIDE_ENEMY, KIND_BASE, 6, 6),
        ],
    );
    assert!(b.configure(1, unarmed_mobile()));
    assert!(b.configure_motion(1, 100));
    assert!(!b.script_scatter_pending(1));
    assert!(!b.script_scatter_pending(99), "missing id is not pending");

    let pick_vals = [5u32]; // east (4,3)
    let mut picks = Picks::new(&pick_vals);
    assert!(b.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));
    assert!(
        b.script_scatter_pending(1),
        "issued Move must keep scatter pending"
    );
    assert_eq!(order_xy(&b, 1), Some((4, 3)));

    // Drive the real step; arrival may clear Move while scaled stride cools.
    b.tick();
    let u1 = b.units().iter().find(|x| x.id == 1).unwrap();
    assert_eq!((u1.x, u1.y), (4, 3));
    assert!(
        b.script_scatter_pending(1),
        "arrival tick must stay pending while Move or last stride cools"
    );

    // Drain cooldown / settle without re-issuing.
    for _ in 0..32 {
        if !b.script_scatter_pending(1) {
            break;
        }
        b.tick();
    }
    assert!(
        !b.script_scatter_pending(1),
        "settled idle unit must clear pending"
    );
    assert!(b.order_idle(1));

    // Auto Guard / Attack without this move's in-transit stride must not block.
    let i = b.index_of(1).unwrap();
    b.agents[i].order = Order::Guard { target: 9 };
    b.agents[i].move_cooldown = 0;
    b.agents[i].motion.stride = 0;
    assert!(
        !b.script_scatter_pending(1),
        "auto Guard without stride cool must not stay pending"
    );
    b.agents[i].order = Order::Attack { target: 9 };
    assert!(
        !b.script_scatter_pending(1),
        "auto Attack without stride cool must not stay pending"
    );
    // Scaled last-stride cool alone still counts as pending.
    b.agents[i].order = Order::Idle;
    b.agents[i].move_cooldown = 3;
    b.agents[i].motion.stride = 3;
    assert!(b.script_scatter_pending(1));

    // Death clears pending.
    b.units[i].hp = 0;
    assert!(!b.script_scatter_pending(1));
}

#[test]
fn script_scatter_height_delta_one_ok_two_blocked_fallback_and_none() {
    // Height delta 1: east cell eligible and preferred.
    let mut b = camp_open(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
    );
    assert!(b.configure(1, unarmed_mobile()));
    let mut levels = vec![2u8; 25];
    levels[2 * 5 + 3] = 3; // (3,2) delta 1
    assert!(b.set_ground_levels(levels));
    let pick_vals = [5u32];
    let mut picks = Picks::new(&pick_vals);
    assert!(b.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks.call(n)));
    assert_eq!(order_xy(&b, 1), Some((3, 2)));

    // Height delta 2: east rejected; next clear west (delta 0) wins.
    let mut b2 = camp_open(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
    );
    assert!(b2.configure(1, unarmed_mobile()));
    let mut levels2 = vec![2u8; 25];
    levels2[2 * 5 + 3] = 4; // (3,2) cliff vs start
    assert!(b2.set_ground_levels(levels2));
    // First draw east (offset 5) burned as height-ineligible; then west (offset 3).
    // After removing offset 5 at index 5: pool [0,1,2,3,4,6,7,8]; index 3 → offset 3.
    let pick_vals2 = [5u32, 3];
    let mut picks2 = Picks::new(&pick_vals2);
    assert!(b2.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks2.call(n)));
    assert_eq!(order_xy(&b2, 1), Some((1, 2)));

    // Only east blocked; other neighbors same height and clear → prefer NW (1,1).
    let mut terrain = open_map(5, 5);
    terrain[2 * 5 + 3] = true; // (3,2) blocked
    let mut stuck = Battle::new(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
        terrain,
    );
    stuck.set_campaign(true);
    assert!(stuck.configure(1, unarmed_mobile()));
    let mut levels_fb = vec![1u8; 25];
    levels_fb[2 * 5 + 3] = 2; // delta 1 keeps east height-ok but blocked
    assert!(stuck.set_ground_levels(levels_fb));
    let pick_fb = [5u32];
    let mut picks_fb = Picks::new(&pick_fb);
    assert!(stuck.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks_fb.call(n)));
    assert_eq!(
        order_xy(&stuck, 1),
        Some((1, 1)),
        "clear same-height neighbor preferred over blocked east"
    );

    // Other neighbors cliffed (delta >= 2); only east height-ok but blocked → fallback.
    let mut terrain_e = open_map(5, 5);
    terrain_e[2 * 5 + 3] = true; // (3,2) blocked
    let mut only_east = Battle::new(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
        terrain_e,
    );
    only_east.set_campaign(true);
    assert!(only_east.configure(1, unarmed_mobile()));
    let mut levels_e = vec![0u8; 25];
    levels_e[2 * 5 + 2] = 2; // start
    for &(x, y) in &[(1, 1), (2, 1), (3, 1), (1, 2), (1, 3), (2, 3), (3, 3)] {
        levels_e[(y as usize) * 5 + (x as usize)] = 0; // delta 2 cliffs
    }
    levels_e[2 * 5 + 3] = 3; // east delta 1, still blocked
    assert!(only_east.set_ground_levels(levels_e));
    let pick_only = [5u32];
    let mut picks_only = Picks::new(&pick_only);
    assert!(only_east.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks_only.call(n)));
    assert_eq!(
        order_xy(&only_east, 1),
        Some((3, 2)),
        "sole height-ok blocked cell remains fallback"
    );

    // All eight neighbors cliffed → no destination.
    let mut none = camp_open(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
    );
    assert!(none.configure(1, unarmed_mobile()));
    let mut cliff = vec![0u8; 25];
    cliff[2 * 5 + 2] = 0; // start
    for &(x, y) in &[
        (1, 1),
        (2, 1),
        (3, 1),
        (1, 2),
        (3, 2),
        (1, 3),
        (2, 3),
        (3, 3),
    ] {
        cliff[(y as usize) * 5 + (x as usize)] = 2; // delta 2
    }
    assert!(none.set_ground_levels(cliff));
    let pick_none = [0u32, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut picks_none = Picks::new(&pick_none);
    assert!(!none.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks_none.call(n)));
    assert!(none.order_idle(1));
    assert!(!none.script_scatter_pending(1));

    // Empty ground_levels keeps flat behaviour (no height gate).
    let mut flat = camp_open(
        5,
        5,
        vec![
            u(1, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            u(9, SIDE_ENEMY, KIND_BASE, 4, 4),
        ],
    );
    assert!(flat.configure(1, unarmed_mobile()));
    assert!(flat.ground_levels.is_empty());
    let pick_flat = [5u32];
    let mut picks_flat = Picks::new(&pick_flat);
    assert!(flat.script_scatter_one(SIDE_PLAYER, 1, &mut |n| picks_flat.call(n)));
    assert_eq!(order_xy(&flat, 1), Some((3, 2)));
}

#[test]
fn a_frozen_ground_unit_still_sparkles_on_the_dispatch_boundary() {
    let mut b = Battle::new(
        8,
        8,
        vec![
            u(1, SIDE_PLAYER, KIND_TANK, 1, 1),
            u(2, SIDE_ENEMY, KIND_BASE, 6, 6),
        ],
        open_map(8, 8),
    );
    b.hold_chrono(1, 48);
    b.hold_chrono(2, 48);
    for tick in [23, 24, 25, 48] {
        b.tick = tick;
        b.update_maneuvers(&|_, _, _| true);
    }
    let sparkles: Vec<_> = b
        .combat_visuals()
        .iter()
        .filter_map(|event| {
            matches!(
                event.kind,
                crate::battle::CombatVisualKind::ChronoSparkle(_)
            )
            .then_some((event.tick, event.target))
        })
        .collect();
    assert_eq!(sparkles, [(24, 1)]);
}
