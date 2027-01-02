//! A paradrop flies from an edge, releases from alternating doors and departs.
//! Released troops own their descent independently of the transport.

mod campaign;

use std::collections::{BTreeMap, HashMap};

use super::super::live::LiveBattle;
use super::super::{UnitMeta, advance_next_id, configure_techno};
use crate::rules::{ParadropEntry as CargoGroup, Rules};
use rera21_sim::battle::{AirliftStage, Battle, FixedWingProfile, MOBILITY_FLY, Unit};
use serde::Serialize;

const APPROACH_INTERVAL: u32 = 3;
const DROP_INTERVAL: u32 = 5;
/// Successful drops renew the number of passes over a blocked landing zone.
const DROP_PASSES: u8 = 5;
const KIND_INFANTRY: u8 = 0;

#[derive(Debug, PartialEq, Eq, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DescentView {
    /// Same roster identity during the descent and after touchdown.
    pub id: u32,
    pub type_id: String,
    pub side: u8,
    /// Local visual data only. The active simulation does not depend on
    /// the viewer's palette, selection, rank visibility or model angles.
    #[serde(skip)]
    pub kind: u8,
    #[serde(skip)]
    pub house: Option<u32>,
    #[serde(skip)]
    pub local_rank: Option<u8>,
    #[serde(skip)]
    pub chassis_yaw32: Option<u16>,
    #[serde(skip)]
    pub turret_yaw32: Option<u16>,
    pub x: i32,
    pub y: i32,
    pub from_x: i32,
    pub from_y: i32,
    pub start: u32,
    pub end: u32,
    pub spot: u8,
    pub height: u32,
    pub fall_speed: u32,
    /// Only the passenger clock pauses. Its canopy is a separate animation.
    #[serde(skip_serializing_if = "Option::is_none")]
    held_at: Option<u32>,
    #[serde(skip)]
    activation: u64,
    /// Transport centre on the release visit, before steering and door offset.
    #[serde(skip)]
    pub(in crate::battle) source: (u32, [i32; 3]),
}

fn distance_fallen(age: u32, speed: u32) -> u64 {
    let ramp = u64::from(age.min(speed));
    ramp * (ramp + 1) / 2 + u64::from(age.saturating_sub(speed)) * u64::from(speed)
}

impl DescentView {
    /// The descent pass owns local vehicle sprites and rank insignia.
    pub fn local_passenger(&self) -> bool {
        self.side == rera21_sim::battle::SIDE_PLAYER
    }

    pub(in crate::battle) fn bind_visuals(&mut self, battle: &Battle) {
        self.house = battle.mission_house(self.id);
        if self.side == battle.human_side() {
            self.local_rank = battle
                .insignia_for(self.side, self.id)
                .map(|(level, _)| level as u8);
            if self.kind != KIND_INFANTRY {
                self.chassis_yaw32 = battle.render_body_yaw32(self.id);
                self.turret_yaw32 = battle.turret_yaw32(self.id);
            }
        }
    }

    pub fn altitude(&self, tick: u32) -> u32 {
        u64::from(self.height).saturating_sub(distance_fallen(
            tick.saturating_sub(self.start)
                .saturating_sub(u32::from(self.held_at.is_some_and(|when| tick >= when))),
            self.fall_speed,
        )) as u32
    }

