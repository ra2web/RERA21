use super::*;
use crate::battle::{
    Ballistics, GunMount, KIND_BASE, SIDE_ENEMY, SIDE_PLAYER, TARGETS_GROUND, Unit, UnitSpec,
};
use alloc::vec;

fn mount() -> GunMount {
    GunMount {
        flh: [100, 0, 200],
        ..Default::default()
    }
}

/// An emitter at (2, 2) that fires every ten steps, a vehicle at (6, 2)
/// and a 3 by 2 structure at (2, 5).
fn field_battle() -> Battle {
    let unit = |id, side, kind, x, y| Unit {
        id,
        side,
        x,
        y,
        kind,
        hp: 1000,
    };
    let mut b = Battle::new(
        12,
        12,
        vec![
            unit(1, SIDE_PLAYER, KIND_TANK, 2, 2),
            unit(2, SIDE_ENEMY, KIND_TANK, 6, 2),
            unit(3, SIDE_ENEMY, KIND_BASE, 2, 5),
        ],
        vec![false; 144],
    );
    assert!(b.reserve_structure(3, 3, 2));
    let spec = UnitSpec {
        max_hp: 1000,
        targets: TARGETS_GROUND,
        range_256: 8 * 256,
        damage: 1,
        rof: 10,
        speed: 0,
        armor: 0,
        verses: [1000; 11],
        secondary: None,
    };
    let idle = UnitSpec {
        targets: 0,
        damage: 0,
        ..spec
    };
    assert!(b.configure(1, spec));
    assert!(b.configure(2, idle) && b.configure(3, idle));
    let gun = Ballistics {
        magnetic: true,
        edge_1000: 1000,
        mount: mount(),
        ..Default::default()
    };
    assert!(b.configure_ballistics(1, gun, Ballistics::default()));
    b
}

fn span(b: &Battle) -> Option<FieldSpan> {
    assert!(b.projectiles.fields.len() < 2);
    b.magnetic_fields().next().map(|(source, _, span)| {
        assert_eq!(source, 1);
        span
    })
}

/// Steps up to and including the first shot.
fn fire(b: &mut Battle) -> FieldSpan {
    for _ in 0..200 {
        assert_eq!(span(b), None);
        b.tick();
        if !b.shots().is_empty() {
            return span(b).expect("the shot opens a field");
        }
    }
    panic!("no shot");
}

#[test]
fn one_field_grows_from_the_first_shot_and_outlasts_the_reload() {
    let mut b = field_battle();
    b.attack(&[1], 2);
    let first = fire(&mut b);
    assert_eq!((first.front, first.tail, first.phase), (2, 0, 99));
    let mut shots = 0;
    for step in 1..200 {
        b.tick();
        shots += b.shots().len();
        let now = span(&b).expect("the field lasts as long as the order");
        assert_eq!(i32::from(now.front), (2 + step).min(20));
        assert_eq!(now.tail, 0);
        // 99 down to 19 once, then 63 down to 19 over and over.
        let phase = if step <= 80 {
            99 - step
        } else {
            63 - (step - 81) % 45
        };
        assert_eq!(i32::from(now.phase), phase, "step {step}");
    }
    assert!(shots > 10);
}

#[test]
fn ripples_leave_a_vehicle_but_run_towards_a_structure_and_a_cell() {
    let muzzle = |b: &Battle, cell| {
        let (yaw, hull) = b.fire_bearings(0, cell);
        b.shell_origin(0, mount(), yaw, hull)
    };
    let up = |[x, y, z]: [i32; 3]| [x, y, z + LIFT];

    let mut b = field_battle();
    b.attack(&[1], 2);
    let field = fire(&mut b);
    let (vehicle, gun) = ([6 * 256, 2 * 256, 0], muzzle(&b, (6, 2)));
    assert_eq!((field.near, field.far), (vehicle, up(gun)));
    assert_eq!(field.release, [vehicle, up(gun)]);

    let mut b = field_battle();
    b.attack(&[1], 3);
    let field = fire(&mut b);
    let (foundation, gun) = ([3 * 256, 5 * 256 + 128, 0], muzzle(&b, (2, 5)));
    assert_eq!((field.near, field.far), (gun, up(foundation)));
    assert_eq!(field.release, [foundation, up(gun)]);

    let mut b = field_battle();
    b.agents[0].order = Order::AttackGround {
        x: 6,
        y: 6,
        scenery: false,
    };
    b.open_field(1, 0, (6, 6));
    b.advance_fields();
    let field = span(&b).unwrap();
    let ends = (muzzle(&b, (6, 6)), up([6 * 256, 6 * 256, 0]));
    assert_eq!((field.near, field.far), ends);
}

