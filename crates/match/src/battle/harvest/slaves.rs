//! Slave miners (YAREFN / SMIN) and their crews.
//!
//! A depot with Enslaves and SlavesNumber keeps a fixed number of crew places.
//! It looks after its crew every [`VISIT`] ticks, and gives each worker the
//! next order for the cell where the worker stands. The harvest mission of a
//! worker has its own clock. It takes the first bale at once and every further
//! bale after HarvestRate ticks. A worker on an empty cell does not wait for
//! that clock. It goes on at the next visit.
//!
//! Workers leave and enter through the door of the depot. Inside they live in
//! depot slots outside the active unit roster. Mobile masters complete a field
//! search, drive, then unfold through the normal deploy order. The crew in the
//! field finishes its loads and brings them to the truck.
//!
//! Master death / sale calls FreeSlaves: stop crew and detach from the yard.
//! A living field worker joins the liberating house or becomes neutral.
//!
//! Hot path: unit id binary search, slave→master index, radial ore rings
//! (no per-slave full ore-table walk), type checks without Enslaves clones.

use std::collections::{BTreeMap, HashMap};

use rera21_sim::battle::{KIND_BASE, KIND_INFANTRY, KIND_TANK, SIDE_PLAYER, Unit};

use super::super::VisionState;
use super::super::live::LiveBattle;
use super::super::{Battle, Rules, UnitMeta, advance_next_id, configure_techno, unit_by_sorted_id};
use super::ore::{OreField, ResourceKind};
use crate::rules::Techno;

/// Ticks between two visits of a depot to its crew.
const VISIT: u32 = 10;

/// What the depot expects from one crew place.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Phase {
    /// Inside, waiting for the depot to open and for a free spot at the door.
    #[default]
    Ready,
    Searching,
    MovingToOre,
    Harvesting,
    Returning,
    Reloading {
        until: u32,
    },
    Dead {
        until: u32,
    },
}

/// The harvest mission of a worker. An order starts or ends it once the
/// current stride is complete.
#[derive(Clone, Copy, Debug, Default)]
struct Shovel {
    dig: Option<Dig>,
    order: Option<bool>,
}

#[derive(Clone, Copy, Debug)]
struct Dig {
    since: u32,
    next: u32,
}

impl Shovel {
    fn begin(&mut self) {
        if self.dig.is_none() {
            self.order = Some(true);
        }
    }

    /// A different mission also replaces a harvest that has not started yet.
    fn end(&mut self) {
        self.order = self.dig.map(|_| false);
    }

    fn settle(&mut self, tick: u32) {
        if let Some(start) = self.order.take() {
            self.dig = start.then_some(Dig {
                since: tick,
                next: tick,
            });
        }
    }
}

#[derive(Clone, Debug, Default)]
struct SlaveNode {
    /// A place is empty until its worker is first sent out and after a death.
    unit: Option<u32>,
    phase: Phase,
    shovel: Shovel,
    /// Last cell this worker was sent to.
    goal: (i32, i32),
    ore_loads: u32,
    gem_loads: u32,
}

impl SlaveNode {
    fn cargo(&self) -> u32 {
        self.ore_loads + self.gem_loads
    }

    /// The worker, while it is out in the field.
    fn afield(&self) -> Option<u32> {
        self.unit
            .filter(|_| !matches!(self.phase, Phase::Ready | Phase::Reloading { .. }))
    }

    /// The worker keeps its own house when a script gives the depot away. It
    /// then takes the order as a unit of that house.
    fn walk(&mut self, b: &mut Battle, worker: &Unit, (x, y): (i32, i32)) {
        self.goal = (x, y);
        issue_move(b, worker.side, worker.id, x, y);
    }

