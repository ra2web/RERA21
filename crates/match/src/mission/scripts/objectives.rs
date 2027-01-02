//! Script building / follow / scout target selection for TeamType actions
//! 10/46/47/48/58/59.
//! Preference and BuildingTypes ordinal are packed in `param` for typed picks;
//! scout/waypoint lines ignore type preference and use nearest / footprint cover.
//! FollowFriendlies / Scout are invoked per-member by the team interpreter so each
//! unit receives its own destination; move-building orders stay team-anchored.

use std::collections::HashMap;

use rera21_sim::battle::{Battle, KIND_BASE, SIDE_ALLY, SIDE_ENEMY, SIDE_NEUTRAL, SIDE_PLAYER};

use super::Action;

const ACT_FOLLOW_FRIENDLIES: u32 = 10;
const ACT_ATTACK_ENEMY_BUILDING: u32 = 46;
const ACT_MOVE_TO_ENEMY_BUILDING: u32 = 47;
const ACT_SCOUT: u32 = 48;
const ACT_MOVE_TO_OWN_BUILDING: u32 = 58;
const ACT_ATTACK_BUILDING_AT_WAYPOINT: u32 = 59;

const PREF_LEAST_THREAT: u32 = 0;
const PREF_GREATEST_THREAT: u32 = 1;
const PREF_NEAREST: u32 = 2;
const PREF_FARTHEST: u32 = 3;
const PREF_STRIDE: u32 = 65_536;

#[derive(Clone, Copy)]
enum Pool {
    Enemy,
    Own,
}

/// Pick a script building / follow / scout objective: `(id, x, y)` or `None` when nothing matches.
/// `owners` maps unit id → house pop index for FollowFriendlies same-House picks; empty → side only.
pub(super) fn choose(
    battle: &Battle,
    side: u8,
    members: &[u32],
    action: Action,
    waypoints: &HashMap<u32, (i32, i32)>,
    ordinals: &HashMap<u32, usize>,
) -> Option<(u32, i32, i32)> {
    choose_with_owners(battle, side, members, action, waypoints, ordinals, None)
}

/// Same as [`choose`], with optional house ownership for FollowFriendlies (10).
pub(super) fn choose_with_owners(
    battle: &Battle,
    side: u8,
    members: &[u32],
    action: Action,
    waypoints: &HashMap<u32, (i32, i32)>,
    ordinals: &HashMap<u32, usize>,
    owners: Option<&HashMap<u32, usize>>,
) -> Option<(u32, i32, i32)> {
    let param = action.param;
    match action.kind {
        ACT_FOLLOW_FRIENDLIES => pick_follow_friendly(battle, side, members, owners),
        ACT_ATTACK_ENEMY_BUILDING | ACT_MOVE_TO_ENEMY_BUILDING => {
            pick_typed(battle, side, members, param, ordinals, Pool::Enemy)
        }
        ACT_MOVE_TO_OWN_BUILDING => pick_typed(battle, side, members, param, ordinals, Pool::Own),
        ACT_SCOUT => pick_nearest_any(battle, side, members, Pool::Enemy),
        ACT_ATTACK_BUILDING_AT_WAYPOINT => pick_waypoint_cover(battle, param, waypoints),
        _ => None,
    }
}

/// FollowFriendlies (10): first living same-House (else same-side) peer not in `members`.
/// Stable lowest id. Buildings count (native `getOwnedObjects` includes them).
/// No peer → `None` (caller advances without inventing a cell).
fn pick_follow_friendly(
    battle: &Battle,
    side: u8,
    members: &[u32],
    owners: Option<&HashMap<u32, usize>>,
) -> Option<(u32, i32, i32)> {
    // Prefer the house of the lowest-id bound member when a table is present.
    let house = owners.and_then(|map| {
        let mut best: Option<u32> = None;
        for &id in members {
            if map.contains_key(&id) {
                best = Some(match best {
                    Some(b) if id < b => id,
                    Some(b) => b,
                    None => id,
                });
            }
        }
        best.and_then(|id| map.get(&id).copied())
    });
    let mut best: Option<(u32, i32, i32)> = None;
    for u in battle.units() {
        if !u.has_combat_position() || u.side != side {
            continue;
        }
        if members.contains(&u.id) {
            continue;
        }
        if let (Some(want), Some(map)) = (house, owners)
            && map.get(&u.id).copied() != Some(want)
        {
            continue;
        }
        match best {
            None => best = Some((u.id, u.x, u.y)),
            Some((bid, _, _)) if u.id < bid => best = Some((u.id, u.x, u.y)),
            _ => {}
        }
    }
    best
}