#[test]
fn a_field_follows_a_lifted_vehicle_and_keeps_its_first_direction() {
    let mut b = field_battle();
    b.agents[0].order = Order::Attack { target: 2 };
    b.open_field(1, 2, (6, 2));
    b.advance_fields();
    let release = span(&b).unwrap().release;
    b.units[1].x = 5;
    b.agents[1].motion.air_height = 300;
    b.advance_fields();
    let field = span(&b).unwrap();
    assert_eq!(field.near, [5 * 256, 2 * 256, 300]);
    assert_eq!(field.release, release);
}

#[test]
fn a_field_freezes_and_empties_when_its_order_ends() {
    type End = fn(&mut Battle);
    let ends: [End; 4] = [
        |b| b.agents[0].order = Order::Idle,
        |b| b.agents[0].order = Order::Attack { target: 3 },
        |b| b.units[1].hp = 0,
        |b| b.units[0].hp = 0,
    ];
    for (case, end) in ends.into_iter().enumerate() {
        for grown in [3, 40] {
            let mut b = field_battle();
            b.agents[0].order = Order::Attack { target: 2 };
            b.open_field(1, 2, (6, 2));
            for _ in 0..grown {
                b.advance_fields();
            }
            let open = span(&b).unwrap();
            end(&mut b);
            b.units[1].x = 9;
            for tail in 1..open.front {
                b.advance_fields();
                // A later shot waits until the old field is gone.
                b.open_field(1, 3, (2, 5));
                let now = span(&b).unwrap();
                assert_eq!((now.near, now.far), (open.near, open.far), "case {case}");
                assert_eq!((now.tail, now.front), (tail, open.front), "case {case}");
                // The target coming back does not open it again.
                b.agents[0].order = Order::Attack { target: 2 };
            }
            b.advance_fields();
            assert_eq!(span(&b), None, "case {case}");
        }
    }
}

#[test]
fn a_released_vehicle_closes_the_field() {
    let mut b = field_battle();
    b.configure_magnetic_motion(2, [24, 8, 32, 8, 4, 0, 0]);
    b.agents[0].order = Order::Attack { target: 2 };
    assert!(b.status_magnetic_acquire(0, 1, 5000));
    b.open_field(1, 2, (6, 2));
    b.advance_fields();
    b.advance_fields();
    assert_eq!(span(&b).unwrap().tail, 0);
    b.agents[0].order = Order::Idle;
    b.tick_status();
    b.agents[0].order = Order::Attack { target: 2 };
    assert!(b.magnet_released(1, 2));
    b.advance_fields();
    assert_eq!(span(&b).unwrap().tail, 1);
}

#[test]
fn a_field_is_a_picture_and_leaves_the_stamps_alone() {
    let mut b = field_battle();
    let (save, sync) = (b.save_stamp(), b.sync_stamp());
    b.agents[0].order = Order::Attack { target: 2 };
    let mut other = field_battle();
    other.agents[0].order = Order::Attack { target: 2 };
    b.open_field(1, 2, (6, 2));
    assert_eq!(b.projectiles.fields.len(), 1);
    assert_eq!(b.save_stamp(), other.save_stamp());
    assert_eq!(b.sync_stamp(), other.sync_stamp());
    assert_ne!((save, sync), (b.save_stamp(), b.sync_stamp()));
}

#[test]
fn navigation_cannot_steer_a_magnetic_passenger_during_lift_or_drop() {
    for campaign in [false, true] {
        let mut b = field_battle();
        b.set_campaign(campaign);
        b.agents[1].spec.as_mut().unwrap().speed = 10;
        b.agents[0].spec.as_mut().unwrap().damage = 5000;
        assert!(b.configure_warhead(
            1,
            0,
            crate::battle::WarheadEffects {
                is_locomotor: true,
                ..Default::default()
            }
        ));
        b.configure_magnetic_motion(2, [500, 5, 14, 2, 5, 40, 150]);
        b.attack(&[1], 2);
        fire(&mut b);
        b.tick();
        assert!(b.holding_magnet(1, 2));
        let redirect = |battle: &mut Battle| {
            if campaign {
                battle.script_move(SIDE_ENEMY, &[2], 9, 9);
            } else {
                battle.ai_move(&[2], 9, 9);
            }
        };
        let mut crossed = false;
        let mut dropping = false;
        for step in 0..160 {
            if step == 85 {
                b.agents[0].order = Order::Idle;
            }
            redirect(&mut b);
            b.tick();
            let body = b.units[1];
            assert_eq!(body.y, 2, "tick {step} campaign {campaign}");
            crossed |= body.x < 6;
            dropping |= b.magnet_released(1, 2);
            if !b.is_magnet_lifted(2) {
                break;
            }
        }
        assert!(crossed && dropping);
        assert_eq!(b.air_height(2), 0);
        assert_eq!(b.agents[1].mobility, crate::battle::MOBILITY_LAND);
        redirect(&mut b);
        assert!(matches!(b.agents[1].order, Order::Move { .. }));
    }
}