    /// One visit of the depot. The cell below the worker decides, not the cell
    /// it walks to: a worker that crosses ore on its way starts to dig there.
    fn visit(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        pass: &mut OrePass<'_>,
        spec: &MasterSpec,
        depot: &Unit,
        depot_type: &str,
    ) {
        let tick = b.tick_count();
        match self.phase {
            Phase::Reloading { until } | Phase::Dead { until } if tick >= until => {
                self.phase = Phase::Ready;
            }
            _ => {}
        }
        let Some(worker) = self
            .afield()
            .and_then(|id| unit_by_sorted_id(b.units(), id))
            .copied()
        else {
            return;
        };
        let id = worker.id;
        let (Some(at), Some(door)) = (standing_cell(b, id), b.depot_door(depot.id)) else {
            return;
        };
        let walking = b.worker_move_active(id, true);
        match self.phase {
            Phase::Searching => {
                let scan = rules.general.slave_miner.slave_scan;
                let sight = super::ore_sight(b, pass.vision, worker.side);
                let mut island = None;
                let ore = pass.field.scan(at, scan, None, |x, y| {
                    sight.is_none_or(|v| v.is_explored(x, y))
                        && b.worker_may_stand(id, x, y)
                        && island
                            .get_or_insert_with(|| {
                                b.island_id(at.0, at.1, b.unit_on_bridge(id), id)
                            })
                            .is_none_or(|from| b.island_id(x, y, false, id) == Some(from))
                });
                self.shovel.end();
                self.phase = if ore.is_some() {
                    Phase::MovingToOre
                } else {
                    Phase::Returning
                };
                self.walk(b, &worker, ore.unwrap_or(door));
            }
            Phase::MovingToOre => {
                if pass.field.stock(at) > 0 {
                    self.shovel.begin();
                    self.phase = Phase::Harvesting;
                } else if !walking {
                    self.phase = Phase::Searching;
                }
            }
            Phase::Harvesting => {
                if self.cargo() >= spec.storage {
                    self.shovel.end();
                    self.phase = Phase::Returning;
                    self.walk(b, &worker, door);
                } else if pass.field.stock(at) <= 0 {
                    self.shovel.end();
                    self.phase = Phase::Searching;
                } else if self.shovel.dig.is_none() {
                    self.phase = Phase::Searching;
                }
            }
            Phase::Returning => {
                if at == door && !walking {
                    if b.store_worker(depot.id, id) {
                        let load =
                            self.ore_loads * rules.ore_value + self.gem_loads * rules.gem_value;
                        pass.deposit(b, rules, depot, depot_type, load);
                        self.ore_loads = 0;
                        self.gem_loads = 0;
                        self.shovel = Shovel::default();
                        self.phase = Phase::Reloading {
                            until: tick + spec.reload_rate,
                        };
                    }
                } else if !walking
                    || distance(self.goal, door)
                        > i32::try_from(rules.general.approach_reset_multiplier).unwrap_or(i32::MAX)
                {
                    self.walk(b, &worker, door);
                }
            }
            Phase::Ready | Phase::Reloading { .. } | Phase::Dead { .. } => {}
        }
    }

    /// The worker's own turn. The first bale of a cell comes at once, every
    /// further one after HarvestRate ticks.
    fn work(&mut self, b: &mut Battle, rules: &Rules, field: &mut OreField, spec: &MasterSpec) {
        let Some(id) = self.afield() else { return };
        let tick = b.tick_count();
        if self.shovel.order.is_some() && !b.worker_in_transit(id) {
            self.shovel.settle(tick);
        }
        if self.shovel.dig.is_none_or(|dig| tick < dig.next) {
            return;
        }
        let at = standing_cell(b, id).filter(|&at| field.stock(at) > 0);
        let Some(at) = at.filter(|_| self.cargo() < spec.storage) else {
            self.shovel.end();
            return;
        };
        let kind = field.kind_at(at);
        let loaded = if field.map_prices.contains_key(&at) {
            field
                .take_map_action(b, at)
                .is_some_and(|(loaded, _)| loaded)
        } else {
            let price = field
                .cell_price(rules.ore_value, rules.gem_value, at)
                .max(1);
            field.take_stock(b, at, price as i32) > 0
        };
        if loaded {
            match kind {
                ResourceKind::Gem => self.gem_loads += 1,
                ResourceKind::Ore => self.ore_loads += 1,
            }
        }
        if let Some(dig) = &mut self.shovel.dig {
            dig.next = tick + spec.harvest_rate.max(1);
        }
    }

