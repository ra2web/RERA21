//! Fixed-wing traffic. Pad, transport and deck missions share continuous
//! position, steering and launch samples but own their flight phases.
use super::{Battle, KIND_BASE, MOBILITY_FLY, Order, turret};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec::Vec,
};

mod airlift;
mod contacts;
mod edges;
pub use edges::{AirEdge, Airspace};
mod deck;
mod stamp;
use deck::{DeckPhase, can_bank, center_step};
pub(super) mod steering;
use steering::{Heading, Thrust, bearing, displacement};
mod transit;
pub use transit::{Landing, Passing};

const CELL: i32 = 256;
pub(super) const CLIMB: u32 = 20;
const DESCENT: u32 = 50;
const FINAL_APPROACH: u32 = 85;
const ENTER_INTERVAL: u32 = 3;
/// Touchdown is acknowledged on the next aircraft visit. The facility
/// activates on the following visit, then checks the contact three ticks later.
const REPAIR_CONTACT_DELAY: u32 = 1 + 1 + 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FixedWingProfile {
    pub speed: u16,
    pub turn_step32: u16,
    pub flight_level: u16,
    pub ammo: u16,
    pub initial_ammo: u16,
    pub reload_ticks: u32,
    pub attack_rate_ticks: u32,
    pub slowdown_distance: u32,
    pub attitude: FlightAttitude,
    pub landing: Landing,
}

/// Angular settings are in thousandths of a degree, speed is a fraction
/// of full thrust in thousandths. A speed above one disables inclination.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FlightAttitude {
    pub pitch_mdeg: i32,
    pub roll_mdeg: i32,
    pub speed_milli: i32,
}