    fn landing_delay(height: u32, speed: u32) -> u32 {
        let (mut low, mut high) = (0, height);
        while low < high {
            let mid = low + (high - low) / 2;
            if distance_fallen(mid, speed) < u64::from(height) {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        low
    }
}

#[derive(Default)]
pub(super) struct Flights {
    active: Vec<Flight>,
    descents: Vec<DescentView>,
    map: Option<Airspace>,
    edges: HashMap<u8, Edge>,
    teams: BTreeMap<u32, campaign::DropTeam>,
    house_edges: HashMap<String, Edge>,
    slot_edges: HashMap<u32, Edge>,
    /// Support aircraft and passengers have owners but no scripted team.
    pending_owners: Vec<(u32, u32)>,
}

use crate::mission::Edge;

use rera21_sim::battle::Airspace;

fn read_airspace(map: &crate::mission::Sections) -> Option<Airspace> {
    let rect = |key| {
        let mut n = super::super::section_entry(map, "Map", key)?
            .split(',')
            .map(|v| v.trim().parse::<i32>().ok());
        Some([n.next()??, n.next()??, n.next()??, n.next()??])
    };
    let [_, _, width, height] = rect("Size")?;
    let [left, top, span, rows] = rect("LocalSize")?;
    if width <= 0
        || height <= 0
        || width > 32_768
        || height > 32_768
        || left < 0
        || top < 0
        || span <= 0
        || rows <= 0
        || span > width
        || rows > height
        || left > width - span
        || top > height - rows
    {
        return None;
    }
    Some(Airspace::new(width, left, top, span, rows))
}

fn opened_airspace(view: crate::battle::MapView) -> Airspace {
    Airspace::new(view.map.0, view.x, view.y, view.w, view.h)
}

#[cfg(test)]
impl From<&str> for CargoGroup {
    fn from(type_id: &str) -> Self {
        Self {
            infantry: type_id.to_owned(),
            count: 1,
        }
    }
}

struct Flight {
    plane: u32,
    side: u8,
    edge: Edge,
    target: (i32, i32),
    cargo: CargoGroup,
    reports: rera21_sim::time::BoardingReports,
    visit: u32,
    right: bool,
    passes_left: u8,
}

/// One transport aircraft with a load for one drop zone.
struct DropRun<'a> {
    side: u8,
    /// Building that granted the drop. It has to stand until the aircraft starts.
    host: Option<u32>,
    /// Entry cell that a mission names. Without one, the aircraft enters at an edge.
    origin: Option<(i32, i32)>,
    /// Edge of the house, when it differs from the edge of its side.
    house_edge: Option<Edge>,
    target: (i32, i32),
    aircraft: &'a str,
    profile: FixedWingProfile,
    /// Passengers on board, including those that follow `cargo`.
    total: u32,
    /// The first group that leaves the aircraft.
    cargo: CargoGroup,
}

impl Flights {
    pub(super) fn bind_routes(&self, battle: &mut Battle) {
        battle.set_airspace(self.map);
        for (&side, &edge) in &self.edges {
            battle.set_air_side_edge(side, edge);
        }
        for (&house, &edge) in &self.slot_edges {
            battle.set_air_house_edge(house, edge);
        }
    }

    pub(super) fn rebind_map(&self, battle: &mut Battle) {
        battle.set_airspace(self.map);
    }

    pub(super) fn configure(&mut self, req: &super::super::StartRequest) {
        let Some(map) = req.scenario.as_ref() else {
            return;
        };
        self.map = read_airspace(map);
        if req.campaign {
            self.index_house_edges(map);
        }
        for u in &req.units {
            if self.edges.contains_key(&u.side) {
                continue;
            }
            let Some(owner) = req.owners.get(&u.id.to_string()) else {
                continue;
            };
            let Some(value) = super::super::section_entry(map, owner, "Edge") else {
                continue;
            };
            let Some(edge) = Edge::parse(value) else {
                continue;
            };
            self.edges.entry(u.side).or_insert(edge);
        }
    }

    /// Later arrivals enter at the border of the area that is open now.
    pub(super) fn reopen(&mut self, view: crate::battle::MapView) {
        if self.map.is_some() && view.w > 0 && view.h > 0 {
            self.map = Some(opened_airspace(view));
        }
    }

    pub(super) fn edge(&self, b: &mut Battle, side: u8) -> (i32, i32) {
        self.entry_cell(b, self.edges.get(&side).copied().unwrap_or_default())
    }