    /// The depot drops the orders of its crew when it packs up. The next visit
    /// decides again from where each worker stands.
    fn halt(&mut self, b: &mut Battle) {
        if let Some(id) = self.afield() {
            b.end_worker_approach(id);
            self.shovel = Shovel::default();
        }
    }
}

#[derive(Clone, Debug)]
struct Master {
    side: u8,
    spec: MasterSpec,
    nodes: Vec<SlaveNode>,
    next_visit: u32,
    /// A finished building sends its crew out from the visit after this one.
    open: bool,
    guard_elapsed: u32,
    pending_hunt: bool,
    /// The first search after the delivery by a factory is still to come.
    delivered: bool,
    parking: Option<(i32, i32)>,
    morph_ready: bool,
}

/// What the crews share during one economy pass.
pub(super) struct OrePass<'a> {
    pub field: &'a mut OreField,
    pub docks: &'a super::DockBook,
    pub smoke: &'a mut super::smoke::Smoke,
    pub income: super::OreIncome<'a>,
    /// What the player has explored.
    pub vision: Option<&'a VisionState>,
}

impl OrePass<'_> {
    /// A depot that is a refinery opens its vents for every load.
    fn deposit(&mut self, b: &mut Battle, rules: &Rules, master: &Unit, name: &str, raw: u32) {
        if raw == 0 {
            return;
        }
        self.smoke.open(master.id, (master.x, master.y), name);
        let amount = self
            .docks
            .settle_purifiers(rules, master.side, master.id, raw);
        self.income.credit(b, master.id, master.side, amount);
    }
}

/// Per-session slave-miner managers keyed by master unit id.
///
/// Hot path reuses [`Self::slave_of`] and [`Self::scratch_ids`]: interrupt /
/// reap / tick never walk the full unit roster to find a slave's master.
#[derive(Clone, Debug, Default)]
pub(super) struct SlaveYard {
    masters: BTreeMap<u32, Master>,
    /// Slave unit id → master id (O(log) locate; no full-yard walk).
    slave_of: BTreeMap<u32, u32>,
    /// Reused id scratch (dead masters / tick order).
    scratch_ids: Vec<u32>,
}

impl SlaveYard {
    /// Drop masters whose units died and free their crew. A lost worker leaves
    /// its place empty for SlaveRegenRate ticks.
    pub(super) fn reap(&mut self, b: &mut Battle, tick: u32) {
        self.scratch_ids.clear();
        let units = b.units();
        let alive = |id| unit_by_sorted_id(units, id).is_some_and(|u| u.hp > 0);
        for (&master_id, master) in self.masters.iter_mut() {
            if !alive(master_id) {
                self.scratch_ids.push(master_id);
                continue;
            }
            for node in &mut master.nodes {
                let Some(id) = node.unit else { continue };
                if alive(id) || (node.afield().is_none() && b.is_carried(id)) {
                    continue;
                }
                self.slave_of.remove(&id);
                *node = SlaveNode {
                    phase: Phase::Dead {
                        until: tick.saturating_add(master.spec.regen_rate),
                    },
                    ..SlaveNode::default()
                };
            }
        }
        while let Some(id) = self.scratch_ids.pop() {
            // SlaveManager FreeSlaves: detach crew before dropping the master entry.
            self.free_slaves(b, id);
        }
    }

    /// Sale / morph-unspawn path: release living crew from master control.
    pub(super) fn release_master(&mut self, b: &mut Battle, master_id: u32) {
        self.free_slaves(b, master_id);
    }

