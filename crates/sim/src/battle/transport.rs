//! Passenger boarding / unload for player transports (kind-1 carriers).
//! Cargo and pending reservations live in compact vecs; empty pending is O(1).
//! OpenTopped riders fire from limbo; Gunner IFV swaps the host weapon with the
//! first actively boarded passenger's IFV mode. Parent owns `Battle::transport`, tick wiring, and
//! Techno defaults (`configure_lift` / match bind).

mod cargo;
mod depot;
mod landing;
mod manifest;

use alloc::{boxed::Box, collections::BTreeMap, sync::Arc, vec::Vec};

use super::{
    Agent, Ballistics, Battle, KIND_BASE, KIND_INFANTRY, KIND_TANK, MOBILITY_FLY, Order, SIDE_ALLY,
    SIDE_ENEMY, SIDE_NEUTRAL, SIDE_PLAYER, Unit, WeaponSpec, abilities::UnitAbility, chebyshev,
    default_hp, entry::BerthPose, maneuvers::Maneuver, mul_millipercent, projectiles::ShotPayload,
    secondary_weapon,
};

/// Compact limbo cargo + pending board queue for one battle.
pub(super) struct Transport {
    /// Boarded passengers (Unit + Agent), sparse-compact by append / ordered remove.
    cargo: cargo::Cargo,
    /// Active depots only. Capture the killer's house before culling the
    /// shooter, so simultaneous losses resolve in either roster order.
    depots: BTreeMap<u32, (u8, Option<u32>)>,
    /// Reuse the ready list across ticks. Boarding order never governs combat order.
    ready: Vec<usize>,
    pub(super) exits: Vec<(u32, i32, i32)>,
    /// Reservations still approaching a carrier.
    pending: Vec<PendingBoard>,
    /// Landed transports holding an exit while their passengers disembark.
    unloading: Vec<landing::Unload>,
    /// OpenTopped=yes carriers (sorted unique ids).
    open_topped: Vec<u32>,
    /// Indexed by the compact carrier type, shared across all hulls.
    ports: BTreeMap<u16, Box<[[i16; 3]]>>,
    /// Shared by all shelters of a type, independent of the current owner.
    shelter_secondary: BTreeMap<u16, (WeaponSpec, Ballistics)>,
    /// Only types with a rank-specific shelter weapon occupy a row.
    elite_occupants: BTreeMap<u16, (WeaponSpec, Ballistics)>,
    /// All vehicles of one packed type share the same immutable loadouts.
    gunner_types: BTreeMap<u16, Arc<GunnerTable>>,
    /// CombatDamage OpenToppedDamageMultiplier as millipercent (default 1000).
    open_damage_1000: u16,
    /// CombatDamage OpenToppedRangeBonus in cells (default 0).
    open_range_bonus: i32,
    pub(super) open_warp_distance_256: u32,
    bunker_range_bonus: i32,
    bunker_damage_1000: u16,
    bunker_rof_1000: u16,
}

impl Transport {
    pub(super) fn open_rider(&self, id: u32) -> Option<(usize, u32, u8)> {
        let slot = self.cargo.slot(id)?;
        let entry = &self.cargo[slot];
        if entry.unit.hp <= 0 {
            return None;
        }
        self.open_topped.binary_search(&entry.carrier_id).ok()?;
        Some((slot, entry.carrier_id, entry.unit.side))
    }

    pub(super) fn firing_occupant(&self, carrier: u32, port: u8) -> Option<usize> {
        self.cargo
            .slots(carrier)
            .filter(|&i| {
                let e = &self.cargo[i];
                e.unit.hp > 0 && e.admission != Admission::Depot
            })
            .nth(usize::from(port))
    }

    pub(super) fn rider_side(&self, slot: usize) -> u8 {
        self.cargo[slot].unit.side
    }

    pub(super) fn rider_combat_mut(&mut self, slot: usize) -> (&mut UnitAbility, &mut Agent) {
        let entry = &mut self.cargo[slot];
        (&mut entry.ability, &mut entry.agent)
    }

    pub(super) fn rider_combat(&self, slot: usize) -> (&UnitAbility, &Agent) {
        let entry = &self.cargo[slot];
        (&entry.ability, &entry.agent)
    }
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            cargo: cargo::Cargo::default(),
            depots: BTreeMap::new(),
            ready: Vec::new(),
            exits: Vec::new(),
            pending: Vec::new(),
            unloading: Vec::new(),
            open_topped: Vec::new(),
            ports: BTreeMap::new(),
            shelter_secondary: BTreeMap::new(),
            elite_occupants: BTreeMap::new(),
            gunner_types: BTreeMap::new(),
            open_damage_1000: 1000,
            open_range_bonus: 0,
            open_warp_distance_256: Battle::DEFAULT_OPEN_TOPPED_WARP_DISTANCE as u32 * 256,
            bunker_range_bonus: 0,
            bunker_damage_1000: 1000,
            bunker_rof_1000: 1000,
        }
    }
}

/// One passenger weapon mode, including mount constraints and ballistics.
#[derive(Clone, Copy, Debug)]
pub struct GunnerMode {
    pub primary_aim: Option<(bool, bool, u16)>,
    pub weapons: [WeaponSpec; 2],
    pub ballistics: [Ballistics; 2],
}

#[derive(Debug)]
struct GunnerTable {
    normal: Box<[GunnerMode]>,
    elite: Box<[GunnerMode]>,
}

#[derive(Clone, Debug)]
pub(super) struct GunnerBind {
    table: Arc<GunnerTable>,
    applied: Option<(u8, bool)>,
}

impl GunnerBind {
    fn modes(&self, elite: bool) -> &[GunnerMode] {
        if elite && !self.table.elite.is_empty() {
            &self.table.elite
        } else {
            &self.table.normal
        }
    }
}

/// Rider-side transport fire / IFV flags bound before boarding.
#[derive(Clone, Copy, Debug)]
pub(super) struct RiderBind {
    ifv_mode: u8,
    /// OpenTransportWeapon: -1 = both, 0 = primary, 1 = secondary.
    open_weapon: i8,
    /// FireInTransport for [primary, secondary]; default both true.
    fire_primary: bool,
    fire_secondary: bool,
}

impl Default for RiderBind {
    fn default() -> Self {
        Self {
            ifv_mode: 0,
            open_weapon: -1,
            fire_primary: true,
            fire_secondary: true,
        }
    }
}

/// Campaign command grants are per house. A team script still checks the
/// original side of each member, independently of local input privileges.
#[derive(Clone, Copy)]
enum TransportOrder {
    Player,
    Script(u8),
}

/// The admission belongs to a single stay in the hold. A rider who leaves
/// a preloaded group and boards again enters through the normal order path.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Admission {
    Preloaded,
    Boarded,
    Depot,
}

#[derive(Clone)]
struct CargoEntry {
    carrier_id: u32,
    admission: Admission,
    size: u8,
    unit: Unit,
    agent: Agent,
    /// Ability row owned while limbo (parallel to roster `abilities.rows` by id).
    ability: UnitAbility,
    port: [i16; 3],
    /// Last known carrier cell / mobility for post-cull escape after the hull is gone.
    last_x: i32,
    last_y: i32,
    last_mobility: u8,
    /// The foundation may already be gone by the time cargo is released.
    shelter_size: Option<(i32, i32)>,
}

/// Read-only dock / hospital repair snapshot for one limbo passenger.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct CargoRepairView {
    pub side: u8,
    pub hp: i32,
    pub max_hp: i32,
    pub purchase: u32,
}

#[derive(Clone, Copy)]
struct PendingBoard {
    passenger_id: u32,
    size: u8,
    carrier_id: u32,
    capacity: u8,
    size_limit: u8,
    /// Player reservation: revoked if the carrier leaves the origin cell or leaves idle.
    /// Script approach keeps tracking through carrier motion (force-load path).
    player: bool,
    /// Carrier cell captured when the reservation was created.
    origin_x: i32,
    origin_y: i32,
    /// Last board-follow Move destination issued for this reservation only.
    follow_x: i32,
    follow_y: i32,
}

#[derive(Clone, Copy)]
pub(super) enum BoardingStep {
    Approach(i32, i32),
    Enter { deck: bool },
    Wait,
}

