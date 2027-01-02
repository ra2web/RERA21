//! Resolve ground entries, assemble preloaded teams before placing their
//! carriers on the map, and start the flight of aircraft that arrive.

use super::live::{LiveBattle, MissionHouses};
use super::{
    Arrival, KIND_BASE, MOBILITY_FLY, Unit, UnitMeta, advance_next_id, bindings, configure_arrival,
    techno_spawn_mobility,
};
use rera21_sim::battle::{BarracksDoor, BarracksExit, KIND_INFANTRY, KIND_TANK, Trainee};

/// The trigger walk commits each action separately. Ships entering at
/// one waypoint in that walk form a column even across team boundaries.
/// Only the entry is shared. Orders still belong to each individual team.
#[derive(Default)]
pub(super) struct SeaEntries {
    leaders: std::collections::BTreeMap<(i32, i32), (String, u32)>,
}

impl SeaEntries {
    pub(super) fn place(
        &mut self,
        battle: &mut super::Battle,
        unit: Unit,
        owner: &str,
        wave: u32,
    ) -> bool {
        use rera21_sim::battle::MOBILITY_WATER;
        use std::collections::btree_map::Entry;

        match self.leaders.entry((unit.x, unit.y)) {
            Entry::Occupied(entry) => {
                let (house, leader) = entry.get();
                if house.eq_ignore_ascii_case(owner) {
                    battle.reinforce_ship_member(unit, *leader, wave)
                } else {
                    battle.reinforce_as(unit, MOBILITY_WATER)
                }
            }
            Entry::Vacant(entry) => {
                if !battle.reinforce_as(unit, MOBILITY_WATER) {
                    return false;
                }
                entry.insert((owner.to_owned(), unit.id));
                true
            }
        }
    }
}

/// Choose the source once per action. A building may accept a team yet
/// refuse to deliver its members. They must not reappear at the waypoint.
#[derive(Clone, Copy)]
pub(super) enum GroundEntry {
    Waypoint,
    Vehicles,
    Infantry,
    Refused,
    Building(u32, BarracksDoor),
    Workshop(u32, Option<(i32, i32)>),
}

impl GroundEntry {
    pub(super) fn resolve(live: &mut LiveBattle<'_>, team: &[Arrival]) -> Self {
        let Some(first) = team.first() else {
            return Self::Waypoint;
        };
        // Only ordinary ground vehicles share a drive entrance. Carriers
        // can instead enter with passengers, and mixed teams place separately.
        if team.iter().all(|line| {
            live.rules.get(&line.type_id).is_some_and(|t| {
                t.kind == KIND_TANK
                    && t.passengers == 0
                    && t.jumpjet.is_none()
                    && techno_spawn_mobility(t) == rera21_sim::battle::MOBILITY_LAND
            })
        }) {
            return Self::Vehicles;
        }
        if !team.iter().all(|line| {
            live.rules
                .get(&line.type_id)
                .is_some_and(|t| t.kind == KIND_INFANTRY)
        }) {
            return Self::Waypoint;
        }
        let Some(id) = live.battle.reinforcement_source((first.x, first.y)) else {
            return Self::Infantry;
        };
        let source = live
            .meta
            .get(&id)
            .and_then(|m| m.type_id.as_deref())
            .and_then(|key| live.rules.get(key));
        // Resource unloading bays accept vehicles only.
        if source
            .is_some_and(|t| t.refinery || live.rules.abilities(t.index).is_some_and(|a| a.weeder))
        {
            return Self::Refused;
        }
        if let Some(lane) = source.and_then(|t| live.rules.factory_lane(t.index)) {
            return Self::Workshop(id, lane.offset);
        }
        let door = source
            .map(|t| live.rules.barracks_door(t.index))
            .unwrap_or_default();
        Self::Building(id, door)
    }

    /// A foot exit depends on the trainee's terrain permissions, so the
    /// whole task-force line can share one perimeter search.
    pub(super) fn foot_exit(
        self,
        battle: &mut super::Battle,
        trainee: Trainee,
        waypoint: (i32, i32),
    ) -> Option<(u32, BarracksExit)> {
        let Self::Building(id, door) = self else {
            return None;
        };
        battle
            .reinforcement_exit(id, door, trainee, waypoint)
            .map(|way| (id, way))
    }
}