    /// FreeSlaves: the last place goes first. A worker inside dies with the depot.
    fn free_slaves(&mut self, b: &mut Battle, master_id: u32) {
        let Some(master) = self.masters.remove(&master_id) else {
            return;
        };
        for id in master.nodes.iter().filter_map(|node| node.unit) {
            self.slave_of.remove(&id);
        }
        b.free_crew(
            master_id,
            master.nodes.iter().rev().filter_map(SlaveNode::afield),
        );
    }

    /// Reconcile against the live, id-ordered master subset. A type change
    /// detaches its old crew even if the master id is still present.
    pub(super) fn sync(&mut self, b: &Battle, rules: &Rules, roster: &super::Roster) {
        self.scratch_ids.clear();
        for &(slot, role) in &roster.rows {
            if !role.master {
                continue;
            }
            let unit = &b.units()[slot];
            self.scratch_ids.push(unit.id);
            match self.masters.entry(unit.id) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    let Some((spec, places)) = slave_master_spec(rules, role.index) else {
                        continue;
                    };
                    // Area Guard requests a parking search on its first visit.
                    // A regular Guard only wakes after SlaveMinerKickFrameDelay.
                    let area_search = unit.kind == KIND_TANK
                        && b.recruit_mission(unit.id, false)
                            == Some(rera21_sim::battle::RecruitMission::AreaGuard);
                    let delivered = unit.kind == KIND_TANK && b.awaiting_factory_exit(unit.id);
                    slot.insert(Master {
                        side: unit.side,
                        spec,
                        nodes: vec![SlaveNode::default(); places],
                        next_visit: b.tick_count().saturating_add(VISIT),
                        open: false,
                        guard_elapsed: if area_search {
                            rules.general.slave_miner.kick_frame_delay
                        } else {
                            0
                        },
                        // Seed the automatic search only when the product enters
                        // the yard. An intervening player order can then cancel it.
                        pending_hunt: delivered,
                        delivered,
                        parking: None,
                        morph_ready: false,
                    });
                }
                std::collections::btree_map::Entry::Occupied(mut slot) => {
                    slot.get_mut().side = unit.side;
                }
            }
        }
        // Every live master above has already been inserted or updated.
        if self.scratch_ids.len() != self.masters.len() {
            self.masters.retain(|id, master| {
                if self.scratch_ids.binary_search(id).is_ok() {
                    return true;
                }
                for id in master.nodes.iter().filter_map(|node| node.unit) {
                    self.slave_of.remove(&id);
                }
                false
            });
        }
    }

    #[cfg(test)]
    pub(super) fn is_master(&self, id: u32) -> bool {
        self.masters.contains_key(&id)
    }

    /// Ticks of digging, or a walk with a full load.
    pub(super) fn animation(&self, b: &Battle, id: u32) -> Option<(bool, u32)> {
        let master = self.masters.get(self.slave_of.get(&id)?)?;
        let node = master.nodes.iter().find(|n| n.afield() == Some(id))?;
        if b.walk_action(id).is_some() {
            return (node.cargo() >= master.spec.storage).then_some((true, 0));
        }
        let dig = node.shovel.dig?;
        Some((false, b.tick_count().saturating_sub(dig.since)))
    }

    #[cfg(test)]
    pub(super) fn is_slave_unit(&self, id: u32) -> bool {
        self.slave_of.contains_key(&id)
    }

    /// Interrupt slave crew (and vehicle hunt) for player orders.
    /// Does not issue Battle::stop — caller already cancelled unit orders.
    pub(super) fn interrupt(&mut self, ids: &[u32]) {
        for &id in ids {
            if let Some(master) = self.masters.get_mut(&id) {
                master.pending_hunt = false;
                master.delivered = false;
                master.parking = None;
                master.morph_ready = false;
                master.guard_elapsed = 0;
            }
            let Some(master) = self
                .slave_of
                .get(&id)
                .and_then(|master| self.masters.get_mut(master))
            else {
                continue;
            };
            if let Some(node) = master.nodes.iter_mut().find(|n| n.afield() == Some(id)) {
                node.phase = Phase::Searching;
                node.shovel = Shovel::default();
            }
        }
    }

    /// Commit in unit-id order after harvest visits. A route is a request,
    /// never a reservation. Occupancy is checked again at the final pivot.
    pub(super) fn flush_morphs(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        factory: &mut super::super::factory::Factory,
        meta: &mut HashMap<u32, UnitMeta>,
    ) {
        for (&id, master) in &mut self.masters {
            if !std::mem::take(&mut master.morph_ready) {
                continue;
            }
            let packing = unit_by_sorted_id(b.units(), id).is_some_and(|u| u.kind == KIND_BASE);
            let accepted = super::super::deploy::morph_crew(b, rules, factory, meta, id);
            master.pending_hunt = packing && accepted;
            master.parking = None;
            master.guard_elapsed = 0;
        }
    }

    /// Economy pass that may send out new crew via the session id allocator.
    pub(super) fn tick_spawn(&mut self, live: &mut LiveBattle<'_>, pass: &mut OrePass<'_>) {
        let Self {
            masters, slave_of, ..
        } = self;
        for (&id, master) in masters.iter_mut() {
            master.tick(live, pass, slave_of, id);
        }
    }
}