impl Battle {
    /// Mark a living kind-1 carrier as OpenTopped (passengers may fire from limbo).
    /// `enabled=false` clears the flag. Rejects missing / dead / non-tank.
    pub fn configure_open_topped(&mut self, id: u32, enabled: bool) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 || self.units[i].kind != KIND_TANK {
            return false;
        }
        let pos = self
            .transport
            .open_topped
            .binary_search(&id)
            .unwrap_or_else(|p| p);
        if enabled {
            if pos >= self.transport.open_topped.len() || self.transport.open_topped[pos] != id {
                self.transport.open_topped.insert(pos, id);
            }
        } else if pos < self.transport.open_topped.len() && self.transport.open_topped[pos] == id {
            self.transport.open_topped.remove(pos);
        }
        true
    }

    pub fn configure_passenger_ports(&mut self, id: u32, ports: &[[i16; 3]]) {
        let Some(ui) = self.index_of(id) else { return };
        let Some(row) = self.abilities.rows.get(ui) else {
            return;
        };
        self.transport
            .ports
            .entry(row.type_key)
            .or_insert_with(|| ports.into());
        self.refresh_ports(id);
    }

    /// The head of the passenger list is the last rider to enter. A rider
    /// reloading in another slot still occupies its own port.
    fn refresh_ports(&mut self, carrier: u32) {
        if !self.is_open_topped(carrier) {
            return;
        }
        let Some(ui) = self.index_of(carrier) else {
            return;
        };
        let Some(row) = self.abilities.rows.get(ui) else {
            return;
        };
        let Some(ports) = self.transport.ports.get(&row.type_key) else {
            return;
        };
        let mut positions = ports.iter();
        self.transport.cargo.visit_reverse_mut(carrier, |rider| {
            if rider.unit.hp > 0 {
                rider.port = positions.next().copied().unwrap_or_default();
            }
        });
    }

    pub fn open_transporter(&self, id: u32) -> Option<u32> {
        self.transport.open_rider(id).map(|(_, carrier, _)| carrier)
    }

    /// Bind CombatDamage OpenTopped multipliers used by limbo rider fire.
    /// `damage_1000` is millipercent (1000 = 1.0); `range_bonus_cells` adds to rider range.
    pub fn set_open_topped_combat(&mut self, damage_1000: u16, range_bonus_cells: i32) {
        self.transport.open_damage_1000 = damage_1000.max(1);
        self.transport.open_range_bonus = range_bonus_cells.max(0);
    }

    pub const DEFAULT_OPEN_TOPPED_WARP_DISTANCE: i32 = 5;

    /// Maximum separation for an existing passenger beam, independent of firing range.
    pub fn set_open_topped_warp_distance(&mut self, cells: i32) {
        self.transport.open_warp_distance_256 = (cells.max(0) as u32).saturating_mul(256);
    }

    pub fn set_bunker_combat(&mut self, damage: u16, rate: u16, cells: i32) {
        self.transport.bunker_damage_1000 = damage;
        self.transport.bunker_rof_1000 = if rate == 0 { 1000 } else { rate };
        self.transport.bunker_range_bonus = cells.max(0);
    }

    pub(super) fn bunker_vehicle_link(&self, ui: usize) -> Option<u32> {
        let agent = &self.agents[ui];
        if !agent.motion.berthed {
            return None;
        }
        agent.quarters.as_ref()?.berth_partner
    }

    pub fn bunker_host(&self, unit: u32) -> Option<u32> {
        if !self.has_berth_tracks() {
            return None;
        }
        self.bunker_vehicle_link(self.index_of(unit)?)
    }

    pub(super) fn bunker_range(&self, ui: usize) -> i32 {
        if self.bunker_vehicle_link(ui).is_some() {
            self.transport.bunker_range_bonus.saturating_mul(256)
        } else {
            0
        }
    }

    pub(super) fn bunker_weapon(&self, ui: usize, weapon: &mut super::WeaponRef<'_>) -> bool {
        let Some(host) = self.bunker_vehicle_link(ui) else {
            return true;
        };
        if self.bunker_lowering(host).is_some()
            || self.agents[ui]
                .quarters
                .as_ref()
                .and_then(|q| q.facility_start)
                .is_some_and(|at| self.tick.saturating_sub(at) < super::TICKS_PER_SECOND)
        {
            return false;
        }
        weapon.range_256 = weapon.range_256.saturating_add(self.bunker_range(ui));
        weapon.rof = (u32::from(weapon.rof) * 1000 / u32::from(self.transport.bunker_rof_1000))
            .clamp(1, u32::from(u16::MAX)) as u16;
        weapon.damage =
            super::mul_millipercent(weapon.damage, i32::from(self.transport.bunker_damage_1000));
        true
    }

    /// Bind Gunner=yes IFV weapon modes for a living kind-1 carrier.
    /// Each row is `(primary, secondary, primary_ballistics, secondary_ballistics)`.
    /// Mode 0 is the empty-hold default; passenger `IFVMode` selects another row.
    /// Rejects empty / oversized tables without mutation. Applies mode 0 immediately.
    pub fn configure_gunner(
        &mut self,
        id: u32,
        modes: &[(WeaponSpec, WeaponSpec, Ballistics, Ballistics)],
    ) -> bool {
        self.configure_gunner_aim(id, modes, core::iter::empty())
    }

    /// Per-mode primary guidance, omnidirectional fire and turret model.
    pub fn configure_gunner_aim(
        &mut self,
        id: u32,
        modes: &[(WeaponSpec, WeaponSpec, Ballistics, Ballistics)],
        mut aim: impl ExactSizeIterator<Item = (bool, bool, u16)>,
    ) -> bool {
        if aim.len() != 0 && aim.len() != modes.len() {
            return false;
        }
        self.bind_gunner(
            id,
            0,
            modes.iter().map(|&(p, s, pb, sb)| GunnerMode {
                primary_aim: aim.next(),
                weapons: [p, s],
                ballistics: [pb, sb],
            }),
            core::iter::empty(),
        )
    }

    /// Bind both ranks once. Promotion and passenger changes then need no
    /// rule lookup, allocation, or rebuild of the carrier's weapon bank.
    pub fn configure_gunner_loadout(
        &mut self,
        id: u32,
        normal: impl ExactSizeIterator<Item = GunnerMode>,
        elite: impl ExactSizeIterator<Item = GunnerMode>,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let key = self.abilities.rows.get(i).map_or(0, |row| row.type_key);
        self.bind_gunner(id, key, normal, elite)
    }

    fn bind_gunner(
        &mut self,
        id: u32,
        type_key: u16,
        normal: impl ExactSizeIterator<Item = GunnerMode>,
        elite: impl ExactSizeIterator<Item = GunnerMode>,
    ) -> bool {
        if normal.len() == 0
            || normal.len() > usize::from(u8::MAX) + 1
            || (elite.len() != 0 && elite.len() != normal.len())
        {
            return false;
        }
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 || self.units[i].kind != KIND_TANK || self.agents[i].spec.is_none()
        {
            return false;
        }
        let build = || {
            Arc::new(GunnerTable {
                normal: normal.collect(),
                elite: elite.collect(),
            })
        };
        let table = if type_key == 0 {
            build()
        } else {
            Arc::clone(
                self.transport
                    .gunner_types
                    .entry(type_key)
                    .or_insert_with(build),
            )
        };
        self.agents[i].gunner = Some(GunnerBind {
            table,
            applied: None,
        });
        self.refresh_gunner(id);
        true
    }

    /// Bind rider IFV / open-transport fire flags for a living unit (pre-board).
    /// Survives into limbo cargo. `open_weapon`: -1 both, 0 primary, 1 secondary.
    pub fn configure_rider(
        &mut self,
        id: u32,
        ifv_mode: u8,
        open_weapon: i8,
        fire_primary: bool,
        fire_secondary: bool,
    ) -> bool {
        let bind = RiderBind {
            ifv_mode,
            open_weapon: open_weapon.clamp(-1, 1),
            fire_primary,
            fire_secondary,
        };
        if let Some(i) = self.index_of(id) {
            if self.units[i].hp <= 0 {
                return false;
            }
            self.agents[i].rider = bind;
            return true;
        }
        let Some(entry) = self.transport.cargo.rider_mut(id).filter(|e| e.unit.hp > 0) else {
            return false;
        };
        entry.agent.rider = bind;
        let carrier = entry.carrier_id;
        self.refresh_gunner(carrier);
        true
    }

    /// Whether `id` is flagged OpenTopped.
    pub fn is_open_topped(&self, id: u32) -> bool {
        self.transport.open_topped.binary_search(&id).is_ok()
    }

    /// Whether `id` has a Gunner IFV weapon table bound.
    pub fn is_gunner(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.agents[i].gunner.is_some())
    }

    /// Zero-based WeaponN / EliteWeaponN slot currently installed on the hull.
    pub fn gunner_mode(&self, id: u32) -> Option<u8> {
        self.agents[self.index_of(id)?].gunner_mode()
    }

    /// Baseline EnterTransport Air-zone gate: true when passenger or carrier flies.
    /// Player board / order paths must reject; script boarding may still allow
    /// flying carriers via [`Self::scenario_board_one`].
    pub fn enter_transport_air_blocked(&self, passenger: u32, carrier: u32) -> bool {
        for &id in &[passenger, carrier] {
            if let Some(i) = self.index_of(id)
                && self.units[i].hp > 0
                && self.agents[i].mobility == MOBILITY_FLY
            {
                return true;
            }
        }
        false
    }

    /// Living cargo headcount for `carrier` (limbo only).
    pub fn cargo_count(&self, carrier: u32) -> usize {
        let cargo = &self.transport.cargo;
        cargo
            .slots(carrier)
            .filter(|&i| cargo[i].unit.hp > 0)
            .count()
    }

    pub(super) fn assign_cargo_house(&mut self, id: u32, slot: u32) {
        if let Some(entry) = self.transport.cargo.rider_mut(id) {
            entry.agent.house = Some((slot, entry.unit.side));
        }
    }

    fn boarding_host(&self, target: u32, capacity: u8) -> Option<usize> {
        if self.winner.is_some() || capacity == 0 {
            return None;
        }
        let ti = self.index_of(target)?;
        let carrier = self.units[ti];
        if carrier.hp <= 0
            || carrier.kind != KIND_TANK
            || self.agents[ti].mobility == MOBILITY_FLY
            || self.transport_pending_passenger(target)
        {
            return None;
        }
        Some(ti)
    }

    /// Seats include passengers already walking to this host.
    fn boarding_room(&self, target: u32, capacity: u8) -> Option<(Unit, u32)> {
        let ti = self.boarding_host(target, capacity)?;
        if !self.transport_carrier_idle(ti) {
            return None;
        }
        let room = u32::from(capacity).saturating_sub(self.transport_occupied_size(target));
        (room > 0).then_some((self.units[ti], room))
    }

    /// Only an eligible sender asking a real transport can get a refusal.
    /// Check the receiver's size limits separately from passenger eligibility.
    pub fn boarding_refused(
        &self,
        target: u32,
        capacity: u8,
        size_limit: u8,
        riders: impl Iterator<Item = (u32, u8)>,
    ) -> bool {
        let Some(ti) = self.boarding_host(target, capacity) else {
            return false;
        };
        let room = u32::from(capacity).saturating_sub(self.transport_occupied_size(target));
        let mut refused = false;
        for (id, size) in riders {
            if !self.board_passenger_ok(TransportOrder::Player, id, size, target, u8::MAX) {
                continue;
            }
            if self.transport_carrier_idle(ti) && size <= size_limit && u32::from(size) <= room {
                return false;
            }
            refused = true;
        }
        refused
    }

    /// Preview a mixed selection in selection order, without reserving any seats.
    pub fn boarding_candidates(
        &self,
        target: u32,
        capacity: u8,
        size_limit: u8,
        riders: impl Iterator<Item = (u32, u8)>,
    ) -> Vec<u32> {
        let mut ids = Vec::new();
        let Some((_, mut room)) = self.boarding_room(target, capacity) else {
            return ids;
        };
        for (id, size) in riders {
            if u32::from(size) <= room
                && self.board_passenger_ok(TransportOrder::Player, id, size, target, size_limit)
                && !ids.contains(&id)
            {
                ids.push(id);
                room -= u32::from(size);
                if room == 0 {
                    break;
                }
            }
        }
        ids
    }

    /// Atomically order living player passengers to board a friendly transport.
    /// `ids` are `(unit_id, size)`; `capacity` / `size_limit` come from Techno.
    /// Rejects foreign / dead / flyer / building / nesting / overload without mutation.
    /// Player API rejects flying carriers (baseline EnterTransport Air-zone gate);
    /// campaign / script boarding uses [`Self::scenario_board_one`] instead.
    pub fn board(&mut self, ids: &[(u32, u8)], target: u32, capacity: u8, size_limit: u8) -> bool {
        if ids.is_empty() || ids.len() > usize::from(capacity) {
            return false;
        }
        let Some((carrier, room)) = self.boarding_room(target, capacity) else {
            return false;
        };

        // Dedup + validate every passenger before any mutation.
        let mut seen: Vec<u32> = Vec::with_capacity(ids.len());
        let mut new_size: u32 = 0;
        for &(id, size) in ids {
            if !self.board_passenger_ok(TransportOrder::Player, id, size, target, size_limit) {
                return false;
            }
            if seen.contains(&id) {
                return false;
            }
            seen.push(id);
            new_size = new_size.saturating_add(u32::from(size));
        }

        if new_size > room {
            return false;
        }

        // Valid board cancels engineer capture / garrison approach on these passengers.
        self.cancel_capture(&seen);
        self.cancel_garrison(&seen);

        let cx = carrier.x;
        let cy = carrier.y;
        // Apply in request order so the first reserved rider enters first.
        for &(id, size) in ids {
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            self.commit_board_one(ui, size, target, (capacity, size_limit), (cx, cy), true);
        }
        true
    }

    /// Soft unload of a living player transport. The riders get out one at a time.
    /// Gunner IFVs keep the last passenger (baseline EvacuateTransportTask soft).
    /// Player API only; campaign sides use [`Self::scenario_unload_one`].
    pub fn unload(&mut self, target: u32) -> bool {
        self.unload_carrier(TransportOrder::Player, target, false)
    }

    /// Force-unload every living passenger (DeploySelected force / script clear).
    pub fn unload_all(&mut self, target: u32) -> bool {
        self.unload_carrier(TransportOrder::Player, target, true)
    }

    /// Side-validated single board for campaign / script carriers (sides 0/1/2).
    /// Allows flying carriers; passengers stay ground-only (no building / flyer / nesting).
    pub(super) fn scenario_board_one(
        &mut self,
        side: u8,
        id: u32,
        size: u8,
        target: u32,
        capacity: u8,
        limit: u8,
    ) -> bool {
        if self.winner.is_some() || capacity == 0 {
            return false;
        }
        if !matches!(side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY) && !self.ai_team_active(side) {
            return false;
        }
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        let carrier = self.units[ti];
        if carrier.side != side || carrier.hp <= 0 || carrier.kind != KIND_TANK {
            return false;
        }
        if self.transport_pending_passenger(target) {
            return false;
        }
        if !self.board_passenger_ok(TransportOrder::Script(side), id, size, target, limit) {
            return false;
        }
        let occupied = self.transport_occupied_size(target);
        if occupied.saturating_add(u32::from(size)) > u32::from(capacity) {
            return false;
        }

        self.cancel_capture(&[id]);
        self.cancel_garrison(&[id]);

        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let cx = carrier.x;
        let cy = carrier.y;
        // Script / campaign force-load: no idle gate; pending is not revoked on carrier motion.
        self.commit_board_one(ui, size, target, (capacity, limit), (cx, cy), false);
        true
    }

    /// Side-validated unload for a living kind-1 carrier (sides 0/1/2).
    /// Scripts and full unloads empty the hold: a ground carrier one rider at a
    /// time, any other carrier at once or after it has landed. The player path
    /// uses [`Self::unload`], so Gunner IFVs keep the last rider.
    pub(super) fn scenario_unload_one(&mut self, side: u8, target: u32) -> bool {
        // A team's driving carrier lets its riders out one per mission visit.
        if let Some(i) = self.index_of(target)
            && self.agents[i].motion.scale > 0
            && self.agents[i].mobility != MOBILITY_FLY
            && self.units[i].side == side
            && self.cargo_count(target) > 0
        {
            // Answering fire must not make the car drive off meanwhile.
            if matches!(self.agents[i].order, Order::Attack { .. }) {
                self.agents[i].order = Order::Idle;
            }
            return self.winner.is_none() && self.begin_landed_unload(i, false);
        }
        self.unload_carrier(TransportOrder::Script(side), target, true)
    }

    /// Shared unload. `force=true` empties the hold; soft Gunner stops at one rider.
    fn unload_carrier(&mut self, issuer: TransportOrder, target: u32, force: bool) -> bool {
        if self.winner.is_some() {
            return false;
        }
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        let carrier = self.units[ti];
        let permitted = match issuer {
            TransportOrder::Player => self.player_controls_at(ti),
            TransportOrder::Script(side) => {
                carrier.side == side
                    && (matches!(side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY)
                        || self.ai_team_active(side))
            }
        };
        if !permitted || carrier.hp <= 0 || carrier.kind != KIND_TANK {
            return false;
        }
        if self.transport.cargo.last_passenger(target).is_none() {
            return false;
        }

        let gunner = self.is_gunner(target);
        let started = self.cargo_count(target);
        // Soft + gunner + single rider at start → still evacuate that rider (All).
        let keep_last = !force && gunner && started > 1;
        if self.agents[ti].motion.jet != 0 {
            return self.begin_landed_unload(ti, keep_last);
        }
        if self.ground_carrier(ti) {
            return self.order_ground_unload(ti, keep_last);
        }

        self.ensure_occupancy();
        let cx = carrier.x;
        let cy = carrier.y;
        // Carriers without a drive let everyone out at once.
        // LIFO exit (last boarded first), matching evacuate pop-from-end.
        while let Some(ci) = self.transport.cargo.last_passenger(target) {
            if keep_last && self.cargo_count(target) <= 1 {
                break;
            }
            let mode = self.transport.cargo[ci].agent.mobility;
            let Some((x, y)) = self.first_free_adjacent_open_for(cx, cy, mode) else {
                break;
            };
            let entry = self.transport.cargo.remove(ci);
            self.restore_passenger(entry.unit, entry.agent, entry.ability, x, y);
        }
        self.refresh_gunner(target);
        true
    }

    /// Whether `id` still has a pending board reservation.
    pub(super) fn scenario_pending(&self, id: u32) -> bool {
        self.transport_pending_passenger(id)
    }

    /// Drop pending board reservations for the given passenger ids (best-effort).
    /// Frees reserved capacity; clears only the board-follow Move for that reservation.
    pub fn cancel_boarding(&mut self, ids: &[u32]) {
        if ids.is_empty() || self.transport.pending.is_empty() {
            return;
        }
        let mut i = 0;
        while i < self.transport.pending.len() {
            let pid = self.transport.pending[i].passenger_id;
            if ids.contains(&pid) {
                self.release_pending_at(i);
            } else {
                i += 1;
            }
        }
    }

    /// All non-depot passengers in boarding order. Check HP separately
    /// when a caller requires a living occupant.
    pub fn passengers(&self) -> impl Iterator<Item = (u32, &Unit)> + '_ {
        self.transport
            .cargo
            .iter()
            .filter(|e| e.admission != Admission::Depot)
            .map(|e| (e.carrier_id, &e.unit))
    }

    /// Visit occupied holds in ascending carrier ID order. Each group yields
    /// the same passengers in boarding order as `passengers_of`, regardless
    /// of HP. A hold containing only depot workers yields an empty group.
    pub fn passenger_groups(&self) -> impl Iterator<Item = (u32, impl Iterator<Item = &Unit>)> {
        self.transport.cargo.passenger_groups()
    }

    /// The same members and order as `passengers` for a single host.
    pub fn passengers_of(&self, carrier: u32) -> impl Iterator<Item = &Unit> + '_ {
        let cargo = &self.transport.cargo;
        cargo.slots(carrier).filter_map(|i| {
            let e = &cargo[i];
            (e.admission != Admission::Depot).then_some(&e.unit)
        })
    }

    /// Look up one passenger, with the same depot exclusion as `passengers`.
    pub fn passenger(&self, id: u32) -> Option<&Unit> {
        let e = self.transport.cargo.rider(id)?;
        (e.admission != Admission::Depot).then_some(&e.unit)
    }

    pub(super) fn passenger_count(&self, carrier: u32) -> u32 {
        u32::try_from(self.passengers_of(carrier).count()).unwrap_or(u32::MAX)
    }

    /// Production's roster/passenger upper bound excludes depot workers.
    /// Full ID reservation checks use `can_append_unit_id` or `is_carried`.
    pub(super) fn max_roster_or_passenger_id(&self) -> u32 {
        self.units
            .last()
            .map_or(0, |u| u.id)
            .max(self.transport.cargo.max_passenger_id().unwrap_or(0))
    }

    pub fn vehicle_between_walls(&self, unit: u32) -> bool {
        if !self.has_berth_tracks() {
            return false;
        }
        self.index_of(unit)
            .and_then(|i| self.agents[i].quarters.as_ref())
            .is_some_and(|q| {
                !q.bunker
                    && (q.raising_with.is_some()
                        || q.berth_partner.is_some()
                        || self.leaving_berth(unit).is_some())
            })
    }

    pub fn bunker_vehicle(&self, carrier: u32) -> Option<BerthPose> {
        let q = self.agents[self.index_of(carrier)?].quarters.as_ref()?;
        self.bunker_pose(carrier, q.berth_partner?)
    }

    /// Draw the hull between the two walls even before admission commits.
    pub fn bunker_wall_pose(&self, carrier: u32) -> Option<BerthPose> {
        let q = self.agents[self.index_of(carrier)?].quarters.as_ref()?;
        self.bunker_pose(carrier, q.berth_partner.or(q.raising_with)?)
    }

    fn bunker_pose(&self, carrier: u32, id: u32) -> Option<BerthPose> {
        let ui = self.index_of(id)?;
        let q = self.agents[ui].quarters.as_ref()?;
        if q.bunker || self.units[ui].hp <= 0 || q.berth_partner.or(q.raising_with) != Some(carrier)
        {
            return None;
        }
        self.berth_hull(id)
    }

    pub(super) fn berth_hull(&self, id: u32) -> Option<BerthPose> {
        let ui = self.index_of(id)?;
        Some(BerthPose {
            vehicle: id,
            hull: self.body_yaw32(id).unwrap_or(super::turret::YAW_CIRCLE / 2),
            mount: self.agents[ui].turret.map(|t| (t.yaw32, t.model)),
        })
    }

    /// Number of units currently carried in limbo.
    pub fn carried_count(&self) -> usize {
        self.transport.cargo.len()
    }

    /// Whether `id` is stored in transport cargo (not on the active roster).
    pub fn is_carried(&self, id: u32) -> bool {
        self.transport.cargo.slot(id).is_some()
    }

    /// Roster rows are sorted. Detached cargo and stored workers keep their ids.
    pub(super) fn can_append_unit_id(&self, id: u32) -> bool {
        self.units.last().is_none_or(|tail| tail.id < id)
            && self.transport.cargo.max_id().is_none_or(|max| max < id)
    }

    /// Living limbo passenger still aboard `carrier` (hospital / prune gate).
    pub(super) fn carrier_holds(&self, carrier: u32, passenger: u32) -> bool {
        self.transport
            .cargo
            .rider(passenger)
            .is_some_and(|e| e.carrier_id == carrier && e.unit.hp > 0)
    }

    /// One cargo pass: append `(carrier_id, passenger_id)` for dock-repairable riders
    /// (non-infantry, non-fly). Callers filter by pad — avoids re-scanning cargo per dock.
    pub(super) fn append_dock_repair_cargo(&self, out: &mut Vec<(u32, u32)>) {
        for e in self.transport.cargo.iter() {
            if e.unit.hp <= 0 || e.unit.kind == KIND_INFANTRY {
                continue;
            }
            if e.agent.mobility == MOBILITY_FLY {
                continue;
            }
            out.push((e.carrier_id, e.unit.id));
        }
    }

    /// Limbo repair snapshot (side / hp / max / purchase) for a carried unit.
    pub(super) fn cargo_repair_view(&self, id: u32) -> Option<CargoRepairView> {
        let e = self.transport.cargo.rider(id)?;
        Some(CargoRepairView {
            side: e.unit.side,
            hp: e.unit.hp,
            max_hp: cargo_entry_max_hp(e),
            purchase: e.ability.purchase,
        })
    }

    /// Heal a limbo passenger by `amount` (capped at cargo max HP). Roster units use
    /// [`Battle::heal_hitpoints`].
    pub(super) fn heal_carried(&mut self, id: u32, amount: i32) -> bool {
        if amount <= 0 {
            return false;
        }
        let Some(e) = self.transport.cargo.rider_mut(id) else {
            return false;
        };
        if e.unit.hp <= 0 {
            return false;
        }
        let max = cargo_entry_max_hp(e);
        let before = e.unit.hp;
        if before >= max {
            return false;
        }
        let next = before.saturating_add(amount).min(max);
        if next == before {
            return false;
        }
        e.unit.hp = next;
        true
    }

    /// Apply one treatment step and report whether the patient can leave.
    pub(super) fn treat_carried_patient(&mut self, id: u32, amount: u16) -> bool {
        let Some(e) = self.transport.cargo.rider_mut(id) else {
            return false;
        };
        if e.unit.hp <= 0 {
            return false;
        }
        let max = cargo_entry_max_hp(e);
        e.unit.hp = e.unit.hp.saturating_add(i32::from(amount.max(1))).min(max);
        e.unit.hp == max
    }

    /// Skirmish eliminate helper: living limbo passengers still on `side` become neutral.
    /// Other riders are left unchanged. Does not widen campaign [`Self::scenario_cargo`] sides.
    pub(super) fn skirmish_neutralize_cargo(&mut self, side: u8) {
        if self.transport.cargo.is_empty() {
            return;
        }
        for e in self.transport.cargo.iter_mut() {
            if e.unit.hp > 0 && e.unit.side == side {
                e.unit.side = SIDE_NEUTRAL;
            }
        }
    }

    pub(super) fn transfer_living_passengers(&mut self, from: u8, to: u8) {
        for e in self.transport.cargo.iter_mut() {
            if e.admission != Admission::Depot && e.unit.hp > 0 && e.unit.side == from {
                e.unit.side = to;
            }
        }
    }

    /// Update living limbo passengers listed in `ids`.
    /// `Some(side)` reassigns ownership; `None` removes them from cargo (no map restore).
    /// Returns sorted unique hit ids. Invalid transfer sides and empty cargo are no-ops.
    pub(super) fn scenario_cargo(&mut self, ids: &[u32], side: Option<u8>) -> Vec<u32> {
        if self.transport.cargo.is_empty() || ids.is_empty() {
            return Vec::new();
        }
        if let Some(s) = side
            && !matches!(s, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY)
        {
            return Vec::new();
        }
        let mut hit = Vec::new();
        for &id in ids {
            if let Some(entry) = self.transport.cargo.rider_mut(id)
                && entry.unit.hp > 0
            {
                if let Some(side) = side {
                    entry.unit.side = side;
                }
                hit.push(id);
            }
        }
        hit.sort_unstable();
        hit.dedup();
        if side.is_none() {
            match hit.as_slice() {
                [] => {}
                [id] => {
                    let slot = self.transport.cargo.slot(*id).expect("listed rider");
                    let carrier = self.transport.cargo.remove(slot).carrier_id;
                    self.refresh_gunner(carrier);
                }
                ids => {
                    for carrier in self.transport.cargo.discard(ids) {
                        self.refresh_gunner(carrier);
                    }
                }
            }
        }
        hit
    }

    fn board_reservation_valid(&self, i: usize, ui: usize, ti: usize) -> bool {
        let p = self.transport.pending[i];
        let host = self.units[ti];
        let rider = self.units[ui];
        let allowed = if p.player {
            self.player_controls_at(ui) && self.mutual_order_partners(ui, ti)
        } else {
            host.side == rider.side
        };
        if host.hp <= 0
            || host.kind != KIND_TANK
            || !allowed
            || self.engaged_in_control(rider.id)
            || p.size == 0
            || p.size > p.size_limit
        {
            return false;
        }
        if p.player
            && ((host.x, host.y) != (p.origin_x, p.origin_y) || !self.transport_carrier_idle(ti))
        {
            return false;
        }
        let others = self.transport_occupied_size_excluding_pending(p.carrier_id, i);
        if others.saturating_add(u32::from(p.size)) > u32::from(p.capacity) {
            return false;
        }
        // A waiting rider may have reserved the host cell already. A script
        // can also follow a carrier that left the prior destination.
        match self.agents[ui].order {
            Order::Idle => {
                (host.x, host.y) != (p.follow_x, p.follow_y)
                    || chebyshev(rider.x, rider.y, host.x, host.y) <= 1
            }
            Order::Move { .. } => true,
            _ => false,
        }
    }

    pub(super) fn pending_board_visit(&self, ui: usize) -> Option<bool> {
        let id = self.units[ui].id;
        let i = self
            .transport
            .pending
            .iter()
            .position(|p| p.passenger_id == id)?;
        let carrier = self.transport.pending[i].carrier_id;
        Some(
            self.index_of(carrier)
                .is_some_and(|ti| self.board_reservation_valid(i, ui, ti)),
        )
    }

    /// Only the final stride of a scripted walk onto a stationary carrier
    /// can remove a passenger from the active visit list.
    pub(super) fn has_boarding_contact(&self) -> bool {
        self.transport.pending.iter().any(|p| {
            !p.player
                && self.index_of(p.passenger_id).is_some_and(|ui| {
                    self.agents[ui].move_cooldown == 1
                        && self.index_of(p.carrier_id).is_some_and(|ti| {
                            (self.units[ui].x, self.units[ui].y)
                                == (self.units[ti].x, self.units[ti].y)
                        })
                })
        })
    }

    pub(super) fn finish_boarding_contact(&mut self, ui: usize) -> bool {
        let Some(i) = self
            .transport
            .pending
            .iter()
            .position(|p| !p.player && p.passenger_id == self.units[ui].id)
        else {
            return false;
        };
        let pending = self.transport.pending[i];
        let Some(ti) = self.index_of(pending.carrier_id) else {
            return false;
        };
        if self.agents[ui].move_cooldown != 0
            || !self.transport_carrier_idle(ti)
            || (self.units[ui].x, self.units[ui].y) != (self.units[ti].x, self.units[ti].y)
            || !self.walk_onto_carrier(ui, ti)
            || !self.board_reservation_valid(i, ui, ti)
            || self.transport.pending[..i]
                .iter()
                .any(|p| p.carrier_id == pending.carrier_id)
            || !self.visit_ingress(ui)
        {
            return false;
        }
        self.transport.pending.remove(i);
        self.embark_at(ui, pending.size, pending.carrier_id, true);
        true
    }

    /// Advance pending boarders, dropping invalid or ended approaches.
    /// Player reservations revoke when the host leaves idle or its origin cell.
    /// Script reservations keep following a moving host. Also checks dying-carrier escape
    /// (before [`Battle::cull_dead`] removes the hull). O(1) when idle.
    pub(super) fn tick_boarding(&mut self) {
        let dying = self
            .transport
            .cargo
            .refresh_positions(&self.units, &self.agents);
        self.release_carriers(dying, &[]);
        self.tick_landed_unloads();
        if self.transport.pending.is_empty() {
            return;
        }
        let mut i = 0;
        while i < self.transport.pending.len() {
            let pending = self.transport.pending[i];
            let Some(ti) = self.index_of(pending.carrier_id) else {
                self.release_pending_at(i);
                continue;
            };
            if self.units[ti].hp <= 0 || self.units[ti].kind != KIND_TANK {
                self.release_pending_at(i);
                continue;
            }
            let Some(ui) = self.index_of(pending.passenger_id) else {
                self.transport.pending.remove(i);
                continue;
            };
            if self.units[ui].hp <= 0 {
                self.transport.pending.remove(i);
                continue;
            }
            if !self.board_reservation_valid(i, ui, ti) {
                self.release_pending_at(i);
                continue;
            }
            let cx = self.units[ti].x;
            let cy = self.units[ti].y;
            let dist = chebyshev(self.units[ui].x, self.units[ui].y, cx, cy);
            let moved = (cx, cy) != (pending.follow_x, pending.follow_y);
            // FIFO: only the first pending for this carrier may embark.
            let first_for_carrier = !self.transport.pending[..i]
                .iter()
                .any(|p| p.carrier_id == pending.carrier_id);
            let walking = self.walk_onto_carrier(ui, ti);
            if dist <= 1
                && first_for_carrier
                && (!walking || (dist == 0 && self.agents[ui].move_cooldown == 0))
            {
                self.transport.pending.remove(i);
                // Real arrival embark — campaign Enter once per rider.
                self.embark_at(ui, pending.size, pending.carrier_id, true);
                continue;
            }
            // Let a mover finish its local detour. Only an actual carrier
            // displacement invalidates the movement system's destination.
            if moved || (walking && dist == 1) {
                self.ensure_board_move(ui, cx, cy);
                self.transport.pending[i].follow_x = cx;
                self.transport.pending[i].follow_y = cy;
            }
            i += 1;
        }
    }

    /// After [`Battle::cull_dead`]: escape or liquidate cargo whose carrier is gone,
    /// then scrub pending tied to missing units. O(cargo + pending), not a map scan.
    ///
    /// Uses last-known carrier cell (refreshed each boarding tick). Air / blocked
    /// landings still inherit the carrier's campaign loss (`Destroyed` / `Deleted`).
    pub(super) fn cull_passengers(&mut self) {
        self.cull_passengers_without_escape(&[]);
    }

    /// Direct destruction and deletion suppress escape on the listed carriers,
    /// except for the garrison of a building. An unsourced blast can still
    /// leave survivors in another transport.
    pub(super) fn cull_passengers_without_escape(&mut self, forced: &[u32]) {
        if self.transport.cargo.is_empty() && self.transport.pending.is_empty() {
            return;
        }
        let missing = self.transport.cargo.missing_hosts(&self.units);
        if !missing.is_empty() {
            self.release_carriers(missing, forced);
            // Any leftover (cap / still missing) dies with the vehicle.
            let mut c = 0;
            while c < self.transport.cargo.len() {
                let carrier = self.transport.cargo[c].carrier_id;
                let alive = self
                    .index_of(carrier)
                    .is_some_and(|ti| self.units[ti].hp > 0);
                if alive {
                    c += 1;
                } else {
                    let entry = self.transport.cargo.remove(c);
                    if entry.unit.hp > 0 {
                        self.record_passenger_carrier_loss(entry.unit.id, carrier);
                    }
                }
            }
        }
        // A gunner binding travels with its carrier, including inside cargo.
        let mut oi = 0usize;
        while oi < self.transport.open_topped.len() {
            let id = self.transport.open_topped[oi];
            let ok = self.index_of(id).is_some_and(|ti| {
                self.units[ti].hp > 0
                    && (self.units[ti].kind == KIND_TANK
                        || self.agents[ti].quarters.as_ref().is_some_and(|q| q.bunker))
            });
            if ok {
                oi = oi.saturating_add(1);
            } else {
                self.transport.open_topped.remove(oi);
            }
        }
        // Pending against dead / missing parties.
        let mut p = 0;
        while p < self.transport.pending.len() {
            let pend = self.transport.pending[p];
            let carrier_ok = self
                .index_of(pend.carrier_id)
                .is_some_and(|ti| self.units[ti].hp > 0 && self.units[ti].kind == KIND_TANK);
            let passenger_ok = self
                .index_of(pend.passenger_id)
                .is_some_and(|ui| self.units[ui].hp > 0);
            if carrier_ok && passenger_ok {
                p += 1;
            } else if passenger_ok {
                // Carrier gone: free capacity and stop only the board-follow Move.
                self.release_pending_at(p);
            } else {
                self.transport.pending.remove(p);
            }
        }
    }

    /// Resolve simultaneous losses in original boarding order. Earlier
    /// escapes can occupy a cell needed by a later carrier.
    fn release_carriers(&mut self, mut losses: Vec<cargo::Loss>, forced: &[u32]) {
        losses.sort_unstable_by_key(|loss| loss.first_slot);
        for loss in losses {
            let (x, y, mobility) = loss.cell;
            self.release_dying_cargo(
                loss.carrier,
                x,
                y,
                mobility,
                forced.binary_search(&loss.carrier).is_ok(),
            );
        }
    }

    fn release_dying_cargo(&mut self, carrier: u32, cx: i32, cy: i32, mobility: u8, forced: bool) {
        let mut kill_all = mobility == MOBILITY_FLY
            || self
                .index_of(carrier)
                .is_some_and(|i| self.explodes_on_loss(i));
        if !kill_all
            && let Some((w, h)) = self
                .transport
                .cargo
                .first(carrier)
                .and_then(|entry| entry.shelter_size)
        {
            self.walk_out_garrison(carrier, (cx, cy, w, h), true);
            // A destroyed shelter cannot retry or eject through its rubble.
            kill_all = true;
        }
        // A garrison walks out above. Nobody else leaves a carrier that a script
        // has destroyed, or a building that an explosive charge has destroyed.
        kill_all |= forced || self.demolitions.iter().any(|d| d.target == carrier);
        self.ensure_occupancy();
        while let Some(ci) = self.transport.cargo.last_slot(carrier) {
            let entry = self.transport.cargo.remove(ci);
            let pid = entry.unit.id;
            if entry.unit.hp <= 0 {
                continue;
            }
            if kill_all || entry.admission == Admission::Depot {
                self.record_passenger_carrier_loss(pid, carrier);

                continue;
            }
            let mode = entry.agent.mobility;
            let land = self
                .exit_cell_for_dying(cx, cy, mode)
                .or_else(|| self.first_free_adjacent_open_for(cx, cy, mode));
            if let Some((x, y)) = land {
                self.restore_passenger(entry.unit, entry.agent, entry.ability, x, y);

                continue;
            }
            self.record_passenger_carrier_loss(pid, carrier);
        }
        self.transport.open_topped.retain(|&id| id != carrier);
    }

    /// Prefer the carrier's own cell when free for `mode` (baseline unlimbo on tile).
    fn exit_cell_for_dying(&self, x: i32, y: i32, mode: u8) -> Option<(i32, i32)> {
        if !self.terrain_passable(x, y, mode) {
            return None;
        }
        let i = self.cell_index(x, y)?;
        if self.exit_layer_free(i, mode) {
            Some((x, y))
        } else {
            None
        }
    }

    /// Inherit the carrier's campaign loss for a discarded limbo passenger.
    /// Last matching event wins when both kinds somehow appear.
    fn record_passenger_carrier_loss(&mut self, passenger: u32, carrier: u32) {
        let mut destroyed: Option<u32> = None;
        let mut deleted = false;
        for event in self.campaign_events() {
            match *event {
                super::CampaignEvent::Destroyed { id, attacker } if id == carrier => {
                    destroyed = Some(attacker);
                    deleted = false;
                }
                super::CampaignEvent::Deleted { id } if id == carrier => {
                    deleted = true;
                    destroyed = None;
                }
                _ => {}
            }
        }
        if let Some(attacker) = destroyed {
            self.record_campaign_event(super::CampaignEvent::Destroyed {
                id: passenger,
                attacker,
            });
        } else if deleted {
            self.record_campaign_event(super::CampaignEvent::Deleted { id: passenger });
        }
    }

    pub(super) fn boarding_destination(&self, id: u32) -> Option<u32> {
        self.transport
            .pending
            .iter()
            .find(|p| p.player && p.passenger_id == id)
            .map(|p| p.carrier_id)
    }

    /// A live player reservation stays valid even when it occupies the final seat.
    pub fn boarding_into(&self, id: u32, target: u32) -> bool {
        if self.winner.is_some() || self.boarding_destination(id) != Some(target) {
            return false;
        }
        self.index_of(id).is_some_and(|ui| {
            self.player_controls_at(ui) && self.pending_board_visit(ui) == Some(true)
        })
    }

    pub(super) fn transport_pending_passenger(&self, id: u32) -> bool {
        self.transport.pending.iter().any(|p| p.passenger_id == id)
    }

    /// Host is idle for player boarding: not pathing and not mid-stride.
    fn transport_carrier_idle(&self, ti: usize) -> bool {
        if self.agents[ti].move_cooldown > 0 || self.agents[ti].motion.bridge_fall != 0 {
            return false;
        }
        !matches!(self.agents[ti].order, Order::Move { .. })
    }

    /// Shared passenger gates for player batch board and scenario single board.
    fn board_passenger_ok(
        &self,
        issuer: TransportOrder,
        id: u32,
        size: u8,
        target: u32,
        size_limit: u8,
    ) -> bool {
        if id == target {
            return false;
        }
        if size == 0 || size > size_limit {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let u = self.units[ui];
        // Boarding a friendly vehicle never transfers control of a passenger.
        let permitted = match issuer {
            TransportOrder::Player => {
                self.player_controls_at(ui)
                    && self
                        .index_of(target)
                        .is_some_and(|ti| self.mutual_order_partners(ui, ti))
            }
            TransportOrder::Script(side) => u.side == side,
        };
        if !permitted || !u.has_combat_position() {
            return false;
        }
        // Passengers stay restricted even for campaign air carriers.
        if u.kind == KIND_BASE
            || self.agents[ui].mobility == MOBILITY_FLY
            || self.agents[ui].motion.bridge_fall != 0
        {
            return false;
        }
        if self.bunker_vehicle_link(ui).is_some()
            || self.is_carried(id)
            || self.transport_pending_passenger(id)
        {
            return false;
        }
        if self.transport_is_active_carrier(id) {
            return false;
        }
        if self.engaged_in_control(id) {
            return false;
        }
        true
    }

    /// A walking passenger must reach the carrier, whoever issued Enter.
    /// Aircraft and ships beyond an unwalkable shoreline transfer at the edge.
    fn walk_onto_carrier(&self, ui: usize, ti: usize) -> bool {
        let carrier = self.units[ti];
        self.agents[ti].mobility != MOBILITY_FLY
            && self.is_walking_infantry(ui)
            && self
                .move_surface(
                    carrier.x,
                    carrier.y,
                    self.agents[ui].mobility,
                    Some(self.units[ui].id),
                )
                .is_some_and(|(_, deck)| deck == self.unit_on_bridge(carrier.id))
    }

    /// Route to the near side of an occupied host, then admit one reserved
    /// rider at a time. Other movers still see a solid vehicle in the cell.
    pub(super) fn boarding_step(&self, ui: usize, goal: (i32, i32)) -> Option<BoardingStep> {
        if self.transport.pending.is_empty() || !self.is_walking_infantry(ui) {
            return None;
        }
        let u = self.units[ui];
        let index = self
            .transport
            .pending
            .iter()
            .position(|p| p.passenger_id == u.id && (p.follow_x, p.follow_y) == goal)?;
        let target = self.transport.pending[index].carrier_id;
        let ti = self.index_of(target)?;
        let host = self.units[ti];
        if host.hp <= 0 || (host.x, host.y) != goal {
            return Some(BoardingStep::Wait);
        }
        if !self.walk_onto_carrier(ui, ti) {
            return None;
        }
        let distance = chebyshev(u.x, u.y, host.x, host.y);
        if distance > 1 {
            let x = host.x + (u.x - host.x).signum() * i32::from((u.x - host.x).abs() == distance);
            let y = host.y + (u.y - host.y).signum() * i32::from((u.y - host.y).abs() == distance);
            return Some(BoardingStep::Approach(x, y));
        }
        // Scripted passengers can start their last strides in succession
        // once the riders ahead have claimed spots on the host. The normal
        // spot allocator and FIFO admission still govern entry. Player
        // reservations wait for a clear entrance.
        let player = self.transport.pending[index].player;
        if !self.transport_carrier_idle(ti)
            || self.transport.pending[..index].iter().any(|p| {
                p.carrier_id == target
                    && (player
                        || p.player
                        || self
                            .index_of(p.passenger_id)
                            .is_none_or(|i| (self.units[i].x, self.units[i].y) != goal))
            })
        {
            return Some(BoardingStep::Wait);
        }
        let deck = self.unit_on_bridge(target);
        let cell = self.cell_index(host.x, host.y)?;
        if self.deck_mark(cell, deck && self.high_deck_at(cell)) != ti as u32 + 1 {
            return Some(BoardingStep::Wait);
        }
        Some(BoardingStep::Enter { deck })
    }

    /// Queue a walking passenger through the arrival stride. Caller already validated.
    /// `player` marks reservations that revoke on host motion / cell change.
    fn commit_board_one(
        &mut self,
        ui: usize,
        size: u8,
        target: u32,
        (capacity, size_limit): (u8, u8),
        (cx, cy): (i32, i32),
        player: bool,
    ) {
        // Legal board undeploys first so cargo never stores a braced stance.
        self.leave_stance(ui);
        let id = self.units[ui].id;
        let dist = chebyshev(self.units[ui].x, self.units[ui].y, cx, cy);
        let walking = self
            .index_of(target)
            .is_some_and(|ti| self.walk_onto_carrier(ui, ti));
        if dist <= 1 && !walking {
            // Adjacent board is a real embark (not Full preload).
            self.embark_at(ui, size, target, true);
        } else {
            self.transport.pending.push(PendingBoard {
                passenger_id: id,
                size,
                carrier_id: target,
                capacity,
                size_limit,
                player,
                origin_x: cx,
                origin_y: cy,
                follow_x: cx,
                follow_y: cy,
            });
            self.ensure_board_move(ui, cx, cy);
            if walking {
                self.begin_ingress(ui);
            }
        }
    }

    fn transport_is_active_carrier(&self, id: u32) -> bool {
        self.transport.cargo.last_slot(id).is_some()
            || self.transport.pending.iter().any(|p| p.carrier_id == id)
    }

    pub(super) fn transport_occupied_size(&self, carrier: u32) -> u32 {
        let mut total = self.transport.cargo.occupied_size(carrier);
        for p in &self.transport.pending {
            if p.carrier_id == carrier {
                total = total.saturating_add(u32::from(p.size));
            }
        }
        total
    }

    fn transport_occupied_size_excluding_pending(&self, carrier: u32, skip: usize) -> u32 {
        let mut total = self.transport.cargo.occupied_size(carrier);
        for (i, p) in self.transport.pending.iter().enumerate() {
            if i == skip {
                continue;
            }
            if p.carrier_id == carrier {
                total = total.saturating_add(u32::from(p.size));
            }
        }
        total
    }

    fn ensure_board_move(&mut self, ui: usize, cx: i32, cy: i32) {
        match self.agents[ui].order {
            Order::Move { x, y } if x == cx && y == cy => {}
            _ => {
                self.agents[ui].order = Order::Move { x: cx, y: cy };
                self.agents[ui].retaliate = false;
                self.agents[ui].maneuver = Maneuver::None;
            }
        }
    }

    /// A temporary change of commander cancels incomplete boarding and
    /// stale firing orders. Existing passengers keep their owner and reload.
    pub(super) fn clear_carrier_orders(&mut self, id: u32) {
        for i in (0..self.transport.pending.len()).rev() {
            let p = self.transport.pending[i];
            if p.carrier_id == id || p.passenger_id == id {
                self.release_pending_at(i);
            }
        }
        self.transport.cargo.visit_reverse_mut(id, |entry| {
            if entry.admission != Admission::Depot {
                entry.agent.order = Order::Idle;
                entry.agent.retaliate = false;
                entry.agent.scan.visit = self.tick;
            }
        });
    }

    /// Free a reservation seat; stop only the follow Move started for that seat.
    fn release_pending_at(&mut self, index: usize) {
        let pending = self.transport.pending.remove(index);
        if let Some(ui) = self.index_of(pending.passenger_id) {
            self.agents[ui].ingress_visit = 0;
            self.clear_board_follow(ui, pending.follow_x, pending.follow_y);
            if self.is_walking_infantry(ui)
                && let Some(ti) = self.index_of(pending.carrier_id)
                && self.agents[ti].mobility != MOBILITY_FLY
                && self.units[ti].hp > 0
                && (self.units[ui].x, self.units[ui].y) == (self.units[ti].x, self.units[ti].y)
            {
                self.abort_boarding_step(ui);
            }
        }
    }

    /// A stop or replacement order during the final stride must release
    /// the occupied host without erasing its mark or covering another unit.
    fn abort_boarding_step(&mut self, ui: usize) {
        let u = self.units[ui];
        let motion = &self.agents[ui].motion;
        let mode = self.agents[ui].mobility;
        let (x, y) = (i32::from(motion.from_x), i32::from(motion.from_y));
        let previous = self
            .move_surface(x, y, mode, Some(u.id))
            .and_then(|(cell, deck)| {
                (self.deck_mark(cell, deck && self.high_deck_at(cell)) == 0).then_some((x, y, deck))
            });
        let Some((x, y, deck)) = previous.or_else(|| {
            self.first_free_adjacent_open_for(u.x, u.y, mode)
                .map(|(x, y)| (x, y, false))
        }) else {
            return;
        };
        self.invalidate_targeting_index();
        self.infantry_release_at(u.id, u.x, u.y);
        self.units[ui].x = x;
        self.units[ui].y = y;
        self.write_bridge_flag(ui, deck);
        let agent = &mut self.agents[ui];
        agent.move_cooldown = 0;
        agent.motion.stride = 0;
        agent.motion.walk = Some(Default::default());
        agent.motion.walk_arrival = 0;
        self.occ_dirty = true;
        self.ensure_occupancy();
    }

    /// Clear the board-follow Move only; leave later player orders untouched.
    fn clear_board_follow(&mut self, ui: usize, follow_x: i32, follow_y: i32) {
        match self.agents[ui].order {
            Order::Move { x, y } if x == follow_x && y == follow_y => {
                self.agents[ui].order = Order::Idle;
                self.agents[ui].retaliate = false;
                self.clear_maneuver(ui);
            }
            _ => {}
        }
    }

    /// First free Chebyshev-adjacent cell (8-neighborhood). Does not spiral
    /// across blocked terrain to distant openings.
    ///
    /// Same-layer emptiness only (baseline EvacuateTransportTask / findObstacles):
    /// ground riders may land under an air occupant, but must not soft-stack onto
    /// another ground infantry cell — that would empty a fully ring-blocked hold.
    fn first_free_adjacent_open_for(&self, x: i32, y: i32, mode: u8) -> Option<(i32, i32)> {
        for dy in -1..=1 {
            for dx in -1..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let cx = x.saturating_add(dx);
                let cy = y.saturating_add(dy);
                if !self.terrain_passable(cx, cy, mode) {
                    continue;
                }
                let i = self.cell_index(cx, cy)?;
                if self.exit_layer_free(i, mode) {
                    return Some((cx, cy));
                }
            }
        }
        None
    }

    /// Whether `cell` is free on `mode`'s occupancy layer.
    ///
    /// A non-zero mark that points at a unit on the *other* layer (stale
    /// ground mark after an air lift, or the reverse) does not block exit —
    /// dual-layer stacks must still accept a ground unload under a flyer.
    fn exit_layer_free(&self, cell: usize, mode: u8) -> bool {
        let mark = self.layer_mark(cell, mode);
        if mark == 0 {
            return true;
        }
        let ui = (mark as usize).saturating_sub(1);
        if ui >= self.units.len() || self.units[ui].hp <= 0 {
            return true;
        }
        let hold_air = self.agents[ui].mobility == MOBILITY_FLY;
        let want_air = mode == MOBILITY_FLY;
        // Cross-layer stale mark: treat as free for the requested mode.
        hold_air != want_air
    }

    /// Pull unit `ui` into cargo for `carrier_id`. Incremental occupancy update
    /// (clear + remap) avoids a full-map rebuild; clears stale orders.
    /// Takes ownership via `remove` (Agent is not `Copy`).
    /// Ability row leaves the dense table with the rider so id alignment survives.
    ///
    /// Only a real boarding order notifies the host and raises EnteredBy.
    pub(super) fn embark_at(&mut self, ui: usize, size: u8, carrier_id: u32, boarded: bool) {
        let admission = if boarded {
            Admission::Boarded
        } else {
            Admission::Preloaded
        };
        self.admit_cargo(ui, size, carrier_id, admission);
    }

    fn admit_cargo(&mut self, ui: usize, size: u8, carrier_id: u32, admission: Admission) {
        let actor = self.units[ui].id;
        self.temporal_release_attacker(actor);
        self.leave_stance(ui);
        self.ensure_occupancy();
        // Board: release sub-cell before vacating so a same-cell stayer is not covered.
        if self.units[ui].kind == KIND_INFANTRY {
            let (x, y) = (self.units[ui].x, self.units[ui].y);
            self.infantry_release_at(actor, x, y);
        }
        // Clear then remap later indices before remove so occ marks stay coherent.
        self.occ_clear_unit_cells(ui);
        let n = self.units.len();
        if ui + 1 < n {
            for mark in self.occ_covered.values_mut() {
                if (*mark as usize) > ui + 1 && (*mark as usize) <= n {
                    *mark -= 1;
                }
            }
            for i in (ui + 1)..n {
                self.occ_remap_surface(i, i as u32 + 1, i as u32);
            }
        }
        // Pad ability rows before ordered remove so take_row hits the same index as units.
        self.abilities.ensure_len(self.units.len());
        self.invalidate_targeting_index();
        self.side_rows.invalidate();
        let mut unit = self.units.remove(ui);
        let mut agent = self.agents.remove(ui);
        let ability = self.abilities.take_row(ui);
        agent.order = Order::Idle;
        agent.retaliate = false;
        agent.maneuver = Maneuver::None;
        agent.engineer_target = None;
        agent.garrison_target = None;
        agent.facility_ingress = None;
        agent.ingress_visit = 0;
        agent.scan.ordered();
        agent.scan.visit = self.tick;
        agent.sighting = Default::default();
        // Preserve id / hp / kind / spec / mobility inside limbo.
        unit.hp = unit.hp.max(1);
        let host = self.index_of(carrier_id);
        let (lx, ly, lm) = host
            .map(|ti| (self.units[ti].x, self.units[ti].y, self.agents[ti].mobility))
            .unwrap_or((unit.x, unit.y, MOBILITY_FLY));
        let shelter_size = host
            .filter(|&i| self.is_shelter_unit(i))
            .map(|_| self.structure_size(carrier_id).unwrap_or((1, 1)));
        self.transport.cargo.push(CargoEntry {
            carrier_id,
            admission,
            size,
            unit,
            agent,
            ability,
            port: [0; 3],
            last_x: lx,
            last_y: ly,
            last_mobility: lm,
            shelter_size,
        });
        self.clear_stale_attack_orders();
        if admission == Admission::Boarded {
            self.record_campaign_event(super::CampaignEvent::Enter {
                target: carrier_id,
                actor,
            });
            self.note_absorber_transfer(carrier_id, Some((unit.x, unit.y)));
        }
        self.refresh_gunner(carrier_id);
    }

    /// Restore one limbo passenger of `carrier` onto a caller-validated empty cell.
    /// LIFO (last boarded first), matching vehicle unload / building evacuate.
    pub(super) fn exit_passenger(&mut self, carrier: u32, x: i32, y: i32) -> bool {
        self.exit_passenger_at(carrier, x, y, None)
    }

    /// Consumed passengers must leave cargo before carrier-loss evacuation.
    /// Boarding prevents loaded transports from boarding another transport.
    pub(super) fn recycle_cargo(&mut self, carrier: u32) -> u32 {
        let mut sum = 0u32;
        while let Some(i) = self.transport.cargo.last_passenger(carrier) {
            let e = self.transport.cargo.remove(i);
            if e.unit.hp <= 0 {
                continue;
            }
            sum =
                sum.saturating_add(self.recycling_value(e.unit.side, &e.agent, e.ability.type_key));
            self.record_campaign_event(super::CampaignEvent::Consumed { id: e.unit.id });
        }
        sum
    }

    pub(super) fn cargo_head(&self, carrier: u32) -> Option<Unit> {
        self.next_passenger(carrier).map(|(unit, _)| unit)
    }

    pub(super) fn next_passenger(&self, carrier: u32) -> Option<(Unit, &Agent)> {
        let cargo = &self.transport.cargo;
        let entry = &cargo[cargo.last_passenger(carrier)?];
        Some((entry.unit, &entry.agent))
    }

    pub(super) fn exit_passenger_at(
        &mut self,
        carrier: u32,
        x: i32,
        y: i32,
        sub: Option<u8>,
    ) -> bool {
        let Some(ci) = self.transport.cargo.last_slot(carrier) else {
            return false;
        };
        let entry = self.transport.cargo.remove(ci);
        self.restore_passenger_at(entry.unit, entry.agent, entry.ability, x, y, sub);
        if let Some(i) = self.index_of(carrier).filter(|&i| self.is_shelter_unit(i)) {
            self.remove_firing_seat(i);
        } else {
            self.refresh_gunner(carrier);
        }
        true
    }

    pub fn configure_shelter_secondary(
        &mut self,
        type_key: u16,
        weapon: WeaponSpec,
        gun: Ballistics,
    ) {
        self.transport
            .shelter_secondary
            .entry(type_key)
            .or_insert((weapon, gun));
    }

    pub fn configure_elite_occupant(&mut self, type_key: u16, weapon: WeaponSpec, gun: Ballistics) {
        self.transport
            .elite_occupants
            .entry(type_key)
            .or_insert((weapon, gun));
    }

    /// Physical seats stay in boarding order, even as the firing index advances.
    pub(super) fn occupant_weapon(
        &self,
        building: usize,
        port: u8,
    ) -> Option<(u8, WeaponSpec, Ballistics)> {
        let carrier = self.units[building].id;
        let house = self.agents[building].quarters.as_deref()?;
        // A building-owned pair follows the first soldier's house. The
        // rotating seat still supplies the muzzle, regardless of rank.
        let paired = house.building_reports;
        let slot = self
            .transport
            .firing_occupant(carrier, if paired { 0 } else { port })?;
        let entry = &self.transport.cargo[slot];
        let (index, weapon, mut gun) = if paired {
            let faction = self
                .owner_faction(entry.unit.side, &entry.agent)
                .unwrap_or(entry.ability.disguise.house_side);
            if faction == 1
                && let Some(&(weapon, gun)) = self
                    .transport
                    .shelter_secondary
                    .get(&self.abilities.rows[building].type_key)
            {
                (1, weapon, gun)
            } else {
                (0, house.weapon?, house.ballistics)
            }
        } else if entry.ability.veteran.level == super::VeteranLevel::Elite
            && let Some(&(weapon, gun)) =
                self.transport.elite_occupants.get(&entry.ability.type_key)
        {
            (0, weapon, gun)
        } else {
            let crew = entry.agent.quarters.as_deref()?;
            (0, crew.weapon?, crew.ballistics)
        };
        let [x, y, _] = self
            .abilities
            .rows
            .get(building)
            .and_then(|row| self.transport.ports.get(&row.type_key))
            .and_then(|ports| ports.get(usize::from(port)))
            .copied()
            .unwrap_or_default();
        gun.mount = super::GunMount {
            building: true,
            turret_xy: [x, y],
            ..Default::default()
        };
        Some((index, weapon, gun))
    }

    fn restore_passenger(
        &mut self,
        unit: Unit,
        agent: Agent,
        ability: UnitAbility,
        x: i32,
        y: i32,
    ) {
        self.restore_passenger_at(unit, agent, ability, x, y, None);
    }

    fn restore_passenger_at(
        &mut self,
        mut unit: Unit,
        mut agent: Agent,
        ability: UnitAbility,
        x: i32,
        y: i32,
        sub: Option<u8>,
    ) {
        self.temporal_release_attacker(unit.id);
        unit.x = x;
        unit.y = y;
        if unit.hp <= 0 {
            unit.hp = 1;
        }
        agent.order = Order::Idle;
        agent.scan.ordered();
        agent.retaliate = false;
        agent.maneuver = Maneuver::None;
        let id = unit.id;
        let kind = unit.kind;
        // The graduate reappears on the armory itself. Inspect the old
        // occupancy marks before inserting a possibly lower roster id.
        let stacked = self.cell_index(x, y).is_some_and(|cell| {
            self.bare_depot(cell)
                || (kind == KIND_INFANTRY
                    && self.occ[cell]
                        .checked_sub(1)
                        .and_then(|i| self.agents.get(i as usize))
                        .and_then(|a| a.quarters.as_ref())
                        .is_some_and(|q| q.armory.is_some()))
        });
        let pos = self.units.partition_point(|u| u.id < id);
        self.units.insert(pos, unit);
        self.agents.insert(pos, agent);
        self.activate_object(pos);
        // A player's order lets the riders out between two steps.
        self.agents[pos].placed = self.tick;
        // occ_note_insert pads a default ability row; replace with the limbo-owned row
        // so veteran / purchase / auto-repair stay aligned with this id after exit.
        if stacked {
            self.occ_note_insert_stacked(pos, x, y);
        } else {
            self.occ_note_insert(pos, x, y);
        }
        if pos < self.abilities.rows.len() {
            self.abilities.rows[pos] = ability;
        }
        // Unload: claim a free sub-cell; never overwrite a stayer on the exit tile.
        if kind == KIND_INFANTRY {
            let _ = self.infantry_claim_at(id, x, y, sub);
        }
    }

    /// Run before arrivals. Each passenger spends its clock either aboard
    /// or on foot, never both in the same simulation step.
    pub(super) fn tick_cargo_cooldowns(&mut self) {
        for e in self.transport.cargo.iter_mut() {
            if e.agent.cooldown > 0 {
                e.agent.cooldown -= 1;
            }
        }
    }

    /// Full teams start with a populated hold but no gunner assignment. Cargo
    /// ports still work normally and re-binding either unit must preserve this.
    fn refresh_gunner(&mut self, carrier: u32) {
        self.refresh_ports(carrier);
        let Some(i) = self.index_of(carrier) else {
            return;
        };
        if self.units[i].hp <= 0 || self.agents[i].gunner.is_none() {
            return;
        }
        let cargo = &self.transport.cargo;
        let mode = cargo
            .slots(carrier)
            .map(|i| &cargo[i])
            .find(|e| e.unit.hp > 0 && e.admission == Admission::Boarded)
            .map_or(0, |entry| entry.agent.rider.ifv_mode);
        let elite = self
            .abilities
            .rows
            .get(i)
            .is_some_and(|row| row.veteran.is_elite());
        self.agents[i].install_gunner(mode, elite);
    }

    /// Run after resetting the combat view and before resolving the other shots.
    /// Passenger and carrier cooldowns are independent, even during a turn.
    pub(super) fn tick_open_topped(&mut self) {
        if self.transport.open_topped.is_empty()
            || self.transport.cargo.is_empty()
            || self.winner.is_some()
        {
            return;
        }
        let mut ready = core::mem::take(&mut self.transport.ready);
        ready.clear();
        let cargo = &self.transport.cargo;
        for (i, entry) in cargo.iter().enumerate() {
            if entry.unit.hp > 0
                && entry.agent.cooldown == 0
                && self
                    .transport
                    .open_topped
                    .binary_search(&entry.carrier_id)
                    .is_ok()
            {
                ready.push(i);
            }
        }
        ready.sort_unstable_by_key(|&i| (cargo[i].carrier_id, cargo[i].unit.id));
        let mut indexed = false;
        for &ci in &ready {
            // The cargo owns the weapon action, even though its carrier
            // supplies the position. A lost contact cancels the wind-up.
            let scan = &mut self.transport.cargo[ci].agent.scan;
            let prior = (
                core::mem::take(&mut scan.firing_at_id),
                core::mem::take(&mut scan.fire_at),
            );
            let entry = &self.transport.cargo[ci];
            let Some(ui) = self.index_of(entry.carrier_id) else {
                continue;
            };
            let carrier = self.units[ui];
            if carrier.hp <= 0
                || self.is_warped(carrier.id)
                || self.agents[ui].motion.bridge_fall != 0
            {
                continue;
            }
            let id = entry.unit.id;
            let assigned = match self.agents[ui].order {
                Order::Attack { target } | Order::Guard { target } => Some(target),
                _ => None,
            };
            let previous = match entry.agent.order {
                Order::Attack { target } => Some(target),
                _ => None,
            };
            let mut aim = [assigned, previous]
                .into_iter()
                .flatten()
                .find_map(|target| {
                    let vi = self.index_of(target)?;
                    self.opentop_weapon(ci, ui, vi).map(|payload| (vi, payload))
                });
            // A running beam can outlast the weapon's acquisition range. Keep
            // the aim until the tether breaks or the rider takes another shot.
            if let Some(locked) = self.temporal_target(id)
                && aim.is_none_or(|(vi, _)| self.units[vi].id == locked)
            {
                continue;
            }
            if aim.is_none() && !entry.agent.no_passive && self.tick >= entry.agent.scan.visit {
                let Some(spec) = entry.agent.spec.as_ref() else {
                    continue;
                };
                let base = entry
                    .agent
                    .rider_secondary()
                    .map_or(spec.range_256, |(w, _)| spec.range_256.max(w.range_256));
                let reach = base.max(entry.agent.target_range(base, true));
                let radius = reach.max(0).saturating_add(255) / 256;
                let radius = radius.saturating_add(if carrier.kind == KIND_BASE {
                    self.transport.bunker_range_bonus
                } else {
                    self.transport.open_range_bonus
                });
                self.transport.cargo[ci].agent.scan.visit =
                    self.tick.saturating_add(u32::from(self.targeting_delay));
                if !indexed {
                    self.prepare_targeting_index();
                    indexed = true;
                }
                aim = self.nearest_hostile_from_cell(ui, radius, |vi| {
                    let payload = self.opentop_weapon(ci, ui, vi)?;
                    let armor = usize::from(self.agents[vi].spec.map_or(0, |s| s.armor).min(10));
                    if !Self::verses_worthwhile(&payload.1.verses, armor) {
                        return None;
                    }
                    let rider = &self.transport.cargo[ci].agent;
                    // The transport bonus extends an assigned firing solution.
                    // New psychic contacts use the occupant's own guard radius.
                    if payload.0 == 0 && self.control_primary(rider) {
                        let base = rider.spec.as_ref()?.range_256;
                        let guard = match rider.guard_range_256 {
                            0 => base,
                            range => base.min(range),
                        };
                        if !self.vehicle_reach(ui, vi).allows(
                            guard,
                            payload.2.minimum_256,
                            payload.2.style == 1,
                        ) {
                            return None;
                        }
                    }
                    Some(payload)
                });
            }
            let Some((vi, (slot, weapon, gun))) = aim else {
                self.transport.cargo[ci].agent.order = Order::Idle;
                continue;
            };
            let control = slot == 0 && self.control_primary(&self.transport.cargo[ci].agent);
            let entry = &mut self.transport.cargo[ci];
            let target = self.units[vi].id;
            entry.agent.order = Order::Attack { target };
            if carrier.kind == KIND_BASE
                && let Some(turret) = &mut entry.agent.turret
            {
                let foe = self.units[vi];
                let angle = super::turret::yaw32_from_delta(foe.x - carrier.x, foe.y - carrier.y);
                turret.desired_yaw32 = angle;
                turret.yaw32 = super::turret::turn_toward(turret.yaw32, angle, turret.step32);
                if turret.yaw32 != angle && !turret.omni[usize::from(slot)] {
                    continue;
                }
            }
            if entry.unit.kind == KIND_INFANTRY
                && !entry.agent.burst.continues_at(target)
                && !Self::infantry_fireup_ready(
                    &mut entry.agent.scan,
                    self.tick,
                    target,
                    prior,
                    gun.contact_fire_up,
                )
            {
                continue;
            }
            if control {
                // Cargo firepower modifies HP damage, never control capacity.
                let payload = ShotPayload::new(slot, gun, secondary_weapon(&weapon));
                self.enqueue_rider_shot(ui, vi, ci, id, payload);
                continue;
            }
            let mut weapon = weapon;
            let multiplier = if carrier.kind == KIND_BASE {
                weapon.rof = (u32::from(weapon.rof) * 1000
                    / u32::from(self.transport.bunker_rof_1000))
                .clamp(1, u32::from(u16::MAX)) as u16;
                self.transport.bunker_damage_1000
            } else {
                self.transport.open_damage_1000
            };
            weapon.damage = mul_millipercent(weapon.damage, i32::from(multiplier));
            let payload = ShotPayload::new(slot, gun, secondary_weapon(&weapon));
            self.enqueue_rider_shot(ui, vi, ci, id, payload);
        }
        if indexed {
            self.invalidate_targeting_index();
        }
        self.transport.ready = ready;
    }

    /// The selected slot owns its armour table, minimum, AA extension and
    /// trajectory. Test these before ranking passive contacts.
    fn opentop_weapon(
        &self,
        ci: usize,
        ui: usize,
        vi: usize,
    ) -> Option<(u8, WeaponSpec, Ballistics)> {
        let target = self.units[vi];
        // Riders fire at every enemy of their carrier, and at whatever it was
        // ordered to fire at, whoever owns that.
        if target.hp <= 0
            || !(self.hostile_contact(ui, vi) || self.directed_fire(ui, vi))
            || !self.auto_target_visible(ui, vi)
        {
            return None;
        }
        let entry = &self.transport.cargo[ci];
        let spec = entry.agent.spec.as_ref()?;
        let air = self.air_target(vi);
        let armor = self.agents[vi].spec.map_or(0, |s| s.armor);
        let bonus = if self.units[ui].kind == KIND_BASE {
            self.transport.bunker_range_bonus
        } else {
            self.transport.open_range_bonus
        }
        .saturating_mul(256);
        for slot in 0..=1u8 {
            if entry.agent.rider.open_weapon >= 0 && entry.agent.rider.open_weapon != slot as i8 {
                continue;
            }
            let (w, ballistics) = match slot {
                0 if entry.agent.rider.fire_primary => {
                    (super::primary_weapon(spec), &entry.agent.ballistics[0])
                }
                1 if entry.agent.rider.fire_secondary => {
                    let (weapon, gun) = entry.agent.rider_secondary()?;
                    (super::secondary_weapon(weapon), gun)
                }
                _ => continue,
            };
            if !self.supports_payload(&entry.agent, slot, ballistics)
                || !self.payload_can_target(target.id, entry.unit.id, slot, ballistics)
            {
                continue;
            }
            if slot == 0 && self.control_primary(&entry.agent) {
                if !self.rider_can_control(
                    entry.unit.id,
                    entry.unit.side,
                    self.owner_slot(entry.unit.side, entry.agent.house),
                    &entry.agent,
                    vi,
                ) {
                    return None;
                }
            } else if !super::weapon_can_hit(w, air, armor)
                || self.bunker_bars_weapon(vi, (&entry.ability, &entry.agent), slot, w.range_256)
            {
                continue;
            }
            let mut gun = *ballistics;
            gun.mount = super::GunMount {
                flh: entry.port,
                hull_fixed: true,
                ..Default::default()
            };
            let range = entry
                .agent
                .target_range(w.range_256, air)
                .saturating_add(bonus);
            if !self
                .vehicle_reach(ui, vi)
                .allows(range, gun.minimum_256, gun.style == 1)
                || !self.has_clear_shot(ui, vi, gun)
            {
                continue;
            }
            let weapon = WeaponSpec {
                targets: w.targets,
                range_256: range,
                damage: w.damage,
                rof: w.rof,
                verses: *w.verses,
            };
            return Some((slot, weapon, gun));
        }
        None
    }
}