pub(super) fn spawn_loaded(
    live: &mut LiveBattle<'_>,
    houses: &mut MissionHouses<'_>,
    bindings: &mut bindings::SessionBindings,
    lines: &[Arrival],
) -> bool {
    let rules = live.rules;
    let Some(first) = lines.first() else {
        return false;
    };
    // Mixed fleets still use individual placement and script loading.
    let mut carrier = None;
    let mut surface = None;
    let mut naval_team = false;
    let mut count = 0;
    let mut seats = 0u32;
    let mut largest = 0;
    for line in lines {
        let Some(t) = rules.get(&line.type_id) else {
            return false;
        };
        if t.strength <= 0
            || t.kind == KIND_BASE
            || line.side != first.side
            || line.owner != first.owner
            || line.count == 0
        {
            return false;
        }
        naval_team |= t.naval.naval;
        if techno_spawn_mobility(t) == MOBILITY_FLY {
            if surface.is_some()
                || t.kind != KIND_TANK
                || t.passengers == 0
                || !t
                    .jumpjet
                    .is_some_and(|j| !j.balloon_hover && !j.deploy_to_land)
            {
                return false;
            }
            carrier = Some(t);
        } else if t.passengers > 0 {
            if carrier.is_some() || t.kind != KIND_TANK || line.count != 1 {
                return false;
            }
            surface = Some(count);
            carrier = Some(t);
        } else {
            if t.size == 0 {
                return false;
            }
            largest = largest.max(t.size);
            seats = seats.saturating_add(u32::from(line.count) * u32::from(t.size));
        }
        count += line.count as usize;
    }
    let Some(host) = carrier else {
        return false;
    };
    if surface.is_some() && naval_team && !host.naval.naval {
        return false;
    }
    // Full links the entire passenger chain to a single surface host at
    // creation. Seat and size limits govern subsequent Enter orders.
    if seats == 0
        || (surface.is_none() && (largest > host.size_limit || seats > u32::from(host.passengers)))
    {
        return false;
    }

    // Object IDs and voice choices follow task-force order even when the
    // carrier precedes its riders. No row may consume another member's ID.
    let mut cursor = *live.next_id;
    let mut members = Vec::with_capacity(count);
    let mut types = Vec::with_capacity(count);
    for line in lines {
        let t = rules.get(&line.type_id).expect("checked task force member");
        for _ in 0..line.count {
            if !advance_next_id(live.battle, live.meta, &mut cursor) {
                return false;
            }
            let unit = Unit {
                id: cursor,
                side: line.side,
                kind: t.kind,
                x: line.x,
                y: line.y,
                hp: t.strength,
            };
            members.push((unit, techno_spawn_mobility(t)));
            types.push((t, line));
            cursor += 1;
        }
    }
    let spawned = live
        .battle
        .reinforce_loaded_team(&members, surface, |battle, index| {
            let (unit, mobility) = members[index];
            let (t, line) = types[index];
            live.meta.insert(
                unit.id,
                UnitMeta {
                    type_id: Some(t.id.clone()),
                    max_hp: Some(t.strength),
                    sight: Some(t.sight),
                },
            );
            let _ = configure_arrival(battle, unit.id, t);
            battle.orient_rolling_arrival(unit.id, line.heading);
            houses.assign(battle, unit.id, &line.owner);
            if let Some(percent) = line.veteran_percent {
                battle.place_veterancy(unit.id, percent);
            }
            // Roster synchronization only sees the transports. Complete the
            // passenger's ability row here before moving it into the hold.
            if surface != Some(index) && mobility != MOBILITY_FLY && bindings.is_live() {
                let _ = bindings.bind_unit(battle, Some(rules), live.meta, unit.id);
            }
        });
    if spawned {
        for (unit, _) in members {
            houses.mission.bind_arrival(first.group, unit.id);
        }
        *live.next_id = cursor;
    }
    spawned
}

/// Set up the flight controller of an aircraft that has just been placed. It
/// arrives with its back to the map edge of its house, or heads south if the
/// trigger names a waypoint inside the play area.
pub(super) fn deliver_aircraft(
    live: &mut LiveBattle<'_>,
    bindings: &mut bindings::SessionBindings,
    arrival: &Arrival,
    id: u32,
) {
    const SOUTH: u8 = 128;
    let _ = bindings.bind_unit(live.battle, Some(live.rules), live.meta, id);
    let heading = if arrival.at_waypoint && live.battle.cell_playable(arrival.x, arrival.y) {
        SOUTH
    } else {
        arrival.heading.wrapping_add(SOUTH)
    };
    live.battle
        .deliver_aircraft(id, heading, arrival.group != 0);
}

#[cfg(test)]
mod tests;