impl Master {
    fn tick(
        &mut self,
        live: &mut LiveBattle<'_>,
        pass: &mut OrePass<'_>,
        slave_of: &mut BTreeMap<u32, u32>,
        id: u32,
    ) {
        let rules = live.rules;
        let tick = live.battle.tick_count();
        let Some(unit) = unit_by_sorted_id(live.battle.units(), id)
            .copied()
            .filter(|u| u.hp > 0)
        else {
            return;
        };
        let Some(techno) = live
            .meta
            .get(&id)
            .and_then(|m| rules.get(m.type_id.as_deref()?))
        else {
            return;
        };
        if tick >= self.next_visit {
            self.next_visit = tick + VISIT;
            for node in &mut self.nodes {
                node.visit(live.battle, rules, pass, &self.spec, &unit, &techno.id);
            }
            let built = unit.kind == KIND_BASE && live.battle.buildup(id).is_none();
            if !built {
                if std::mem::take(&mut self.open) {
                    for node in &mut self.nodes {
                        node.halt(live.battle);
                    }
                }
            } else if !self.open {
                self.open = true;
                live.battle.watch_worker_depot(id);
            } else if self.should_relocate(live.battle, rules, techno, pass.field, &unit) {
                self.morph_ready = true;
            } else {
                self.send_out(live, slave_of, &unit);
            }
        }
        for node in &mut self.nodes {
            node.work(live.battle, rules, pass.field, &self.spec);
        }
        if unit.kind == KIND_TANK {
            let foundation = rules
                .get(&techno.deploys_into)
                .map(super::super::factory::techno_foundation);
            self.drive(live.battle, rules, pass, &unit, foundation);
        }
    }

    /// The last places leave first. Each worker needs a free spot at the door.
    fn send_out(
        &mut self,
        live: &mut LiveBattle<'_>,
        slave_of: &mut BTreeMap<u32, u32>,
        depot: &Unit,
    ) {
        for node in self.nodes.iter_mut().rev() {
            if node.phase != Phase::Ready {
                continue;
            }
            let out = match node.unit {
                Some(worker) => live.battle.release_worker(depot.id, worker),
                None => {
                    node.unit = spawn_slave(live, &self.spec, depot);
                    if let Some(worker) = node.unit {
                        slave_of.insert(worker, depot.id);
                    }
                    node.unit.is_some()
                }
            };
            if !out {
                break;
            }
            node.phase = Phase::Searching;
        }
    }