    fn entry_cell(&self, b: &mut Battle, e: Edge) -> (i32, i32) {
        if let Some(map) = self.map
            && let Some((x, y)) = map.exterior_cell(b, e)
            && x >= 0
            && y >= 0
            && x < b.map_width()
            && y < b.map_height()
        {
            return (x, y);
        }
        // Standalone battles without a projected map use the rectangular grid.
        let (w, h) = (b.map_width(), b.map_height());
        let span = if matches!(e, Edge::North | Edge::South) {
            w
        } else {
            h
        };
        let i = b.airlift_entry_index(span as u32) as i32;
        match e {
            Edge::North => (i, 0),
            Edge::East => (w - 1, i),
            Edge::South => (i, h - 1),
            Edge::West => (0, i),
        }
    }

    #[cfg(test)]
    fn launch(
        &mut self,
        host: u32,
        target: (i32, i32),
        infantry: &[CargoGroup],
        live: &mut LiveBattle<'_>,
    ) -> bool {
        let Some(side) = unit_side(live.battle, host) else {
            return false;
        };
        self.launch_for(side, Some(host), target, infantry, live)
    }

    pub(super) fn bind_house_edge(&mut self, slot: u32, name: &str) {
        if let Some(&edge) = self.house_edges.get(name) {
            self.slot_edges.insert(slot, edge);
        }
    }

    pub(super) fn launch_for(
        &mut self,
        owner: impl Into<super::PowerOwner>,
        host: Option<u32>,
        target: (i32, i32),
        infantry: &[CargoGroup],
        live: &mut LiveBattle<'_>,
    ) -> bool {
        let rules = live.rules;
        if !(0..live.battle.map_width()).contains(&target.0)
            || !(0..live.battle.map_height()).contains(&target.1)
            || !live.battle.cell_playable(target.0, target.1)
            || host.is_some_and(|h| !host_usable(live.battle, h))
        {
            return false;
        }
        let Some(aircraft) = plane_techno(rules) else {
            return false;
        };
        let Some(techno) = rules.get(aircraft) else {
            return false;
        };
        let profile = pass_profile(rules, techno);
        if profile.speed == 0 {
            return false;
        }
        let owner = owner.into();
        let house = owner
            .house
            .or_else(|| host.and_then(|id| live.battle.mission_house(id)));
        let target = live.battle.paradrop_destination(target);
        let first = self.active.len();
        for cargo in filter_cargo(rules, infantry) {
            let run = DropRun {
                side: owner.side,
                host,
                origin: None,
                house_edge: house.and_then(|h| self.slot_edges.get(&h).copied()),
                target,
                aircraft,
                profile,
                total: cargo.count,
                cargo,
            };
            if let Some(plane) = self.start_run(live, run)
                && let Some(slot) = house
            {
                live.battle.assign_mission_house(plane, slot);
                self.pending_owners.push((plane, slot));
            }
        }
        self.active.len() != first
    }

    fn start_run(&mut self, live: &mut LiveBattle<'_>, run: DropRun<'_>) -> Option<u32> {
        let report = live.battle.allocate_unit_report();
        let edge = run
            .house_edge
            .or_else(|| self.edges.get(&run.side).copied())
            .unwrap_or_default();
        let at = run
            .origin
            .unwrap_or_else(|| self.entry_cell(live.battle, edge));
        let plane = spawn_plane(live, run.aircraft, run.side, at, report)?;
        if !live
            .battle
            .start_airlift(plane, run.host, run.target, run.profile)
        {
            abort_plane(live.battle, live.meta, plane);
            return None;
        }
        self.active.push(Flight {
            plane,
            side: run.side,
            edge,
            target: run.target,
            reports: live.battle.board_airlift(run.total),
            cargo: run.cargo,
            visit: live.battle.tick_count().saturating_add(1),
            right: false,
            passes_left: DROP_PASSES,
        });
        Some(plane)
    }