impl Default for FlightAttitude {
    fn default() -> Self {
        Self {
            pitch_mdeg: 20_000,
            roll_mdeg: 30_000,
            speed_milli: 250,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct LaunchAttitude {
    pub(super) course: u16,
    pub(super) pitch: i32,
    pub(super) roll: i32,
}

/// Authored offset relative to a pad's foundation center, in leptons.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AirfieldSlot {
    pub x: i16,
    pub y: i16,
    pub z: i16,
}

impl AirfieldSlot {
    /// Return an offset from the center of the anchor cell. A missing art
    /// slot falls back to the corresponding row-major foundation cell.
    pub fn offset(w: i32, h: i32, dock: u8, authored: Option<Self>) -> (i32, i32) {
        let (w, h) = (w.max(1), h.max(1));
        if let Some(point) = authored {
            return (
                (w - 1) * 128 + i32::from(point.x),
                (h - 1) * 128 + i32::from(point.y),
            );
        }
        let i = i32::from(dock) % w.saturating_mul(h);
        (i % w * CELL, i / w * CELL)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Berth {
    pad: u32,
    slot: u8,
    cell: usize,
    x: i32,
    y: i32,
    z: u32,
}

struct AirDock {
    berth: Berth,
    /// Includes an inbound reservation from the moment a return begins.
    contact: Option<u32>,
}

struct Airport {
    /// Primary facing, in the same clockwise circle used for flight.
    heading: u16,
    kind: u16,
    reload: bool,
    slots: Vec<AirDock>,
}

/// A return establishes a service contact. Merely occupying a map slot
/// allows the guard to start a reload, but never starts a repair mission.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum PadService {
    #[default]
    Idle,
    Reload(u32),
    AirfieldRepair(u32),
    Repair {
        due: u32,
        active: bool,
    },
    WaitForExit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AirliftStage {
    Inbound,
    Releasing,
    Handoff,
    Departing,
    /// Continue across the target on the existing heading until map exit.
    FlyBy,
}

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
enum Leg {
    #[default]
    Parked,
    Airlift(AirliftStage),
    Deck(DeckPhase),
    /// In the air at its waypoint, without an order.
    Holding,
    /// Down to the ground at its waypoint.
    Settling,
    Outbound,
    Approach {
        remaining: u32,
    },
    MissedApproach,
    Reposition {
        remaining: u32,
    },
    Release,
    BreakAway {
        remaining: u16,
    },
    Egress {
        remaining: u32,
    },
    Returning,
    Landing {
        center_at: u32,
    },
}

impl Leg {
    /// Flights without an order that still have a place to go to.
    fn unordered(self) -> bool {
        matches!(
            self,
            Self::Returning
                | Self::Landing { .. }
                | Self::Egress { .. }
                | Self::Holding
                | Self::Settling
        )
    }

    /// The parts of an attack run, up to the turn after the last shot.
    fn attacking(self) -> bool {
        matches!(
            self,
            Self::Approach { .. }
                | Self::MissedApproach
                | Self::Reposition { .. }
                | Self::Release
                | Self::BreakAway { .. }
        )
    }
}

#[derive(Clone, Copy, Default)]
struct Flight {
    leg: Leg,
    /// An off-map strike uses the normal attack run but has no local berth.
    strike: bool,
    home: Option<Berth>,
    enter_check: u32,
    course: Heading,
    mount: Heading,
    /// Pose at the end of displacement, before this step's navigation order.
    /// The hangar and flight can both set a waypoint in the same step.
    deck_pose: Option<(Heading, Heading)>,
    approach: Option<(i32, i32)>,
    /// The cell where a flight without an airfield ends.
    waypoint: Option<(i32, i32)>,
    aim: u16,
    previous_yaw: u16,
    launch_attitude: LaunchAttitude,
    previous_position: [i32; 3],
    offset: (i16, i16),
    delta: (i16, i16),
    height: u32,
    thrust: Thrust,
    target: u32,
    /// The cell of an attack without a target object.
    cell: Option<(i32, i32)>,
    lift: u16,
    ammo: u16,
    service: PadService,
}

impl Flight {
    /// Whether the flight has an object or a fixed cell to attack.
    fn engaged(&self) -> bool {
        self.target != 0 || self.cell.is_some()
    }

    fn sample_mount(&mut self, rule: FixedWingProfile) {
        self.previous_yaw = self.mount.yaw();
        let tilt = rule.attitude;
        let moving = self.height != 0 && self.thrust.above(tilt.speed_milli);
        let turn = self.mount.target().wrapping_sub(self.mount.raw()) as i16;
        self.launch_attitude = LaunchAttitude {
            course: self.course.yaw(),
            pitch: if moving { tilt.pitch_mdeg } else { 0 },
            roll: if moving {
                i32::from(turn.signum()) * tilt.roll_mdeg
            } else {
                0
            },
        };
    }

    /// The dock handshake takes two visits. The enter mission then polls
    /// every three ticks. The visit after it observes descent starts centering.
    fn poll_entry(&mut self, tick: u32, descending: bool) {
        if tick < self.enter_check {
            return;
        }
        self.enter_check = tick.saturating_add(ENTER_INTERVAL);
        if descending {
            self.leg = Leg::Landing {
                center_at: self.enter_check,
            };
        }
    }
}

struct Aircraft {
    rule: FixedWingProfile,
    allowed: Option<Vec<u16>>,
    state: Flight,
}

#[derive(Default)]
pub(super) struct AirTraffic {
    pub(super) single_round: bool,
    routes: edges::Routes,
    pose_dir: u8,
    aircraft: BTreeMap<u32, Aircraft>,
    airports: BTreeMap<u32, Airport>,
    /// Production places the object before its first flight profile is bound.
    deliveries: BTreeMap<u32, Berth>,
    /// Derived from active departure orders. The owner distinguishes
    /// simultaneous orders to the same map-edge cell.
    deck_claims: BTreeSet<((i32, i32), u32)>,
}

impl AirTraffic {
    pub(super) fn forget(&mut self, id: u32) {
        self.release_deck_claim(id);
        let home = self
            .aircraft
            .remove(&id)
            .and_then(|craft| craft.state.home)
            .or_else(|| self.deliveries.remove(&id));
        if let Some(berth) = home {
            self.disconnect(id, berth);
        }
        self.airports.remove(&id);
    }

    pub(super) fn samples(&self, id: u32) -> Option<[(i16, i16); 2]> {
        let flight = &self.aircraft.get(&id)?.state;
        let (x, y) = flight.offset;
        Some([
            (x, y),
            (
                x.saturating_add(flight.delta.0),
                y.saturating_add(flight.delta.1),
            ),
        ])
    }

    pub(super) fn seed_yaw(&mut self, id: u32, yaw: u16) -> bool {
        let Some(craft) = self.aircraft.get_mut(&id) else {
            return false;
        };
        craft.state.course = Heading::from_yaw(yaw);
        craft.state.mount = craft.state.course;
        craft.state.previous_yaw = yaw;
        true
    }

    pub(super) fn yaw(&self, id: u32) -> Option<u16> {
        Some(self.aircraft.get(&id)?.state.course.yaw())
    }

    /// Motion that a destroyed aircraft keeps. One that stands on its pad
    /// or deck has none. One that descends to its pad still has the thrust that
    /// was left when it began to land, although it only steps to the center.
    pub(super) fn glide(&self, id: u32) -> Option<steering::Glide> {
        let craft = self.aircraft.get(&id)?;
        let state = &craft.state;
        if matches!(state.leg, Leg::Parked | Leg::Deck(DeckPhase::Docked)) {
            return None;
        }
        let speed = (i32::from(craft.rule.speed) * CELL / 100).clamp(1, 255);
        Some(steering::Glide {
            course: state.course,
            mount: state.mount,
            pace: state.thrust.pace(speed),
        })
    }

    /// The mount can already be tracking a target while the airframe
    /// continues around its approach point.
    pub(super) fn previous_launch(&self, id: u32) -> Option<([i32; 3], u16, LaunchAttitude)> {
        let state = &self.aircraft.get(&id)?.state;
        Some((
            state.previous_position,
            state.previous_yaw,
            state.launch_attitude,
        ))
    }
}

/// One vertical step toward a level above the map.
fn approach_level(altitude: i32, goal: i32) -> i32 {
    if altitude > goal {
        let sink = ((altitude - goal) / 20).clamp(CLIMB as i32, DESCENT as i32);
        (altitude - sink).max(goal)
    } else {
        (altitude + CLIMB as i32).min(goal)
    }
}

pub(super) fn separation(dx: i32, dy: i32) -> i32 {
    // The same 13 fractional bits used for ballistic ranges also govern
    // when an approaching fighter changes speed.
    let square = u64::from(dx.unsigned_abs()).pow(2) + u64::from(dy.unsigned_abs()).pow(2);
    super::range_square(square).isqrt().min(i32::MAX as u64) as i32
}

impl Battle {
    pub fn configure_airfield(
        &mut self,
        id: u32,
        kind: u16,
        reload: bool,
        offsets: &[Option<AirfieldSlot>],
    ) {
        let Some(i) = self.index_of(id) else { return };
        let pad = self.units[i];
        if pad.kind != KIND_BASE || pad.hp <= 0 {
            return;
        }
        let (w, h) = self.structure_size(id).unwrap_or((1, 1));
        let mut slots = Vec::with_capacity(offsets.len());
        for (slot, &offset) in offsets.iter().enumerate() {
            let Ok(slot) = u8::try_from(slot) else { break };
            let (dx, dy) = AirfieldSlot::offset(w, h, slot, offset);
            let x = pad.x * CELL + dx;
            let y = pad.y * CELL + dy;
            let Some(cell) =
                self.cell_index((x + 128).div_euclid(CELL), (y + 128).div_euclid(CELL))
            else {
                continue;
            };
            let berth = Berth {
                pad: id,
                slot,
                cell,
                x,
                y,
                z: offset.map_or(0, |v| v.z.max(0) as u32),
            };
            let contact = self
                .airfield
                .airports
                .get(&id)
                .and_then(|pad| pad.slots.get(slots.len()))
                .filter(|dock| dock.berth == berth)
                .and_then(|dock| dock.contact);
            slots.push(AirDock { berth, contact });
        }
        let previous = self.airfield.airports.get(&id);
        self.airfield.airports.insert(
            id,
            Airport {
                heading: previous.map_or(0, |pad| pad.heading),
                kind,
                reload,
                slots,
            },
        );
    }

    /// A docked aircraft follows its airport on a permanent change of owner.
    /// A reserved slot in a return route is not a physical attachment.
    pub(super) fn parked_aircraft(&self, depot: usize) -> impl Iterator<Item = u32> + '_ {
        self.airfield
            .airports
            .get(&self.units[depot].id)
            .into_iter()
            .flat_map(|pad| &pad.slots)
            .filter_map(move |dock| {
                let berth = dock.berth;
                let i = self.air_occ.get(&berth.cell)?.checked_sub(1)? as usize;
                let unit = self.units.get(i)?;
                let craft = self.airfield.aircraft.get(&unit.id)?;
                (unit.hp > 0
                    && self.same_owner(i, depot)
                    && craft.state.leg == Leg::Parked
                    && craft.state.home == Some(berth))
                .then_some(unit.id)
            })
    }

    /// A Guard visit starts service. The aircraft owns its subsequent reload timer.
    pub(super) fn inspect_airport(&mut self, ui: usize) {
        let depot = self.units[ui];
        let id = depot.id;
        let traffic = &mut self.airfield;
        let Some(pad) = traffic.airports.get(&id) else {
            return;
        };
        if !pad.reload {
            return;
        }
        for AirDock { berth, .. } in &pad.slots {
            let Some(i) = self
                .air_occ
                .get(&berth.cell)
                .and_then(|mark| mark.checked_sub(1))
            else {
                continue;
            };
            let Some(unit) = self.units.get(i as usize) else {
                continue;
            };
            if unit.side != depot.side || unit.hp <= 0 {
                continue;
            }
            let Some(craft) = traffic.aircraft.get_mut(&unit.id) else {
                continue;
            };
            if craft.state.leg != Leg::Parked
                || craft.state.service != PadService::Idle
                || craft.state.ammo >= craft.rule.ammo
                || craft.state.home.is_some_and(|h| h.pad != id)
                || craft
                    .allowed
                    .as_ref()
                    .is_some_and(|v| !v.contains(&pad.kind))
            {
                continue;
            }
            craft.state.service = PadService::Reload(0);
        }
    }

    fn landing_service(&self, home: Berth, needs_service: bool) -> PadService {
        // A repair mission takes precedence on a dual-purpose facility.
        if self
            .index_of(home.pad)
            .is_some_and(|i| self.abilities.rows[i].dock.enabled)
        {
            PadService::Repair {
                due: self.tick.saturating_add(REPAIR_CONTACT_DELAY),
                active: false,
            }
        } else if needs_service && self.airfield.airports[&home.pad].reload {
            PadService::Reload(0)
        } else {
            PadService::Idle
        }
    }

    fn visit_aircraft_reload(
        &mut self,
        ui: usize,
        home: Berth,
        f: &mut Flight,
        rule: FixedWingProfile,
        debit: &mut super::DebitRepair<'_>,
    ) -> PadService {
        let pad = &self.airfield.airports[&home.pad];
        if !pad.reload {
            return PadService::Idle;
        }
        let period = rule.reload_ticks.max(1);
        let due = if let PadService::AirfieldRepair(due) = f.service {
            due
        } else {
            // A damaged return goes through the first reload cycle even
            // when the sortie ended without firing.
            let elapsed = match f.service {
                PadService::Reload(ticks) => ticks.saturating_add(1),
                PadService::Idle if f.ammo < rule.ammo && !self.needs_service_visit(home.pad) => 1,
                _ => return PadService::Idle,
            };
            if elapsed < period {
                return PadService::Reload(elapsed);
            }
            if f.ammo < rule.ammo {
                f.ammo += 1;
                if f.ammo < rule.ammo {
                    return PadService::Reload(0);
                }
            }
            // The visit after rearming starts the first paid interval.
            self.tick.saturating_add(1).saturating_add(period)
        };
        let unit = self.units[ui];
        if unit.hp >= self.unit_max_hp(ui)
            || !pad
                .slots
                .iter()
                .any(|dock| dock.berth == home && dock.contact == Some(unit.id))
        {
            return PadService::Idle;
        }
        if self.tick < due {
            return PadService::AirfieldRepair(due);
        }
        let Some(ti) = self.index_of(home.pad) else {
            return PadService::Idle;
        };
        let dock = self.abilities.rows[ti].dock;
        if dock.enabled || dock.step == 0 {
            return PadService::Idle;
        }
        if let Some(heal) = self.pay_for_service(ui, ti, debit) {
            self.heal_hitpoints(unit.id, heal);
            if self.units[ui].hp >= self.unit_max_hp(ui) {
                return PadService::Idle;
            }
        }
        PadService::AirfieldRepair(self.tick.saturating_add(period))
    }

    fn visit_aircraft_repair(
        &mut self,
        ui: usize,
        home: Berth,
        service: PadService,
        debit: &mut super::DebitRepair<'_>,
    ) -> PadService {
        let Some(ti) = self.index_of(home.pad) else {
            return PadService::Idle;
        };
        if !self.abilities.rows[ti].dock.enabled {
            return PadService::Idle;
        }
        if let PadService::Repair { due, active } = service {
            if self.tick < due {
                return service;
            }
            let max = self.unit_max_hp(ui);
            if self.units[ui].hp < max {
                let (active, due) = self.service_step(ui, ti, active, debit);
                if self.units[ui].hp < max {
                    return PadService::Repair { due, active };
                }
            }
        }
        // Movement consumes the new order on the next flight visit.
        // A blocked perimeter holds the berth without restarting billing.
        self.ensure_occupancy();
        if let Some((x, y)) = self.service_exit(self.units[ui].id, self.units[ti]) {
            self.agents[ui].order = Order::Move { x, y };
            PadService::Idle
        } else {
            PadService::WaitForExit
        }
    }

    fn needs_service_visit(&self, id: u32) -> bool {
        self.index_of(id).is_some_and(|ui| {
            matches!(
                self.agents[ui].building_guard,
                Some(super::bindings::BuildingGuard::Service(_))
            ) && !self.has_weapon(ui)
        })
    }

    pub fn set_aircraft_pose_dir(&mut self, pose_dir: u8) {
        self.airfield.pose_dir = pose_dir;
    }

    /// Map facing is a byte. Placed airports can be oriented independently
    /// from the aircraft delivered or assigned to them.
    pub fn seed_airport_heading(&mut self, pad: u32, facing: u8) {
        if self.tick == 0
            && let Some(airport) = self.airfield.airports.get_mut(&pad)
        {
            airport.heading = u16::from(facing) << 8;
        }
    }

    fn parking_heading(&self, berth: Berth) -> u16 {
        let pad = &self.airfield.airports[&berth.pad];
        let heading = self
            .body_yaw32(berth.pad)
            .map(turret::DriveTurn::heading)
            .unwrap_or(pad.heading);
        // Round the contact's current direction to the nearest octant.
        ((heading.wrapping_add(4096) >> 13) & 7) << 13
    }

    /// Fixed wings have a separate airframe angle. Navigation continues to
    /// steer toward the dock as the airframe rotates into its parked pose.
    pub fn airframe_yaw32(&self, id: u32) -> Option<u16> {
        Some(self.airfield.aircraft.get(&id)?.state.mount.yaw())
    }

    pub fn configure_fixed_wing(
        &mut self,
        id: u32,
        rule: FixedWingProfile,
        docks: Option<&[u16]>,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.agents[i].mobility != MOBILITY_FLY || self.units[i].hp <= 0 {
            return false;
        }
        let allowed = docks.map(<[u16]>::to_vec);
        // Creation consumes a map-facing byte. The same rule selects an
        // octant when an airframe has no contact near its waypoint.
        let initial = Heading::from_yaw(turret::DriveTurn::yaw_from_raw(
            u16::from(self.airfield.pose_dir) << 8,
        ));
        let delivery = self.airfield.deliveries.remove(&id);
        let state = self.airfield.aircraft.get(&id).map_or_else(
            || Flight {
                home: delivery,
                course: initial,
                mount: initial,
                previous_yaw: initial.yaw(),
                ammo: rule.initial_ammo.min(rule.ammo),
                previous_position: [self.units[i].x * CELL, self.units[i].y * CELL, 0],
                ..Flight::default()
            },
            |old| old.state,
        );
        self.airfield.aircraft.insert(
            id,
            Aircraft {
                rule,
                allowed,
                state,
            },
        );
        true
    }

    pub fn aircraft_offset_256(&self, id: u32) -> Option<(i16, i16)> {
        Some(self.airfield.aircraft.get(&id)?.state.offset)
    }

    pub fn aircraft_airborne(&self, id: u32) -> bool {
        self.airfield
            .aircraft
            .get(&id)
            .is_some_and(|a| a.state.leg != Leg::Parked)
    }

    pub fn aircraft_ammo(&self, id: u32) -> Option<(u16, u16)> {
        let craft = self.airfield.aircraft.get(&id)?;
        (craft.rule.ammo != 0).then_some((craft.state.ammo, craft.rule.ammo))
    }

    /// Whether the aircraft can take an order to fire at a cell. Airlifts and
    /// off-map strikes keep the route and the target of their own mission.
    pub(super) fn fixed_wing_takes_cells(&self, id: u32) -> bool {
        self.airfield
            .aircraft
            .get(&id)
            .is_some_and(|craft| !craft.state.strike && !matches!(craft.state.leg, Leg::Airlift(_)))
    }

    pub(super) fn fixed_wing_can_fire(&self, i: usize) -> bool {
        self.airfield
            .aircraft
            .get(&self.units[i].id)
            .is_none_or(|craft| {
                if let Leg::Deck(phase) = craft.state.leg {
                    return phase.can_fire() && self.agents[i].naval.ammo != 0;
                }
                (craft.state.leg == Leg::Release
                    || (!craft.state.strike
                        && craft.state.leg == Leg::Airlift(AirliftStage::Inbound)
                        && craft.rule.ammo != 0))
                    && craft.state.height != 0
                    && (craft.rule.ammo == 0 || craft.state.ammo > 0)
            })
    }

    /// Configure the ammunition unit for an airport or strike pass.
    pub fn set_aircraft_single_round(&mut self, enabled: bool) {
        self.airfield.single_round = enabled;
    }

    /// A strike or pad sortie releases one round or a salvo per pass.
    /// Deck aircraft strafe and have a separate magazine and release cadence.
    pub(super) fn fixed_wing_release(&self, id: u32) -> bool {
        self.airfield.aircraft.get(&id).is_some_and(|craft| {
            matches!(
                craft.state.leg,
                Leg::Release | Leg::Airlift(AirliftStage::Inbound)
            )
        })
    }

    pub(super) fn fixed_wing_fired(&mut self, i: usize, recipient: Option<usize>) {
        if self.person_controlled(i)
            && let Some(([x, y, h], _, _)) = self.airfield.previous_launch(self.units[i].id)
        {
            // Sample the airframe before movement, not the new cell or a wing hardpoint.
            let cell = |v: i32| (v + CELL / 2).div_euclid(CELL);
            let (cx, cy) = (cell(x), cell(y));
            let z = self.ground_aim_point(cx, cy)[2].saturating_add(h);
            let origin = [cx, cy, z];
            let target = if let Some(ti) = recipient {
                let [tx, ty, tz] = self.object_center_256(ti);
                [cell(tx), cell(ty), tz]
            } else if let Order::AttackGround { x, y, .. } = self.agents[i].order {
                [x, y, self.ground_aim_point(x, y)[2]]
            } else {
                origin
            };
            let viewer = if self.campaign {
                super::SIDE_PLAYER
            } else {
                self.units[i].side
            };
            let sight = super::AircraftSight {
                viewer,
                origin,
                target,
            };
            // A salvo can release several rounds in the same visit.
            let pending = &mut self.projectiles.aircraft_sight;
            if pending.last() != Some(&sight) {
                pending.push(sight);
            }
        }
        if self.bursting(i) {
            return;
        }
        let Some(craft) = self.airfield.aircraft.get_mut(&self.units[i].id) else {
            return;
        };
        let f = &mut craft.state;
        if matches!(f.leg, Leg::Deck(_)) {
            // The first release commits the pass. A subsequent release
            // updates the navigation object, sampled on the next visit.
            if f.leg == Leg::Deck(DeckPhase::Pass) {
                if let Some(ti) = recipient {
                    f.target = self.units[ti].id;
                } else if let Order::AttackGround { x, y, .. } = self.agents[i].order {
                    f.target = 0;
                    f.approach = Some((x * CELL, y * CELL));
                }
            }
            // The hangar owns the magazine. Keep the run straight throughout
            // a strafing pass, including the gaps between its discharges.
            f.leg = Leg::Deck(DeckPhase::Pass);
            return;
        }
        f.ammo = f.ammo.saturating_sub(1);
        if matches!(f.leg, Leg::Airlift(_)) {
            return;
        }
        // The maneuver waits the primary weapon's base interval. Random
        // rearm variation belongs to the next shot, not the flight path.
        f.leg = Leg::BreakAway {
            remaining: self.agents[i].spec.map_or(1, |spec| spec.rof.max(1)),
        };
        f.service = PadService::Idle;
    }

    fn berth_open(&self, dock: &AirDock, occupant: Option<usize>) -> bool {
        let mark = self.layer_mark(dock.berth.cell, MOBILITY_FLY);
        if mark != 0 && Some(mark as usize - 1) != occupant {
            return false;
        }
        let own = occupant.map(|i| self.units[i].id);
        dock.contact.is_none() || dock.contact == own
    }

    /// Operational, unoccupied departures in producer id and authored slot order.
    /// Inbound aircraft keep their reservation through touchdown.
    pub fn open_airfield_slots(
        &self,
        side: u8,
    ) -> impl Iterator<Item = (u32, u16, u8, (i32, i32))> + '_ {
        self.airfield
            .airports
            .iter()
            .filter(move |&(&id, _)| {
                self.index_of(id).is_some_and(|i| {
                    self.units[i].side == side && self.units[i].hp > 0 && !self.building_up(i)
                })
            })
            .flat_map(move |(&id, pad)| {
                pad.slots
                    .iter()
                    .filter(move |dock| self.berth_open(dock, None))
                    .map(move |dock| (id, pad.kind, dock.berth.slot, self.cell_xy(dock.berth.cell)))
            })
    }

    fn available_berth(&self, i: usize, px: i32, py: i32, old: Option<Berth>) -> Option<Berth> {
        let unit = self.units[i];
        let profile = self.airfield.aircraft.get(&unit.id)?;
        let mut best = None;
        let mut closest = i64::MAX;
        for (&id, pad) in &self.airfield.airports {
            if profile
                .allowed
                .as_ref()
                .is_some_and(|types| !types.contains(&pad.kind))
            {
                continue;
            }
            let Some(p) = self.index_of(id) else { continue };
            if !self.same_owner(i, p) || self.units[p].hp <= 0 || self.building_up(p) {
                continue;
            }
            for dock in &pad.slots {
                if !self.berth_open(dock, Some(i)) {
                    continue;
                }
                let spot = dock.berth;
                if old == Some(spot) {
                    return old;
                }
                let d = i64::from(spot.x - px).pow(2) + i64::from(spot.y - py).pow(2);
                if d < closest {
                    closest = d;
                    best = Some(spot);
                }
            }
        }
        best
    }

    fn valid_berth(&self, i: usize, home: Berth) -> bool {
        let Some(p) = self.index_of(home.pad) else {
            return false;
        };
        self.same_owner(i, p)
            && self.units[p].hp > 0
            && !self.building_up(p)
            && self
                .airfield
                .airports
                .get(&home.pad)
                .is_some_and(|pad| pad.slots.iter().any(|dock| dock.berth == home))
    }

    /// Sample the firing ring once per approach. An airport-bound fighter
    /// can use an occupied ground cell as its airborne navigation point.
    fn firing_cell(&mut self, target: (i32, i32), from: (i32, i32), range: i32) -> (i32, i32) {
        // No point beyond the map diagonal can be in bounds. Skip whole
        // rings outside it, including the unlimited-range sentinel.
        let limit = self.width.saturating_add(self.height).saturating_mul(CELL);
        let mut radius = range.saturating_sub(CELL);
        if radius > limit {
            radius = limit.saturating_sub((limit - radius).rem_euclid(CELL));
        }
        while radius > CELL {
            let mut best = None;
            let mut previous = None;
            for dir in 0..16u16 {
                let (dx, dy) = displacement(dir << 12, radius);
                let x = target.0.saturating_add(dx);
                let y = target.1.saturating_add(dy);
                let cell = (
                    x.saturating_add(128).div_euclid(CELL),
                    y.saturating_add(128).div_euclid(CELL),
                );
                if !self.in_bounds(cell.0, cell.1) || !self.cell_playable(cell.0, cell.1) {
                    continue;
                }
                let distance = separation(x - from.0, y - from.1);
                if best.is_none_or(|(_, d)| distance < d) {
                    previous = best;
                    best = Some((cell, distance));
                }
            }
            if let Some(first) = best {
                let ((x, y), _) = if self.scenario_rng.range(0..=99) < 50 {
                    first
                } else {
                    previous.unwrap_or(first)
                };
                return (x * CELL, y * CELL);
            }
            radius -= CELL;
        }
        target
    }

    fn attack_delay(&mut self, rule: FixedWingProfile) -> u32 {
        rule.attack_rate_ticks
            .saturating_add(self.scenario_rng.range(0..=2))
    }

    /// The approach visit and the following weapon check run a step apart.
    /// A failed range check retries the attack search after the follow-up.
    fn update_approach(
        &mut self,
        f: &mut Flight,
        rule: FixedWingProfile,
        target: (i32, i32),
        from: (i32, i32),
        range: i32,
    ) {
        let distance = separation(
            target.0 - f.previous_position[0],
            target.1 - f.previous_position[1],
        );
        f.leg = match f.leg {
            Leg::Outbound | Leg::Reposition { remaining: 0 | 1 } => {
                f.approach = Some(self.firing_cell(target, from, range));
                Leg::Approach {
                    remaining: self.attack_delay(rule).saturating_add(1),
                }
            }
            Leg::Reposition { remaining } => Leg::Reposition {
                remaining: remaining - 1,
            },
            Leg::Approach { remaining } if remaining > 1 => Leg::Approach {
                remaining: remaining - 1,
            },
            Leg::Approach { .. } | Leg::Release if distance > range => Leg::MissedApproach,
            // Retry is scheduled at the mission visit after a failed shot.
            // Other units may consume scenario draws in between.
            Leg::MissedApproach => Leg::Reposition {
                remaining: self.attack_delay(rule),
            },
            Leg::Approach { .. } => Leg::Release,
            leg => leg,
        };
    }

    /// Navigation consumed the heading at the start of the step. The model
    /// turns at the resulting position, without changing that displacement
    /// or the launch orientation sampled by the weapon earlier this step.
    fn turn_airframe(
        &self,
        f: &mut Flight,
        position: (i32, i32),
        dest: Option<(i32, i32)>,
        rule: &FixedWingProfile,
    ) {
        let (x, y) = position;
        let waypoint = match f.leg {
            Leg::Returning => f.home.map(|h| (h.x, h.y)),
            Leg::Outbound => dest,
            Leg::Holding | Leg::Settling => f.waypoint_center(),
            _ => f.approach.or(dest),
        };
        let facing = if matches!(f.leg, Leg::Release | Leg::BreakAway { .. }) {
            f.aim
        } else if let Some((wx, wy)) = waypoint {
            let (dx, dy) = (wx - x, wy - y);
            if separation(dx, dy) >= CELL || rule.passes_waypoint() {
                bearing(dx, dy)
            } else if let Some(home) = f.home.filter(|_| f.leg == Leg::Returning) {
                self.parking_heading(home)
            } else if let Some((tx, ty)) =
                dest.filter(|_| f.engaged() && !matches!(f.leg, Leg::Egress { .. }))
            {
                bearing(tx - x, ty - y)
            } else {
                u16::from(self.airfield.pose_dir & 7) << 13
            }
        } else {
            f.course.raw()
        };
        f.mount.set(facing, rule.turn_step32);
        f.mount.advance();
    }

    /// Update only registered aircraft. Surface claims remain independent
    /// from the air layer, including when parked on an occupied foundation.
    #[cfg(test)]
    pub(super) fn advance_fixed_wing(&mut self, i: usize) -> bool {
        self.advance_fixed_wing_with_accounts(i, &mut |_, _| false)
    }

    pub(super) fn advance_fixed_wing_with_accounts(
        &mut self,
        i: usize,
        debit: &mut super::DebitRepair<'_>,
    ) -> bool {
        let unit = self.units[i];
        let Some(craft) = self.airfield.aircraft.get(&unit.id) else {
            return false;
        };
        if let Leg::Deck(phase) = craft.state.leg {
            if self.agents[i].naval.crash_left == 0 {
                self.advance_deck_flight(i, phase);
                // A firing pass precedes the next aircraft's mission
                // visit. Resolve the real release here, including reload
                // variation, and let the combat pass skip this aircraft.
                if self.fixed_wing_can_fire(i) {
                    self.visit_weapon_release(i);
                }
            }
            return true;
        }
        if let Leg::Airlift(stage) = craft.state.leg {
            if craft.state.strike && stage == AirliftStage::Inbound {
                // The pending attack replaces the formation entry mission.
                self.airfield.aircraft.get_mut(&unit.id).unwrap().state.leg = Leg::Outbound;
            } else if self.agents[i].naval.crash_left == 0 {
                self.advance_airlift(i, stage);
            }
            return true;
        }
        let (rule, mut f) = (craft.rule, craft.state);
        let prior_contact = f.contact_berth();
        let prior = f.move_goal();
        f.sample_mount(rule);
        let px = unit.x * CELL + i32::from(f.offset.0);
        let py = unit.y * CELL + i32::from(f.offset.1);
        f.previous_position = [px, py, f.height as i32];
        let altitude = self.floor_at_offset(i, f.offset).0 + f.height as i32;
        let mut cruising = false;
        let mut nx = px;
        let mut ny = py;
        let mut dest = None;
        let mut approach_from = (px, py);
        let mut target = 0;
        let mut cell = None;
        let mut range = 0;
        match self.agents[i].order {
            Order::Attack { target: id } => {
                if let Some(ti) = self
                    .index_of(id)
                    .filter(|&ti| self.units[ti].hp > 0 && self.can_engage_target(i, ti))
                {
                    let enemy = self.units[ti];
                    target = id;
                    dest = Some((enemy.x * CELL, enemy.y * CELL));
                    if let Order::Move { x, y } = self.agents[ti].order {
                        approach_from = (x * CELL, y * CELL);
                    }
                    range = self
                        .select_engage_weapon(i, ti)
                        .map_or(0, |(_, weapon)| weapon.range_256);
                } else {
                    self.agents[i].order = Order::Idle;
                }
            }
            Order::AttackGround { x, y, scenery } => {
                let reach = self
                    .ground_weapon(i, x, y)
                    .filter(|_| !scenery || self.has_scenery(x, y))
                    .map(|(_, weapon)| weapon.range_256);
                if let Some(reach) = reach {
                    cell = Some((x, y));
                    dest = Some((x * CELL, y * CELL));
                    range = reach;
                } else {
                    self.agents[i].order = Order::Idle;
                }
            }
            Order::Move { x, y } => {
                let (x, y) = self.admit_waypoint(i, &mut f, &rule, (x, y));
                dest = Some((x * CELL, y * CELL));
            }
            _ => {}
        }
        if f.home.is_some_and(|h| !self.valid_berth(i, h)) {
            f.home = None;
            f.service = PadService::Idle;
            if matches!(f.leg, Leg::Landing { .. }) {
                f.leg = Leg::Returning;
            }
        }
        let entering = f.leg == Leg::Returning && f.home.is_some();
        let mut settling = false;
        let mut steering = false;
        let mut inward = None;
        let armed = rule.ammo == 0 || f.ammo > 0;
        if (target != 0 || cell.is_some()) && !armed && !f.leg.attacking() {
            // The attack waits until the aircraft has new ammunition. Only an
            // airfield supplies it, so any other aircraft drops the order.
            if rule.landing != Landing::Airfield {
                self.agents[i].order = Order::Idle;
            }
            (target, cell, dest) = (0, None, None);
        }
        let attacking = target != 0 || cell.is_some();
        if f.leg == Leg::Parked {
            if rule.landing != Landing::Airfield
                && dest == Some((unit.x * CELL, unit.y * CELL))
                && !attacking
            {
                self.agents[i].order = Order::Idle;
                dest = None;
                f.waypoint = None;
            }
            let departing = dest.is_some();
            if f.home.is_none() && rule.landing == Landing::Airfield {
                f.home = self.available_berth(i, px, py, None).filter(|h| {
                    (h.x + 128).div_euclid(CELL) == unit.x && (h.y + 128).div_euclid(CELL) == unit.y
                });
            }
            if let Some(home) = f.home {
                (nx, ny, f.height) = (home.x, home.y, home.z);
                if !departing {
                    f.service = match f.service {
                        PadService::Repair { .. } | PadService::WaitForExit => {
                            self.visit_aircraft_repair(i, home, f.service, debit)
                        }
                        PadService::Idle
                        | PadService::Reload(_)
                        | PadService::AirfieldRepair(_) => {
                            self.visit_aircraft_reload(i, home, &mut f, rule, debit)
                        }
                    };
                }
            }
            f.mount.advance();
            if departing {
                // A new sortie departs along the parked airframe heading,
                // regardless of the last inbound velocity.
                // The pad keeps a column reservation, not the previous
                // sortie's position in the airborne search order.
                self.agents[i].air_membership.entered = self.tick;
                f.course = f.mount;
                f.leg = Leg::Outbound;
                f.lift = 0;
                f.service = PadService::Idle;
            }
        }
        if f.leg != Leg::Parked {
            let speed = (i32::from(rule.speed) * CELL / 100).clamp(1, 255);
            let turn = rule.turn_step32;
            if dest.is_none() && !f.leg.unordered() {
                if f.strike {
                    // The formation owner will supply the withdrawal route.
                    f.leg = Leg::Egress { remaining: 0 };
                } else {
                    self.stand_down(i, &mut f, &rule, (px, py));
                }
            } else if dest.is_some()
                && ((target, cell) != (f.target, f.cell) || f.leg.unordered())
                && (!attacking || armed)
            {
                f.leg = Leg::Outbound;
                f.approach = None;
            } else if f.leg == Leg::Returning && f.home.is_none() {
                f.home = self.available_berth(i, px, py, None);
            }
            if self.lose_stranded_aircraft(i, &f) {
                return true;
            }
            f.target = target;
            f.cell = cell;
            if attacking {
                f.waypoint = None;
            }
            // The movement step uses the navigation point from its start.
            // A new attack visit can replace that point for the next step.
            let active_approach = f.approach;
            if attacking && let Some(point) = dest {
                self.update_approach(&mut f, rule, point, approach_from, range);
            }
            let inbound = f.home.filter(|_| f.leg == Leg::Returning).map(|home| {
                let (dx, dy) = (home.x - px, home.y - py);
                (dx, dy, separation(dx, dy))
            });
            if inbound.is_some() && !entering {
                f.enter_check = self.tick.saturating_add(2);
            }
            // Vertical movement and the enter mission run independently.
            let descending = inbound.is_some_and(|(_, _, d)| {
                let d = d as u32;
                d == 0 || (d <= FINAL_APPROACH && d * 10 < rule.slowdown_distance)
            });
            if inbound.is_some() {
                f.poll_entry(self.tick, descending);
            }
            if descending || matches!(f.leg, Leg::Landing { .. }) {
                if let Some(home) = f.home {
                    f.mount.set(self.parking_heading(home), turn);
                    f.mount.advance();
                    let dz = f.height.saturating_sub(home.z);
                    f.height = f
                        .height
                        .saturating_sub((dz / 20).clamp(CLIMB, DESCENT))
                        .max(home.z);
                    if matches!(f.leg, Leg::Landing { center_at } if self.tick >= center_at) {
                        nx += (home.x - px).clamp(-5, 5);
                        ny += (home.y - py).clamp(-5, 5);
                    }
                    if f.height == home.z && (nx, ny) == (home.x, home.y) {
                        f.leg = Leg::Parked;
                        f.service = self.landing_service(
                            home,
                            f.ammo < rule.ammo || unit.hp < self.unit_max_hp(i),
                        );
                        f.thrust = Thrust::default();
                        f.approach = None;
                    }
                }
            } else if self.keeps_settling(i, &mut f)
                && let Some((x, y)) = f.waypoint_center()
            {
                settling = true;
                steering = true;
                f.course.advance();
                let drift = displacement(f.course.raw(), f.thrust.coast(speed));
                let correction = center_step(x - px - drift.0, y - py - drift.1);
                nx = px + drift.0 + correction.0;
                ny = py + drift.1 + correction.1;
            } else {
                cruising = true;
                f.lift = f.lift.saturating_add(1);
                steering = f.lift >= 2;
                if f.lift > 2 && !f.waits() {
                    let waypoint = match f.leg {
                        Leg::Returning => f.home.map(|pad| (pad.x, pad.y)),
                        Leg::Outbound => dest,
                        Leg::Holding => f.waypoint_center(),
                        _ => active_approach.or(f.approach).or(dest),
                    };
                    let mut distance = u32::MAX;
                    if let Some((x, y)) = waypoint {
                        let (dx, dy) = (x - px, y - py);
                        let toward = bearing(dx, dy);
                        distance = separation(dx, dy) as u32;
                        if matches!(f.leg, Leg::BreakAway { .. }) {
                            f.course.set(f.aim, turn);
                        } else {
                            inward = Some(toward);
                            if let Some((tx, ty)) = dest {
                                f.aim = bearing(tx - px, ty - py);
                            }
                            if rule.landing != Landing::Ground
                                || attacking
                                || can_bank(f.course.raw(), toward, distance as i32)
                            {
                                f.course.set(toward, turn);
                            }
                        }
                    } else {
                        // Keep circling while no friendly dock is free.
                        let orbit = f
                            .course
                            .raw()
                            .wrapping_add(turret::DriveTurn::heading(turn));
                        f.course.set(orbit, turn);
                    }
                    f.course.advance();
                    let braking = f.transit_braking(&rule);
                    let velocity = if self.end_transit(i, &mut f, &rule, distance) {
                        f.thrust.coast(speed)
                    } else {
                        f.thrust.advance(speed, distance, braking)
                    };
                    let delta = displacement(f.course.raw(), velocity);
                    nx = px.saturating_add(delta.0);
                    ny = py.saturating_add(delta.1);
                    if f.in_transit()
                        && let Some(point) = waypoint
                    {
                        let level = altitude - i32::from(rule.flight_level);
                        (nx, ny) = self.sink_toward(i, (nx, ny), point, level);
                    }
                }
            }
            // The latch holds the release arc for the weapon's rearm time.
            // The next mission visit still flies the old approach before
            // assigning the pad. A fresh player order may interrupt it.
            if let Leg::BreakAway { remaining } = f.leg {
                if remaining > 1 {
                    f.leg = Leg::BreakAway {
                        remaining: remaining - 1,
                    };
                } else if !armed {
                    self.agents[i].order = Order::Idle;
                    f.leg = Leg::Egress {
                        remaining: self.attack_delay(rule),
                    };
                } else {
                    f.leg = Leg::Outbound;
                }
            } else if let Leg::Egress { remaining } = f.leg {
                if remaining <= 1 && f.strike {
                    f.leg = Leg::Egress { remaining: 0 };
                } else if remaining <= 1 {
                    self.stand_down(i, &mut f, &rule, (nx, ny));
                    f.enter_check = self.tick.saturating_add(2);
                } else {
                    f.leg = Leg::Egress {
                        remaining: remaining - 1,
                    };
                }
            }
        }
        let (x, y) = ((nx + 128).div_euclid(CELL), (ny + 128).div_euclid(CELL));
        if !self.move_airframe_column(i, x, y) {
            nx = px;
            ny = py;
            if let Some(toward) = inward {
                f.course.set(toward, rule.turn_step32);
            } else {
                let yaw = (f.course.yaw() + rule.turn_step32.min(turret::YAW_CIRCLE))
                    % turret::YAW_CIRCLE;
                f.course = Heading::from_yaw(yaw);
            }
            if f.leg == Leg::Returning {
                f.home = None;
            }
        }
        if steering {
            self.turn_airframe(&mut f, (nx, ny), dest, &rule);
        }
        f.offset = (
            (nx - self.units[i].x * CELL) as i16,
            (ny - self.units[i].y * CELL) as i16,
        );
        f.delta = ((nx - px) as i16, (ny - py) as i16);
        if cruising || settling {
            // Rising or falling ground does not move the aircraft. It
            // returns to its clearance at the ordinary climb or sink rate.
            let floor = self.floor_at_offset(i, f.offset).0;
            let clearance = if settling { 0 } else { rule.flight_level };
            f.height =
                (approach_level(altitude, floor + i32::from(clearance)) - floor).max(0) as u32;
        }
        if settling && f.height == 0 {
            f.leg = Leg::Parked;
            f.thrust = Thrust::default();
            f.waypoint = None;
        }
        self.airfield
            .update_deck_claim(unit.id, prior, f.move_goal());
        self.agents[i].motion.air_height = f.height;
        self.airfield.update_contact(unit.id, prior_contact, &f);
        self.airfield.aircraft.get_mut(&unit.id).unwrap().state = f;
        true
    }
}

#[cfg(test)]
mod tests;