    /// A deployed miner without ore nearby packs up when another place is
    /// closer to the ore by SlaveMinerScanCorrection cells, and also when no
    /// ore is left within SlaveMinerLongScan. The building searches from its
    /// centre and does not read the shroud.
    fn should_relocate(
        &self,
        b: &mut Battle,
        rules: &Rules,
        techno: &Techno,
        field: &OreField,
        unit: &Unit,
    ) -> bool {
        if techno.undeploys_into.is_empty()
            || b.worker_order_active(unit.id)
            || b.is_controlled(unit.id)
        {
            return false;
        }
        let config = &rules.general.slave_miner;
        let size = b.structure_size(unit.id).unwrap_or((1, 1));
        let centre = (unit.x + size.0 / 2, unit.y + size.1 / 2);
        if find_ore_within(field, None, centre, config.short_scan).is_some() {
            return false;
        }
        let Some(ore) = find_ore_within(field, None, centre, config.long_scan) else {
            return true;
        };
        parking_cell(b, field, unit, ore, size, i32::from(config.short_scan)).is_some_and(|spot| {
            distance(spot, ore) + i32::from(config.scan_correction)
                < distance((unit.x, unit.y), ore)
        })
    }

    /// Search, drive to a parking place and unfold there.
    fn drive(
        &mut self,
        b: &mut Battle,
        rules: &Rules,
        pass: &OrePass<'_>,
        unit: &Unit,
        foundation: Option<(i32, i32)>,
    ) {
        if b.awaiting_factory_exit(unit.id)
            || b.worker_order_active(unit.id)
            || b.is_controlled(unit.id)
        {
            return;
        }
        if let Some(spot) = self.parking.take() {
            self.morph_ready = (unit.x, unit.y) == spot;
            return;
        }
        let Some(size) = foundation else {
            return;
        };
        let config = &rules.general.slave_miner;
        let scan = std::mem::take(&mut self.pending_hunt);
        let delivered = std::mem::take(&mut self.delivered);
        if !scan && self.guard_elapsed < config.kick_frame_delay {
            self.guard_elapsed += 1;
            return;
        }
        let short = i32::from(config.short_scan);
        let range = if !scan && unit.side == SIDE_PLAYER {
            config.short_scan
        } else {
            config.long_scan
        };
        self.guard_elapsed = 0;
        let sight = super::ore_sight(b, pass.vision, unit.side);
        let Some(ore) = find_ore_within(pass.field, sight, (unit.x, unit.y), range) else {
            return;
        };
        // A fresh delivery can unfold on the apron beside a nearby field.
        // A miner that packed up to get closer always drives, and so does a
        // guard that wakes within working range.
        if scan
            && delivered
            && chebyshev(unit.x, unit.y, ore.0, ore.1) <= short
            && b.can_unfold(unit.side, unit.id, size.0, size.1)
        {
            self.morph_ready = true;
            return;
        }
        let Some(spot) = parking_cell(b, pass.field, unit, ore, size, short) else {
            return;
        };
        if (unit.x, unit.y) == spot {
            self.morph_ready = true;
        } else {
            issue_move(b, unit.side, unit.id, spot.0, spot.1);
            self.parking = Some(spot);
        }
    }
}

#[derive(Clone, Debug)]
struct MasterSpec {
    slave_type: String,
    regen_rate: u32,
    reload_rate: u32,
    /// Bales in a full load, and ticks between two bales of one cell.
    storage: u32,
    harvest_rate: u32,
}

/// The crew of a type and the number of its places.
fn slave_master_spec(rules: &Rules, index: u16) -> Option<(MasterSpec, usize)> {
    let ability = rules.abilities(index)?;
    if ability.enslaves.is_empty() || ability.slaves_number == 0 {
        return None;
    }
    let worker = rules
        .get(&ability.enslaves)
        .and_then(|techno| rules.abilities(techno.index));
    let spec = MasterSpec {
        slave_type: ability.enslaves.clone(),
        regen_rate: u32::from(ability.slave_regen_rate),
        reload_rate: u32::from(ability.slave_reload_rate),
        storage: worker.map_or(0, |a| a.storage),
        harvest_rate: worker.map_or(0, |a| u32::from(a.harvest_rate)),
    };
    Some((spec, usize::from(ability.slaves_number)))
}