    /// Releases append in visit order. The normal path sees an empty tail.
    pub(super) fn released_at(&self, tick: u32) -> impl Iterator<Item = (&DescentView, u64)> {
        self.descents
            .iter()
            .rev()
            .take_while(move |d| d.start == tick)
            .map(|d| (d, d.activation))
    }

    pub(super) fn descents(
        &self,
        visible: impl Fn(&DescentView) -> bool,
    ) -> Option<Box<[DescentView]>> {
        if self.descents.is_empty() {
            return None;
        }
        let rows: Vec<_> = self
            .descents
            .iter()
            .filter(|d| visible(d))
            .cloned()
            .collect();
        (!rows.is_empty()).then(|| rows.into_boxed_slice())
    }

    pub(super) fn tick(&mut self, live: &mut LiveBattle<'_>) {
        let rules = live.rules;
        if self.active.is_empty() && self.descents.is_empty() {
            return;
        }
        let tick = live.battle.tick_count();
        let mut index = 0;
        while index < self.active.len() {
            let f = &self.active[index];
            let id = f.plane;
            if !unit_alive(live.battle, id)
                || live.battle.is_controlled(id)
                || live.battle.is_crashing(id)
                || live.battle.airlift_position(id, None).is_none()
            {
                // Releases append in activation order and retention is stable.
                // Only a proven adjacent visit can be displaced. A later
                // release from this same flight is not necessarily next.
                if let Some(next) = live.battle.displaced_airlift_visit(id)
                    && let Ok(i) = self.descents.binary_search_by_key(&next, |d| d.activation)
                {
                    let d = &mut self.descents[i];
                    if tick <= d.end && d.held_at.is_none() {
                        d.held_at = Some(tick);
                        d.end = d.end.saturating_add(1);
                    }
                }
                if !live.battle.is_crashing(id) {
                    live.battle.dock_sorties(&[id]);
                    live.meta.remove(&id);
                }
                if let Some(team) = self.teams.get_mut(&id) {
                    team.closed = true;
                }
                self.active.remove(index);
                continue;
            }
            let stage = live.battle.airlift_stage(id);
            if stage != Some(AirliftStage::Departing) && tick >= f.visit {
                if stage == Some(AirliftStage::Handoff) {
                    let exit = self.entry_cell(live.battle, f.edge);
                    live.battle.leave_airlift(id, exit);
                } else if f.cargo.count == 0 {
                    live.battle.finish_airlift_pass(id);
                    self.active[index].visit = tick.saturating_add(1);
                } else {
                    let f = &mut self.active[index];
                    let centre @ [x, y, _] = live.battle.airlift_position(id, None).unwrap();
                    let near =
                        in_drop_range((x, y), f.target, rules.general.paradrop.radius_leptons);
                    let delay = if stage == Some(AirliftStage::Releasing) && near {
                        if let Some(drop) = release(live, f, tick, centre) {
                            f.cargo.count -= 1;
                            f.passes_left = DROP_PASSES;
                            if let Some(team) = self.teams.get_mut(&id) {
                                team.released(live.battle, drop.id, &mut f.cargo);
                            } else {
                                if let Some(slot) = live.battle.mission_house(id) {
                                    live.battle.assign_mission_house(drop.id, slot);
                                    self.pending_owners.push((drop.id, slot));
                                }
                                live.battle.assign_drop_mission(drop.id, false);
                            }
                            self.descents.push(drop);
                            f.right = !f.right;
                        }
                        DROP_INTERVAL
                    } else if near {
                        f.passes_left -= 1;
                        live.battle.set_airlift_release(id, true);
                        1
                    } else if stage == Some(AirliftStage::Releasing) {
                        if f.passes_left == 0 {
                            live.battle.finish_airlift_pass(id);
                        } else {
                            live.battle.set_airlift_release(id, false);
                        }
                        1
                    } else {
                        APPROACH_INTERVAL
                    };
                    f.visit = tick.saturating_add(delay);
                }
            }
            index += 1;
        }
        // Iterate the active drops, never the whole roster. A killed
        // passenger disappears on this visit, even before its landing time.
        self.descents.retain(|d| {
            let falling = live.battle.advance_paratrooper(d.id, d.altitude(tick));
            if !falling && let Some(team) = self.teams.get_mut(&d.source.0) {
                team.finish_descent(d.id);
            }
            falling
        });
    }
}

/// Mission distance is horizontal. Coordinates are already in leptons and
/// relative to cell centres, so neither axis is snapped before comparison.
fn in_drop_range(plane: (i32, i32), target: (i32, i32), radius: u32) -> bool {
    let dx = u64::from(plane.0.abs_diff(target.0.saturating_mul(256)));
    let dy = u64::from(plane.1.abs_diff(target.1.saturating_mul(256)));
    let radius = u64::from(radius);
    dx <= radius && dy <= radius && dx * dx <= radius * radius - dy * dy
}

fn release(
    live: &mut LiveBattle<'_>,
    f: &mut Flight,
    tick: u32,
    centre: [i32; 3],
) -> Option<DescentView> {
    let rules = live.rules;
    let [wx, wy, height] = live.battle.airlift_position(f.plane, Some(f.right))?;
    let p = ((wx + 128).div_euclid(256), (wy + 128).div_euclid(256));
    // The door fixes the cell. A blocked outlet keeps this passenger aboard
    // until the next release visit, when the aircraft has moved on.
    let (x, y) = p;
    let techno = rules.get(&f.cargo.infantry)?;
    if !live.battle.cell_playable(x, y)
        || !live.battle.airlift_outlet_open_for(
            x,
            y,
            techno.mobility,
            techno.kind,
            techno.speed_class,
        )
        || !ensure_next_id(live.battle, live.meta, live.next_id)
    {
        return None;
    }
    let spot = if techno.kind == KIND_INFANTRY {
        live.battle
            .airlift_spot(x, y, (wx - x * 256, wy - y * 256))?
    } else {
        0
    };
    let height = height.max(0) as u32;
    let id = *live.next_id;
    let hp = techno.strength.max(1);
    let unit = Unit {
        id,
        side: f.side,
        x,
        y,
        hp,
        kind: techno.kind,
    };
    let activation = live.battle.release_paratrooper(
        unit,
        techno.mobility,
        spot,
        height,
        rules.considered_aircraft(techno.index),
        &mut f.reports,
    )?;
    let spot = live.battle.unit_sub_cell(id).unwrap_or(spot);
    *live.next_id += 1;
    live.meta.insert(
        id,
        UnitMeta {
            type_id: Some(techno.id.clone()),
            max_hp: Some(hp),
            sight: Some(techno.sight),
        },
    );
    let _ = configure_techno(live.battle, id, techno);
    let fall_speed = rules.general.paradrop.fall_speed;
    let end = tick.saturating_add(DescentView::landing_delay(height, fall_speed));
    Some(DescentView {
        source: (f.plane, centre),
        id,
        activation,
        held_at: None,
        type_id: f.cargo.infantry.clone(),
        kind: techno.kind,
        house: None,
        local_rank: None,
        chassis_yaw32: None,
        turret_yaw32: None,
        side: f.side,
        x,
        y,
        from_x: p.0,
        from_y: p.1,
        height,
        fall_speed,
        spot,
        start: tick,
        end,
    })
}

/// Engine requires ids strictly above the live field max; bump stale counters first.
fn ensure_next_id(battle: &Battle, meta: &HashMap<u32, UnitMeta>, next_id: &mut u32) -> bool {
    // Detached cargo may have a higher id than the sorted live table.
    // The metadata table is sparse and may retain casualty records.
    let mut max_id = battle.units().last().map_or(0, |u| u.id);
    for (_, u) in battle.passengers() {
        max_id = max_id.max(u.id);
    }
    if *next_id <= max_id || meta.contains_key(next_id) {
        max_id = max_id.max(meta.keys().copied().max().unwrap_or(0));
    }
    if *next_id <= max_id {
        if max_id == u32::MAX {
            return false;
        }
        *next_id = max_id.saturating_add(1);
    }
    advance_next_id(battle, meta, next_id)
}

/// Unarmed aircraft start at cruise altitude and receive a mission waypoint.
pub(super) fn pass_profile(rules: &Rules, techno: &crate::rules::Techno) -> FixedWingProfile {
    let level = rules.flight_level_of(techno);
    FixedWingProfile {
        landing: Default::default(),
        attitude: rules
            .abilities(techno.index)
            .map_or(Default::default(), |p| p.flight_attitude),
        speed: techno.speed,
        turn_step32: rules
            .abilities(techno.index)
            .map_or(0, |p| p.aircraft_turn_step32),
        flight_level: if level == 0 { 500 } else { level },
        initial_ammo: 0,
        ammo: 0,
        reload_ticks: 0,
        attack_rate_ticks: 0,
        slowdown_distance: 0,
    }
}

pub(super) fn spawn_plane(
    live: &mut LiveBattle<'_>,
    aircraft: &str,
    side: u8,
    at: (i32, i32),
    report: u16,
) -> Option<u32> {
    let rules = live.rules;
    let techno = rules.get(aircraft)?;
    if techno.mobility != MOBILITY_FLY {
        return None;
    }
    if !ensure_next_id(live.battle, live.meta, live.next_id) {
        return None;
    }
    let id = *live.next_id;
    let hp = techno.strength.max(1);
    let unit = Unit {
        id,
        side,
        x: at.0,
        y: at.1,
        hp,
        kind: techno.kind.min(2),
    };
    if !live.battle.place_airlift(unit, report) {
        return None;
    }
    live.meta.insert(
        id,
        UnitMeta {
            type_id: Some(techno.id.clone()),
            max_hp: Some(hp),
            sight: Some(techno.sight),
        },
    );
    let _ = configure_techno(live.battle, id, techno);
    *live.next_id = live.next_id.saturating_add(1);
    Some(id)
}

fn plane_techno(rules: &Rules) -> Option<&str> {
    let techno = rules.get(&rules.general.paradrop.plane)?;
    if techno.mobility != MOBILITY_FLY {
        return None;
    }
    Some(&techno.id)
}

fn filter_cargo(rules: &Rules, infantry: &[CargoGroup]) -> impl Iterator<Item = CargoGroup> {
    infantry.iter().filter_map(|group| {
        let techno = rules.get(&group.infantry)?;
        (group.count != 0 && techno.kind == KIND_INFANTRY).then(|| CargoGroup {
            infantry: techno.id.clone(),
            count: group.count,
        })
    })
}

pub(super) fn abort_plane(battle: &mut Battle, meta: &mut HashMap<u32, UnitMeta>, plane: u32) {
    if battle.sortie_home(plane).is_some() {
        battle.dock_sorties(&[plane]);
    } else {
        // Safe no-op when campaign is off; launch pre-validates bind so this is rare.
        battle.scenario_destroy(&[plane]);
    }
    meta.remove(&plane);
}

fn host_usable(battle: &Battle, host: u32) -> bool {
    unit_alive(battle, host) && !battle.is_controlled(host)
}

pub(super) fn unit_alive(battle: &Battle, id: u32) -> bool {
    matches!(
        super::super::unit_by_sorted_id(battle.units(), id),
        Some(u) if u.hp > 0
    )
}

#[cfg(test)]
fn unit_pos(battle: &Battle, id: u32) -> Option<(i32, i32)> {
    super::super::unit_by_sorted_id(battle.units(), id)
        .filter(|u| u.hp > 0)
        .map(|u| (u.x, u.y))
}

#[cfg(test)]
fn unit_side(battle: &Battle, id: u32) -> Option<u8> {
    super::super::unit_by_sorted_id(battle.units(), id)
        .filter(|u| u.hp > 0)
        .map(|u| u.side)
}

#[cfg(test)]
mod tests;