fn cargo_entry_max_hp(e: &CargoEntry) -> i32 {
    match e.agent.spec {
        Some(spec) => spec.max_hp.max(0),
        None => default_hp(e.unit.kind),
    }
}

impl Agent {
    /// A sentry scans with the first two numbered weapons of its type.
    /// A passenger changes the weapon used to act on a contact.
    pub(super) fn gunner_watch_range(&self) -> Option<i32> {
        let binding = self.gunner.as_ref()?;
        let (_, elite) = binding.applied?;
        binding
            .modes(elite)
            .iter()
            .take(2)
            .map(|mode| mode.weapons[0].range_256)
            .max()
    }

    pub(super) fn gunner_mode(&self) -> Option<u8> {
        self.gunner.as_ref()?.applied.map(|(mode, _)| mode)
    }

    pub(super) fn install_gunner(&mut self, requested: u8, elite: bool) -> bool {
        let Some(binding) = self.gunner.as_mut() else {
            return false;
        };
        let Some(spec) = self.spec.as_mut() else {
            return false;
        };
        let modes = binding.modes(elite);
        let index = usize::from(requested).min(modes.len() - 1);
        let key = (index as u8, elite);
        if binding.applied == Some(key) {
            return false;
        }
        let mode = &modes[index];
        let primary = mode.weapons[0];
        spec.targets = primary.targets;
        spec.range_256 = primary.range_256;
        spec.damage = primary.damage;
        spec.rof = primary.rof;
        spec.verses = primary.verses;
        spec.secondary = Some(mode.weapons[1]);
        self.ballistics = mode.ballistics;
        self.burst = Default::default();
        binding.applied = Some(key);
        self.refresh_gunner_aim();
        true
    }

    /// Change the mount model and constraints without resetting hull or turret yaw.
    pub(super) fn refresh_gunner_aim(&mut self) {
        let Some(binding) = self.gunner.as_ref() else {
            return;
        };
        let Some((slot, elite)) = binding.applied else {
            return;
        };
        let Some((guided, omni, model)) = binding.modes(elite)[usize::from(slot)].primary_aim
        else {
            return;
        };
        if let Some(turret) = &mut self.turret {
            turret.model = model;
            turret.guided[0] = guided;
            turret.omni[0] = omni;
        }
    }
}

#[cfg(test)]
mod regression;
#[cfg(test)]
mod tests;