fn pick_typed(
    battle: &Battle,
    side: u8,
    members: &[u32],
    param: i32,
    ordinals: &HashMap<u32, usize>,
    pool: Pool,
) -> Option<(u32, i32, i32)> {
    // High word = preference (0..=3); low word = BuildingTypes registration ordinal.
    // Negative operands never decode a type index.
    if param < 0 {
        return None;
    }
    let packed = param as u32;
    let preference = packed / PREF_STRIDE;
    let want = (packed % PREF_STRIDE) as usize;
    if preference > PREF_FARTHEST {
        return None;
    }
    let (leader, ox, oy) = super::team_leader(battle, members)?;
    let mut best: Option<Candidate> = None;
    for u in battle.units() {
        if u.hp <= 0 || u.kind != KIND_BASE || ordinals.get(&u.id) != Some(&want) {
            continue;
        }
        // Naming a type also reaches civilian owners. The nearest-of-any-type
        // picks below only look for the opposing side.
        let open = match pool {
            Pool::Own => in_pool(side, u.side, pool),
            Pool::Enemy => battle.script_structure_open(leader, u.id),
        };
        if !open {
            continue;
        }
        let cand = Candidate {
            id: u.id,
            x: u.x,
            y: u.y,
            dist2: dist2(ox, oy, u.x, u.y),
            threat: battle.script_threat(u.id),
        };
        if is_better(preference, cand, best) {
            best = Some(cand);
        }
    }
    best.map(|c| (c.id, c.x, c.y))
}

fn pick_nearest_any(
    battle: &Battle,
    side: u8,
    members: &[u32],
    pool: Pool,
) -> Option<(u32, i32, i32)> {
    let (ox, oy) = super::team_anchor(battle, members);
    let mut best: Option<Candidate> = None;
    for u in battle.units() {
        if u.hp <= 0 || u.kind != KIND_BASE || !in_pool(side, u.side, pool) {
            continue;
        }
        let cand = Candidate {
            id: u.id,
            x: u.x,
            y: u.y,
            dist2: dist2(ox, oy, u.x, u.y),
            threat: 0,
        };
        if is_better(PREF_NEAREST, cand, best) {
            best = Some(cand);
        }
    }
    best.map(|c| (c.id, c.x, c.y))
}

fn pick_waypoint_cover(
    battle: &Battle,
    param: i32,
    waypoints: &HashMap<u32, (i32, i32)>,
) -> Option<(u32, i32, i32)> {
    if param < 0 {
        return None;
    }
    let &(wx, wy) = waypoints.get(&(param as u32))?;
    let mut best: Option<(u32, i32, i32)> = None;
    for u in battle.units() {
        if u.hp <= 0 || u.kind != KIND_BASE {
            continue;
        }
        if !battle.building_covers(u.id, wx, wy) {
            continue;
        }
        match best {
            None => best = Some((u.id, u.x, u.y)),
            Some((bid, _, _)) if u.id < bid => best = Some((u.id, u.x, u.y)),
            _ => {}
        }
    }
    best
}

fn in_pool(team_side: u8, building_side: u8, pool: Pool) -> bool {
    match pool {
        Pool::Own => building_side == team_side,
        Pool::Enemy => match team_side {
            // Neutrals and passive allies are never enemy quarries.
            SIDE_PLAYER => building_side == SIDE_ENEMY,
            SIDE_ENEMY => building_side == SIDE_PLAYER,
            SIDE_ALLY | SIDE_NEUTRAL => false,
            _ => false,
        },
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    id: u32,
    x: i32,
    y: i32,
    dist2: i64,
    threat: u32,
}

fn dist2(ox: i32, oy: i32, x: i32, y: i32) -> i64 {
    let dx = i64::from(x) - i64::from(ox);
    let dy = i64::from(y) - i64::from(oy);
    dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
}

fn is_better(preference: u32, cand: Candidate, best: Option<Candidate>) -> bool {
    let Some(best) = best else {
        return true;
    };
    match preference {
        PREF_LEAST_THREAT => {
            cand.threat < best.threat
                || (cand.threat == best.threat
                    && (cand.dist2 < best.dist2 || (cand.dist2 == best.dist2 && cand.id < best.id)))
        }
        PREF_GREATEST_THREAT => {
            cand.threat > best.threat
                || (cand.threat == best.threat
                    && (cand.dist2 < best.dist2 || (cand.dist2 == best.dist2 && cand.id < best.id)))
        }
        PREF_FARTHEST => cand.dist2 > best.dist2 || (cand.dist2 == best.dist2 && cand.id < best.id),
        // PREF_NEAREST and any unexpected mode: nearest + stable id.
        _ => cand.dist2 < best.dist2 || (cand.dist2 == best.dist2 && cand.id < best.id),
    }
}

#[cfg(test)]
mod tests;