/// Create a worker at the door of its depot.
fn spawn_slave(live: &mut LiveBattle<'_>, spec: &MasterSpec, depot: &Unit) -> Option<u32> {
    let techno = live.rules.get(&spec.slave_type)?;
    if !advance_next_id(live.battle, live.meta, live.next_id) {
        return None;
    }
    let id = *live.next_id;
    let hp = techno.strength.max(1);
    let unit = Unit {
        id,
        side: depot.side,
        kind: KIND_INFANTRY,
        hp,
        ..*depot
    };
    if !live.battle.spawn_worker(depot.id, unit, techno.mobility) {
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
    if let Some(slot) = live.battle.mission_house(depot.id) {
        live.battle.assign_mission_house(id, slot);
    }
    *live.next_id = live.next_id.saturating_add(1);
    Some(id)
}

/// The map cell below the body. The grid position of a walker is the cell it
/// has reserved for its next stride.
fn standing_cell(b: &Battle, id: u32) -> Option<(i32, i32)> {
    let ([x, y, _], _) = b.surface_position(id)?;
    Some(((x + 128).div_euclid(256), (y + 128).div_euclid(256)))
}

/// The search of a conventional miner. It ends one ring before `range`.
fn find_ore_within(
    field: &OreField,
    vision: Option<&VisionState>,
    from: (i32, i32),
    range: u16,
) -> Option<(i32, i32)> {
    field.scan(from, range, None, |x, y| {
        vision.is_none_or(|v| v.is_explored(x, y))
    })
}

fn distance(a: (i32, i32), b: (i32, i32)) -> i32 {
    (i64::from(a.0 - b.0).pow(2) + i64::from(a.1 - b.1).pow(2)).isqrt() as i32
}

/// Probe the real building footprint, including decorations, minerals and
/// the mover's connected land. A depot beyond the working radius would
/// immediately request another relocation.
fn parking_cell(
    b: &mut Battle,
    field: &OreField,
    mover: &Unit,
    (ox, oy): (i32, i32),
    (w, h): (i32, i32),
    radius: i32,
) -> Option<(i32, i32)> {
    let island = b.island_id(mover.x, mover.y, false, mover.id);
    let (dx, dy) = Battle::deployment_pivot(w, h);
    for r in 1..=radius {
        // Within a ring the closest foundation origin wins, retaining
        // traversal order on ties. Scan edge midpoints before corners.
        for step in 0..=r {
            for delta in [-step, step]
                .into_iter()
                .take(if step == 0 { 1 } else { 2 })
            {
                let candidates = [
                    (ox + delta, oy - r),
                    (ox + delta, oy + r),
                    (ox - r, oy + delta),
                    (ox + r, oy + delta),
                ];
                for &(cx, cy) in &candidates[..if step == r { 2 } else { 4 }] {
                    if cx < 0 || cy < 0 {
                        continue;
                    }
                    let mut clear = true;
                    'rows: for y in cy..cy + h {
                        for x in cx..cx + w {
                            // The parking search needs an empty footprint, including
                            // the cell the truck still occupies. Only the later
                            // unfold operation may replace the truck in place.
                            if field.stock((x, y)) > 0
                                || !b.placement_cell_clear(x, y, false, |_| true)
                                || (island.is_some()
                                    && b.island_id(x, y, false, mover.id) != island)
                            {
                                clear = false;
                                break 'rows;
                            }
                        }
                    }
                    if clear {
                        return Some((cx + dx, cy + dy));
                    }
                }
            }
        }
    }
    None
}

fn issue_move(b: &mut Battle, side: u8, id: u32, x: i32, y: i32) {
    if side == SIDE_PLAYER {
        b.move_to(&[id], x, y);
    } else {
        b.move_computer_worker(side, id, x, y);
    }
}

fn chebyshev(ax: i32, ay: i32, bx: i32, by: i32) -> i32 {
    (ax - bx).abs().max((ay - by).abs())
}

#[cfg(test)]
mod tests;
