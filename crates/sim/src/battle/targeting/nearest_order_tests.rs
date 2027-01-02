use super::super::abilities::UnitAbilityBind;
use super::super::{KIND_TANK, MOBILITY_FLY, SIDE_ENEMY, SIDE_PLAYER, default_hp};
use super::*;
use alloc::vec;
use core::cell::RefCell;

/// Roster scan that tests eligibility before distance.
fn reference(
    b: &Battle,
    observer: usize,
    select: impl Fn(usize) -> Option<u32>,
) -> Option<(usize, u32)> {
    let origin = b.units[observer];
    let mut best = None;
    let mut key = (i32::MAX, u32::MAX);
    for (ui, u) in b.units.iter().enumerate() {
        if ui == observer
            || u.hp <= 0
            || !b.hostile_contact(observer, ui)
            || !b.acquisition_candidate(observer, ui)
            || !b.auto_target_visible(observer, ui)
        {
            continue;
        }
        let score = (chebyshev(origin.x, origin.y, u.x, u.y), u.id);
        if score < key
            && let Some(payload) = select(ui)
        {
            best = Some((ui, payload));
            key = score;
        }
    }
    best
}

#[test]
fn ranking_before_eligibility_keeps_the_winner_and_the_selector_calls() {
    let unit = |id, side, x, y| Unit {
        id,
        side,
        x,
        y,
        hp: default_hp(KIND_TANK),
        kind: KIND_TANK,
    };
    let mut b = Battle::new(
        32,
        16,
        vec![
            unit(1, SIDE_PLAYER, 1, 8),
            unit(2, SIDE_PLAYER, 7, 8),
            unit(3, SIDE_ENEMY, 4, 8),
            unit(4, SIDE_ENEMY, 5, 8),
            unit(5, SIDE_PLAYER, 6, 8),
            unit(6, SIDE_PLAYER, 20, 8),
            unit(7, SIDE_PLAYER, 8, 8),
            unit(8, SIDE_PLAYER, 10, 8),
            unit(9, SIDE_PLAYER, 4, 3),
            unit(10, SIDE_PLAYER, 9, 8),
        ],
        vec![false; 32 * 16],
    );
    assert!(b.set_mobility(1, MOBILITY_FLY));
    b.abilities.ensure_len(b.units.len());
    assert!(b.configure_abilities(
        2,
        UnitAbilityBind {
            cloakable: true,
            ..UnitAbilityBind::default()
        },
    ));
    b.tick_abilities();
    assert!(b.is_cloaked(2));
    b.test_set_unit_hp(5, 0);
    b.test_set_unit_xy(6, i32::MIN, i32::MIN);
    assert!(b.units[5].in_parasite_limbo());
    // Off the grid, so the index visits it after the unit it ties with.
    b.test_set_unit_xy(1, -1, 8);

    // Unit 7 is the nearest eligible contact, but no weapon accepts it.
    for (winner, calls) in [(0, vec![0, 6]), (8, vec![6, 7, 8])] {
        let seen = RefCell::new(Vec::new());
        let select = |i: usize| {
            seen.borrow_mut().push(i);
            (b.units[i].id != 7).then_some(b.units[i].id)
        };
        let expected = reference(&b, 2, select);
        assert_eq!(expected, Some((winner, b.units[winner].id)));
        assert_eq!(seen.take(), calls);

        b.invalidate_targeting_index();
        let select = |i: usize| {
            seen.borrow_mut().push(i);
            (b.units[i].id != 7).then_some(b.units[i].id)
        };
        assert_eq!(b.nearest_hostile_from_cell(2, 12, select), expected);
        assert_eq!(seen.take(), calls);

        b.prepare_targeting_index();
        assert!(b.targeting.as_ref().unwrap().ready);
        let select = |i: usize| (b.units[i].id != 7).then_some(b.units[i].id);
        assert_eq!(b.nearest_hostile_from_cell(2, 12, select), expected);

        b.test_set_unit_hp(1, 0);
    }
}
