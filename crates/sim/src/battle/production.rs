//! Player production, economy, repair, stop, and light enemy reinforce logic.
//! Parent `Battle` owns registration (`production` field) and calls [`Battle::production_tick`].

use crate::economy::ledger::{Entry, Ledger};
use alloc::vec::Vec;

use super::{
    Agent, Battle, KIND_BASE, KIND_INFANTRY, KIND_TANK, Order, SIDE_ENEMY, SIDE_PLAYER, Unit,
    default_hp,
};

const INITIAL_CREDITS: u64 = 2000;
const INCOME_INTERVAL: u32 = 60;
const INCOME_AMOUNT: u64 = 100;
const STOCK_CAP: u64 = 500;
const ENEMY_REINFORCE_INTERVAL: u32 = 300;
const STALEMATE_LIMIT: u32 = 90;

#[derive(Clone, Copy)]
pub(super) enum ArrivalSite {
    Deck(u32),
    Airborne(u16),
    Shared { cell: usize, mark: u32 },
}

#[derive(Clone, Copy)]
enum Interior {
    Barracks(u32),
    Reinforcement(u32),
    Selling(u32),
    Depot(u32),
}

/// Per-battle production / economy state. Absent until [`Battle::enable_production`].
pub(super) struct Production {
    stock_mode: bool,
    /// Warehouse credits in stock mode (capped). Spend hits stock before ledger balance.
    stock: u64,
    ledger: Ledger,
    /// Paid repairs visit living buildings in stable id order when funds are scarce.
    repairs: Vec<u32>,
    queue: Vec<u8>,
    remaining: u32,
    next_id: u32,
    income_counter: u32,
    enemy_counter: u32,
    stalemate_counter: u32,
    /// After [`Battle::set_economy`]: no timed income, auto reinforce, or stalemate break.
    economy_locked: bool,
}

impl Production {
    fn new(stock_mode: bool, next_id: u32) -> Self {
        Self {
            stock_mode,
            stock: 0,
            ledger: Ledger {
                balance: INITIAL_CREDITS,
                production: 0,
                repairs: 0,
                refunded: 0,
            },
            repairs: Vec::new(),
            queue: Vec::new(),
            remaining: 0,
            next_id,
            income_counter: 0,
            enemy_counter: 0,
            stalemate_counter: 0,
            economy_locked: false,
        }
    }

    fn available(&self) -> u64 {
        if self.stock_mode {
            self.ledger.balance.saturating_add(self.stock)
        } else {
            self.ledger.balance
        }
    }

    fn grant_income(&mut self, amount: u64) {
        if amount == 0 {
            return;
        }
        if self.stock_mode {
            let room = STOCK_CAP.saturating_sub(self.stock);
            let to_stock = amount.min(room);
            self.stock = self.stock.saturating_add(to_stock);
            let rest = amount - to_stock;
            if rest > 0 {
                self.ledger.balance = self.ledger.balance.saturating_add(rest);
            }
        } else {
            self.ledger.balance = self.ledger.balance.saturating_add(amount);
        }
    }

    /// Pay `amount` for production. Stock mode drains warehouse first, then ledger.
    fn pay_produce(&mut self, amount: u64) -> bool {
        if self.available() < amount {
            return false;
        }
        if self.stock_mode && self.stock > 0 {
            let take = self.stock.min(amount);
            self.stock -= take;
            self.ledger.balance = self.ledger.balance.saturating_add(take);
        }
        self.ledger.apply(Entry::Produce(amount))
    }

    /// Pay `amount` for repair with the same stock-first rule.
    fn pay_repair(&mut self, amount: u64) -> bool {
        if self.available() < amount {
            return false;
        }
        if self.stock_mode && self.stock > 0 {
            let take = self.stock.min(amount);
            self.stock -= take;
            self.ledger.balance = self.ledger.balance.saturating_add(take);
        }
        self.ledger.apply(Entry::Repair(amount))
    }

    fn refund(&mut self, amount: u64) {
        let _ = self.ledger.apply(Entry::Refund(amount));
    }

    fn refund_queue(&mut self) {
        while let Some(kind) = self.queue.pop() {
            if let Some(cost) = kind_cost(kind) {
                self.refund(cost);
            }
        }
        self.remaining = 0;
    }
}

fn kind_cost(kind: u8) -> Option<u64> {
    match kind {
        KIND_INFANTRY => Some(100),
        KIND_TANK => Some(500),
        _ => None,
    }
}

fn kind_build_time(kind: u8) -> Option<u32> {
    match kind {
        KIND_INFANTRY => Some(45),
        KIND_TANK => Some(105),
        _ => None,
    }
}

fn agent_with_mobility(mode: u8) -> Agent {
    let mut a = super::idle_agent();
    a.mobility = mode;
    a
}

impl Battle {
    /// Register the wallets of the other human houses in canonical side order.
    /// The ordinary single-player path keeps its original ledger and no extra allocation.
    pub fn register_human_bank(&mut self, side: u8, credits: u32) -> bool {
        if side == SIDE_PLAYER
            || !self.skirmish_configured()
            || !self.is_combatant(side)
            || self.ai_team_active(side)
            || self.human_credits(side).is_some()
        {
            return false;
        }
        let mut bank = Production::new(
            self.stock(),
            self.max_roster_or_passenger_id().saturating_add(1),
        );
        bank.ledger.balance = u64::from(credits);
        bank.economy_locked = true;
        self.human_banks.push((side, bank));
        self.human_banks.sort_unstable_by_key(|&(owner, _)| owner);
        true
    }

    #[inline]
    pub fn human_side(&self) -> u8 {
        self.human_side
    }

    /// Select an existing person's controls. A change never reassigns a unit.
    pub fn select_human(&mut self, side: u8) -> bool {
        if side != SIDE_PLAYER && self.account(side).is_none() {
            return false;
        }
        self.human_side = side;
        true
    }

    fn account(&self, side: u8) -> Option<&Production> {
        if side == SIDE_PLAYER {
            self.production.as_ref()
        } else {
            self.human_banks
                .iter()
                .find(|(owner, _)| *owner == side)
                .map(|(_, bank)| bank)
        }
    }

    fn account_mut(&mut self, side: u8) -> Option<&mut Production> {
        if side == SIDE_PLAYER {
            self.production.as_mut()
        } else {
            self.human_banks
                .iter_mut()
                .find(|(owner, _)| *owner == side)
                .map(|(_, bank)| bank)
        }
    }

    pub fn human_credits(&self, side: u8) -> Option<u32> {
        self.account(side)
            .map(|p| u32::try_from(p.available()).unwrap_or(u32::MAX))
    }

    pub fn grant_human(&mut self, side: u8, amount: u32) -> bool {
        let Some(bank) = self.account_mut(side) else {
            return false;
        };
        bank.grant_income(u64::from(amount));
        true
    }

    pub(super) fn spend_repair(&mut self, side: u8, amount: u32) -> bool {
        self.account_mut(side)
            .is_some_and(|bank| bank.pay_repair(u64::from(amount)))
    }

    pub fn spend_human(&mut self, side: u8, amount: u32) -> bool {
        self.account_mut(side)
            .is_some_and(|bank| bank.pay_produce(u64::from(amount)))
    }

    /// Enable production/economy for this battle. `stock` selects stock-resources income rules.
    pub fn enable_production(&mut self, stock: bool) {
        let next_id = self.max_roster_or_passenger_id().saturating_add(1);
        self.production = Some(Production::new(stock, next_id));
    }

    /// Script the economy: set ledger credits and disable timed income, auto reinforce,
    /// and stalemate break. Without this call, classic production timers stay active.
    /// Ensures a production ledger exists; `credits()` reflects the real available balance.
    pub fn set_economy(&mut self, credits: u32) {
        if self.production.is_none() {
            self.enable_production(false);
        }
        let p = self.account_mut(self.human_side).unwrap();
        p.economy_locked = true;
        p.stock = 0;
        p.ledger.balance = u64::from(credits);
        p.income_counter = 0;
        p.enemy_counter = 0;
        p.stalemate_counter = 0;
    }

    /// Spend from the production ledger (stock-first when stock mode). `amount == 0` succeeds.
    pub fn spend(&mut self, amount: u32) -> bool {
        let Some(p) = self.account_mut(self.human_side) else {
            return false;
        };
        if amount == 0 {
            return true;
        }
        p.pay_produce(u64::from(amount))
    }

    /// Grant credits through the production ledger / stock income path.
    pub fn grant(&mut self, amount: u32) {
        let Some(p) = self.account_mut(self.human_side) else {
            return;
        };
        p.grant_income(u64::from(amount));
    }

    /// One production/economy step. Parent calls this after `cull_dead`, before `refresh_winner`.
    pub(super) fn production_tick(&mut self) {
        if self.production.is_none() {
            return;
        }
        self.refund_if_player_base_lost();
        self.tick_income();
        self.tick_player_queue();
        if self.human_banks.is_empty() {
            self.tick_enemy_reinforce();
            self.tick_stalemate_break();
        } else {
            for n in 0..self.human_banks.len() {
                self.human_side = self.human_banks[n].0;
                self.refund_if_player_base_lost();
                self.tick_player_queue();
            }
            self.human_side = SIDE_PLAYER;
        }
    }

    /// Insert a scripted reinforcement near `unit`'s requested cell (land mobility).
    /// Requires a living unit with a fresh id strictly above the current max id.
    /// Finds an unoccupied legal cell nearby; never displaces occupants.
    /// Updates agents, occupancy, and production `next_id` when present.
    pub fn reinforce(&mut self, unit: Unit) -> bool {
        self.reinforce_as(unit, super::MOBILITY_LAND)
    }

    /// Like [`Battle::reinforce`] but places with the given mobility mode (0–3).
    pub fn reinforce_as(&mut self, unit: Unit, mode: u8) -> bool {
        self.place_arrival(unit, mode, None, None)
    }

    /// A foot squad enters as one column. Resolve the entrance once, even
    /// when a blocked waypoint pushed its leader onto an adjacent cell.
    /// Each stride out of the column still needs a free infantry spot.
    pub fn reinforce_infantry_member(&mut self, mut unit: Unit, mode: u8, leader: u32) -> bool {
        let Some(index) = self.index_of(leader) else {
            return false;
        };
        let first = self.units[index];
        if unit.kind != KIND_INFANTRY
            || first.kind != KIND_INFANTRY
            || first.hp <= 0
            || first.side != unit.side
        {
            return self.reinforce_as(unit, mode);
        }
        // Flying infantry share an entry column, not ground subcells.
        // Keep a displaced leader and unrelated arrivals on separate paths.
        if mode == super::MOBILITY_FLY {
            let column = (self.agents[index].mobility == mode
                && (first.x, first.y) == (unit.x, unit.y)
                && self.cell_playable(first.x, first.y))
            .then_some(ArrivalSite::Airborne(0));
            return self.place_arrival(unit, mode, None, column);
        }
        self.ensure_occupancy();
        if let Some(cell) = self.cell_index(first.x, first.y)
            && self.terrain_passable_at(cell, mode)
            && !self.high_deck_at(cell)
        {
            let mark = self.layer_mark(cell, mode);
            if self.mark_is_living_infantry(mark) && self.units[(mark - 1) as usize].id >= leader {
                unit.x = first.x;
                unit.y = first.y;
                return self.place_arrival(
                    unit,
                    mode,
                    None,
                    Some(ArrivalSite::Shared { cell, mark }),
                );
            }
        }
        self.reinforce_as(unit, mode)
    }

    /// A ground column follows its leader's accepted entrance. Waterborne
    /// waves share only the requested cell, never a displaced leader's
    /// fallback position, an unrelated occupant or a bridge.
    pub fn reinforce_vehicle_member(&mut self, unit: Unit, mode: u8, leader: u32) -> bool {
        self.reinforce_column_member(unit, mode, leader, leader)
    }

    /// Separate reinforcement actions at one waypoint share the cell but
    /// retain their own order in the departure queue.
    pub fn reinforce_ship_member(&mut self, unit: Unit, leader: u32, wave: u32) -> bool {
        self.reinforce_column_member(unit, super::MOBILITY_WATER, leader, wave)
    }

    fn reinforce_column_member(
        &mut self,
        mut unit: Unit,
        mode: u8,
        leader: u32,
        wave: u32,
    ) -> bool {
        if self.campaign
            && unit.kind == KIND_TANK
            && let Some((i, first)) = self.index_of(leader).map(|i| (i, self.units[i]))
            && (mode == super::MOBILITY_LAND
                || (mode == super::MOBILITY_WATER && (first.x, first.y) == (unit.x, unit.y)))
            && first.kind == KIND_TANK
            && first.hp > 0
            && first.side == unit.side
            && self.agents[i].mobility == mode
            && let Some(cell) = self.cell_index(first.x, first.y)
            && self.terrain_passable_at(cell, mode)
            && !self.high_deck_at(cell)
        {
            self.ensure_occupancy();
            let mark = self.layer_mark(cell, mode);
            let leader_mark = i as u32 + 1;
            let own_column = self.vehicle_columns.get(&cell).is_some_and(|members| {
                members.first() == Some(&leader_mark) && members.last() == Some(&mark)
            });
            if own_column || (mark == leader_mark && !self.occ_covered.contains_key(&cell)) {
                if !self.can_append_unit_id(unit.id) || unit.hp <= 0 || unit.id == 0 {
                    return false;
                }
                self.record_column_pair(cell, first.id, unit.id, wave);
                unit.x = first.x;
                unit.y = first.y;
                return self.place_arrival(
                    unit,
                    mode,
                    None,
                    Some(ArrivalSite::Shared { cell, mark }),
                );
            }
        }
        self.reinforce_as(unit, mode)
    }

    /// An unloaded transport and its infantry can enter at the same waypoint
    /// in one task force. Both remain active until a subsequent boarding order.
    pub fn reinforce_team_member(
        &mut self,
        unit: Unit,
        mode: u8,
        first_member: u32,
        transport: bool,
    ) -> bool {
        let mut shared = None;
        if self.campaign
            && matches!(mode, super::MOBILITY_LAND | super::MOBILITY_AMPHIBIOUS)
            && (unit.kind == KIND_INFANTRY || (unit.kind == KIND_TANK && transport))
            && let Some(cell) = self.cell_index(unit.x, unit.y)
            && self.terrain_passable_at(cell, mode)
            && !self.high_deck_at(cell)
        {
            self.ensure_occupancy();
            let mark = self.layer_mark(cell, mode);
            if let Some(i) = mark.checked_sub(1).map(|n| n as usize)
                && let Some(other) = self.units.get(i).copied()
                && other.id >= first_member
                && other.id < unit.id
                && other.hp > 0
                && other.side == unit.side
                && !self.occ_covered.contains_key(&cell)
                && ((unit.kind == KIND_TANK && other.kind == KIND_INFANTRY)
                    || (unit.kind == KIND_INFANTRY
                        && self.script_carrier(other.id)
                        && self.infantry_sub_free_at(unit.x, unit.y)))
            {
                shared = Some(ArrivalSite::Shared { cell, mark });
            }
        }
        self.place_arrival(unit, mode, None, shared)
    }

    /// A launched aircraft enters the column above the ship. An earlier
    /// aircraft may still occupy that column at a different altitude.
    pub fn place_deck_flight(&mut self, unit: Unit, host: u32) -> bool {
        self.place_arrival(
            unit,
            super::MOBILITY_FLY,
            None,
            Some(ArrivalSite::Deck(host)),
        )
    }

    /// A designated formation arrives in a shared air column. Each member
    /// enters at flight level without reserving or displacing a ground unit.
    pub fn place_airstrike(&mut self, unit: Unit, host: u32, height: u16) -> bool {
        let Some(i) = self.index_of(host) else {
            return false;
        };
        if self.units[i].hp <= 0
            || self.units[i].side != unit.side
            || height == 0
            || unit.kind == KIND_BASE
        {
            return false;
        }
        let house = self.controlling_house(i);
        let id = unit.id;
        if !self.place_arrival(
            unit,
            super::MOBILITY_FLY,
            None,
            Some(ArrivalSite::Airborne(height)),
        ) {
            return false;
        }
        if let Some(slot) = house {
            self.assign_mission_house(id, slot);
        }
        true
    }

    /// Transport creation precedes selecting a map entrance.
    pub fn allocate_unit_report(&mut self) -> u16 {
        if self.campaign {
            self.scenario_rng.next_u32() as u16
        } else {
            0
        }
    }

    pub fn board_airlift(&mut self, count: u32) -> crate::time::BoardingReports {
        if self.campaign {
            self.scenario_rng.board(count)
        } else {
            Default::default()
        }
    }

    pub fn place_airlift(&mut self, unit: Unit, report: u16) -> bool {
        self.place_arrival(unit, super::MOBILITY_FLY, Some(report), None)
    }

    pub(super) fn place_arrival(
        &mut self,
        mut unit: Unit,
        mode: u8,
        report: Option<u16>,
        site: Option<ArrivalSite>,
    ) -> bool {
        if mode > super::MOBILITY_AMPHIBIOUS {
            return false;
        }
        // Id 0 is reserved for unsourced destroy / script kill provenance.
        if unit.id == 0 || unit.hp <= 0 {
            return false;
        }
        if !self.can_append_unit_id(unit.id) {
            return false;
        }
        if unit.x == i32::MIN || unit.y == i32::MIN || unit.x == i32::MAX || unit.y == i32::MAX {
            return false;
        }
        // Occupancy is kept in sync across ticks/inserts; rebuild only if dirty.
        self.ensure_occupancy();
        let mut agent = agent_with_mobility(mode);
        let (x, y) = if let Some(ArrivalSite::Shared { .. }) = site {
            (unit.x, unit.y)
        } else if let Some(ArrivalSite::Airborne(height)) = site {
            if !self.cell_playable(unit.x, unit.y) || !self.terrain_passable(unit.x, unit.y, mode) {
                return false;
            }
            agent.motion.air_height = u32::from(height);
            (unit.x, unit.y)
        } else if let Some(ArrivalSite::Deck(id)) = site {
            let Some(i) = self.index_of(id) else {
                return false;
            };
            let ship = self.units[i];
            let column = Self::deck_cell(self.object_center_256(i));
            if ship.hp <= 0
                || ship.side != unit.side
                || unit.kind == KIND_BASE
                || !self.terrain_passable(column.0, column.1, mode)
            {
                return false;
            }
            // A tactical side can contain several campaign houses. Bind
            // the launch owner's identity before the first aircraft visit.
            agent.house = self.controlling_house(i).map(|slot| (slot, ship.side));
            agent.motion.air_height = super::airfield::CLIMB;
            column
        } else {
            let Some(at) = self.first_free_spiral_open_for(unit.x, unit.y, mode) else {
                return false;
            };
            at
        };
        unit.x = x;
        unit.y = y;
        self.insert_arrival(unit, agent, report, site);
        true
    }

    /// Commit a validated arrival at its exact coordinates.
    pub(super) fn insert_arrival(
        &mut self,
        unit: Unit,
        agent: Agent,
        report: Option<u16>,
        site: Option<ArrivalSite>,
    ) {
        let Unit { id, x, y, .. } = unit;
        let pos = self.units.partition_point(|u| u.id < id);
        self.units.insert(pos, unit);
        self.agents.insert(pos, agent);
        self.note_spawned_id(id);
        self.occ_note_insert(pos, x, y);
        if let Some(ArrivalSite::Shared { cell, mark }) = site {
            self.stack_ground_marks(cell, mark, (pos + 1) as u32);
        }
        let _ = self.register_arrival(id, report);
    }

    /// Warm occupancy then report whether `(x,y)` is terrain-passable and layer-free for `mode`.
    /// Shared by FreeUnit ring probes; does not spiral or mutate units.
    pub fn spawn_cell_open(&mut self, x: i32, y: i32, mode: u8) -> bool {
        if mode > super::MOBILITY_AMPHIBIOUS {
            return false;
        }
        self.ensure_occupancy();
        self.spawn_cell_open_ready(x, y, mode)
    }

    /// Same legality as [`Battle::spawn_cell_open`] after occupancy is already warm.
    pub fn spawn_cell_open_ready(&self, x: i32, y: i32, mode: u8) -> bool {
        if mode > super::MOBILITY_AMPHIBIOUS {
            return false;
        }
        if !self.terrain_passable(x, y, mode) {
            return false;
        }
        match self.cell_index(x, y) {
            Some(i) => self.layer_mark(i, mode) == 0,
            None => false,
        }
    }

    /// Place `unit` exactly at its `(x,y)` when open for `mode`. No spiral search.
    /// Same id / cap / bounds gates as [`Battle::reinforce_as`]; leaves reinforce defaults alone.
    pub fn reinforce_exact(&mut self, unit: Unit, mode: u8) -> bool {
        self.reinforce_at(unit, mode, None, None)
    }

    /// Birth from a completed MakeInfantry animation. Resolve the original
    /// deck and its current infantry slots again. A blocked animation must
    /// never spiral to an unrelated cell or displace a new occupant.
    pub fn spawn_mutant(&mut self, unit: Unit, mode: u8, slot: u8, bridge: bool) -> bool {
        self.spawn_foot_at(unit, mode, slot, bridge, None)
    }

    pub(super) fn spawn_foot_at(
        &mut self,
        unit: Unit,
        mode: u8,
        slot: u8,
        bridge: bool,
        report: Option<u16>,
    ) -> bool {
        let Unit { id, x, y, .. } = unit;
        if id == 0
            || unit.hp <= 0
            || unit.kind != KIND_INFANTRY
            || !matches!(mode, super::MOBILITY_LAND | super::MOBILITY_AMPHIBIOUS)
            || self.max_roster_or_passenger_id() >= id
        {
            return false;
        }
        let Some((cell, upper)) = self.foot_arrival(x, y, mode, slot, bridge) else {
            return false;
        };
        let pos = self.units.len();
        self.units.push(unit);
        self.agents.push(agent_with_mobility(mode));
        self.note_spawned_id(id);
        if upper {
            self.deck_traffic.entry(cell).or_default().id = id;
            self.on_unit_row_insert(pos);
        } else {
            self.occ_note_insert(pos, x, y);
        }
        self.write_bridge_flag(pos, bridge);
        self.infantry_claim_at(id, x, y, Some(slot));
        self.register_arrival(id, report)
    }

    fn foot_arrival(
        &mut self,
        x: i32,
        y: i32,
        mode: u8,
        slot: u8,
        bridge: bool,
    ) -> Option<(usize, bool)> {
        let cell = self.cell_index(x, y)?;
        if bridge {
            if !self
                .terrain_grid()
                .is_some_and(|g| g.cells()[cell].has_bridge())
                || !self.deck_allowed(cell, mode)
            {
                return None;
            }
        } else if !self.terrain_passable_at(cell, mode) {
            return None;
        }
        self.ensure_occupancy();
        let upper = bridge && self.high_deck_at(cell);
        let mark = self.deck_mark(cell, upper);
        if mark != 0 && !self.mark_is_living_infantry(mark) {
            return None;
        }
        if upper {
            if self
                .deck_traffic
                .get(&cell)
                .is_some_and(|d| d.slots.pick_ground(slot, None).is_none())
            {
                return None;
            }
        } else if self.occ_covered.contains_key(&cell) || !self.infantry_sub_free_at(x, y) {
            return None;
        }
        Some((cell, upper))
    }

    /// Check the door before choosing an infantry spot. A vehicle requires
    /// the whole cell, while a foot passenger can share it with other infantry.
    pub fn airlift_outlet_open(&mut self, x: i32, y: i32, mode: u8, kind: u8) -> bool {
        self.airlift_outlet_open_for(x, y, mode, kind, None)
    }

    /// Test the passenger's ground speed class before choosing a spot. A
    /// land override can block an otherwise empty cell under the aircraft.
    pub fn airlift_outlet_open_for(
        &mut self,
        x: i32,
        y: i32,
        mode: u8,
        kind: u8,
        speed: Option<crate::map::terrain::SpeedClass>,
    ) -> bool {
        if kind != KIND_INFANTRY {
            return self.spawn_cell_open(x, y, mode);
        }
        if mode != super::MOBILITY_FLY
            && let Some(grid) = self.terrain_grid()
        {
            let walker = self.recruit_facts(mode, speed, 0);
            if grid.passable_speed(x, y, walker.speed, true, false, walker.crush_walls) == 0 {
                return false;
            }
        }
        self.foot_arrival(x, y, mode, 0, false).is_some()
    }

    /// Unload once at the actual door position. A walking passenger keeps
    /// its infantry slot and activation serial during the entire descent.
    pub fn release_paratrooper(
        &mut self,
        unit: Unit,
        mode: u8,
        spot: u8,
        height: u32,
        tracked: bool,
        reports: &mut crate::time::BoardingReports,
    ) -> Option<u64> {
        if !self.cell_playable(unit.x, unit.y) {
            return None;
        }
        let placed = match unit.kind {
            KIND_INFANTRY if spot <= 4 => self.spawn_foot_at(unit, mode, spot, false, Some(0)),
            // A vehicle occupies a whole cell and cannot claim a foot slot.
            KIND_TANK if matches!(mode, super::MOBILITY_LAND | super::MOBILITY_AMPHIBIOUS) => {
                self.reinforce_at(unit, mode, None, Some(0))
            }
            _ => false,
        };
        if !placed {
            return None;
        }
        let a = self.agents.last_mut()?;
        a.report_variant = reports.disembark().unwrap_or_default();
        a.motion.descent = Some(if tracked && height >= super::AIR_TARGET_HEIGHT {
            super::motion::Descent::Tracked
        } else {
            super::motion::Descent::Cell
        });
        a.motion.air_height = height;
        Some(a.activation)
    }

    /// Bind the initial infantry mission after the passenger's owner is known.
    /// Orders issued under the canopy can replace it before the first search.
    /// Only a scripted team needs a handoff before the first ground search.
    pub fn assign_drop_mission(&mut self, id: u32, scripted: bool) {
        let Some(i) = self.index_of(id) else { return };
        if self.parachuting_at(i)
            && self.units[i].kind == KIND_INFANTRY
            && self.units[i].hp > 0
            && self.agents[i].order == Order::Idle
        {
            let hunting = !self.person_controlled(i);
            self.agents[i].hunting = hunting;
            self.agents[i].landing_search = hunting && self.campaign && scripted;
        }
    }

    /// The transport no longer owns the passenger. A casualty terminates
    /// its canopy without creating a replacement on the scheduled landing.
    /// Return true only while this same living unit is still descending.
    pub fn advance_paratrooper(&mut self, id: u32, altitude: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 || !self.parachuting_at(i) {
            return false;
        }
        let a = &mut self.agents[i];
        a.motion.air_height = altitude;
        if altitude != 0 {
            return true;
        }
        a.motion.descent = None;
        if let Some(rate) = self.infantry_guard_ticks {
            a.ground_guard = Some(super::targeting::GroundGuard::new(rate));
            a.scan.visit = self.tick.saturating_add(1);
        }
        if a.hunting && !a.landing_search && a.order == Order::Idle {
            self.begin_hunt(i);
        }
        self.finish_deploy_landing(i);
        let Unit { x, y, .. } = self.units[i];
        self.record_campaign_event(super::CampaignEvent::Touchdown { id, x, y });
        false
    }

    #[inline]
    pub fn parachuting_at(&self, index: usize) -> bool {
        self.agents
            .get(index)
            .is_some_and(|a| a.motion.descent.is_some())
    }

    /// Report a completed production order at the building that delivered it,
    /// and at the finished unit. A free copy leaves a doorway without completing another order.
    pub fn note_unit_created(&mut self, producer: u32, product: u32) {
        if let Some(i) = self.index_of(producer)
            && self.units[i].kind == KIND_BASE
            && self.units[i].hp > 0
        {
            self.emit_visual(i, super::CombatVisualKind::UnitCreated);
        }
        if let Some(i) = self.index_of(product) {
            self.emit_visual(i, super::CombatVisualKind::ProductFinished);
        }
    }

    /// A freshly trained infantryman may take the doorway cell of its own producer.
    /// The first ordinary movement step restores the structure's occupancy.
    pub fn spawn_barracks_infantry(
        &mut self,
        unit: Unit,
        mode: u8,
        producer: u32,
        spot: u8,
    ) -> bool {
        let Unit { id, x, y, .. } = unit;
        if !self.reinforce_at(unit, mode, Some(Interior::Barracks(producer)), None) {
            return false;
        }
        self.infantry_release_at(id, x, y);
        self.infantry_claim_at(id, x, y, Some(spot)).is_some()
    }

    /// A scripted squad shares its initial position inside a building.
    /// Each walker claims a normal ground spot on the first stride outside.
    pub fn spawn_reinforcement_infantry(
        &mut self,
        unit: Unit,
        mode: u8,
        producer: u32,
        way: super::BarracksExit,
    ) -> bool {
        let (x, y) = way.doorway;
        let unit = Unit { x, y, ..unit };
        if !self.reinforce_at(unit, mode, Some(Interior::Reinforcement(producer)), None) {
            return false;
        }
        self.infantry_release_at(unit.id, x, y);
        if way.spot != 0
            && self
                .occ_subs
                .sub_slots(x, y)
                .is_some_and(|s| s.get(way.spot).is_none())
        {
            self.infantry_claim_at(unit.id, x, y, Some(way.spot));
        }
        true
    }

    /// A recruit counts toward its task force as soon as it is produced.
    /// The team can take command only after the factory releases it.
    pub fn awaiting_factory_exit(&self, id: u32) -> bool {
        self.index_of(id).is_some_and(|i| self.in_factory_exit(i))
    }

    pub(super) fn in_factory_exit(&self, i: usize) -> bool {
        let u = self.units[i];
        let a = &self.agents[i];
        if u.kind != KIND_INFANTRY || a.mobility == super::MOBILITY_FLY {
            return self.factory_delivering(i);
        }
        // Walking reserves the exterior spot at the start of the stride.
        // Its origin remains the doorway until the body reaches that spot.
        let leaving = a.move_cooldown != 0 && self.is_walking_infantry(i);
        let (x, y) = if leaving {
            (i32::from(a.motion.from_x), i32::from(a.motion.from_y))
        } else {
            (u.x, u.y)
        };
        let Some(cell) = self.cell_index(x, y) else {
            return false;
        };
        let mark = self
            .occ_covered
            .get(&cell)
            .copied()
            .unwrap_or_else(|| self.layer_mark(cell, a.mobility));
        mark.checked_sub(1)
            .and_then(|n| self.units.get(n as usize))
            .is_some_and(|base| base.kind == KIND_BASE && base.hp > 0 && base.side == u.side)
    }

    /// Crew leave from a cell inside the sold structure. They occupy a real
    /// infantry slot and walk out, leaving the building's reservation intact.
    pub fn spawn_sale_crew(&mut self, mut unit: Unit, mode: u8, source: u32) -> bool {
        let Some(site) = self.index_of(source) else {
            return false;
        };
        if !self.building_up(site) || self.units[site].side != unit.side {
            return false;
        }
        let (w, h) = self.structure_size(source).unwrap_or((1, 1));
        let berth = self.has_refinery_dock(source);
        let cells = (w * h) as u32 - u32::from(berth);
        if cells == 0 {
            return false;
        }
        let mut chosen = self.scenario_rng.range(0..=cells - 1) as i32;
        if berth && chosen >= (h / 2) * w + w - 1 {
            chosen += 1;
        }
        unit.x = self.units[site].x + chosen % w;
        unit.y = self.units[site].y + chosen / w;
        self.reinforce_at(unit, mode, Some(Interior::Selling(source)), None)
    }

    pub(super) fn spawn_in_depot(&mut self, unit: Unit, mode: u8, depot: u32) -> bool {
        self.reinforce_at(unit, mode, Some(Interior::Depot(depot)), None)
    }

    /// Exclude the collapsing foundation even if culling already freed it.
    pub(super) fn scatter_survivor(
        &mut self,
        ui: usize,
        draw: u8,
        (left, top, w, h): (i32, i32, i32, i32),
    ) {
        use super::infantry_scatter::Scatter;
        let order = self.scatter_with_roll(ui, draw, |_, x, y| {
            x >= left && x < left + w && y >= top && y < top + h
        });
        if let Some(Scatter::Nearby(x, y) | Scatter::Move(x, y)) = order {
            self.agents[ui].order = Order::Move { x, y };
        }
    }

    pub fn scatter_sale_crew(&mut self, id: u32, source: u32) {
        use super::infantry_scatter::Scatter;
        let (Some(ui), Some(site)) = (self.index_of(id), self.index_of(source)) else {
            return;
        };
        if let Some(Scatter::Nearby(x, y) | Scatter::Move(x, y)) =
            self.undirected_scatter(ui, Some(site))
        {
            self.agents[ui].order = Order::Move { x, y };
        }
    }

    /// Place a completed naval product, retaining its actual movement mode
    /// even when a shore-capable vessel starts outside the water mask.
    pub fn launch_at(
        &mut self,
        unit: Unit,
        mode: u8,
        speed: Option<crate::map::terrain::SpeedClass>,
    ) -> bool {
        self.admit_reinforcement(unit, mode, None, None, speed)
    }

    fn reinforce_at(
        &mut self,
        unit: Unit,
        mode: u8,
        producer: Option<Interior>,
        report: Option<u16>,
    ) -> bool {
        self.admit_reinforcement(unit, mode, producer, report, None)
    }

    fn admit_reinforcement(
        &mut self,
        unit: Unit,
        mode: u8,
        producer: Option<Interior>,
        report: Option<u16>,
        speed: Option<crate::map::terrain::SpeedClass>,
    ) -> bool {
        if mode > super::MOBILITY_AMPHIBIOUS {
            return false;
        }
        if unit.id == 0 || unit.hp <= 0 {
            return false;
        }
        if !self.can_append_unit_id(unit.id) {
            return false;
        }
        if unit.x == i32::MIN || unit.y == i32::MIN || unit.x == i32::MAX || unit.y == i32::MAX {
            return false;
        }
        self.ensure_occupancy();
        let mut stack_over_building = false;
        if let Some(origin) = producer {
            let factory = match origin {
                Interior::Barracks(id)
                | Interior::Reinforcement(id)
                | Interior::Selling(id)
                | Interior::Depot(id) => id,
            };
            let Some(pi) = self.index_of(factory) else {
                return false;
            };
            let Some(c) = self.cell_index(unit.x, unit.y) else {
                return false;
            };
            let base = self.units[pi];
            let team = matches!(origin, Interior::Reinforcement(_));
            if unit.kind != KIND_INFANTRY
                || mode == super::MOBILITY_FLY
                || (!team && base.side != unit.side)
                || base.hp <= 0
                || base.kind != KIND_BASE
                // A placed building already has a doorway. Scripted squads
                // can use it before the production queue opens.
                || match origin {
                    Interior::Reinforcement(_) => self.garrison_sale_pending(pi),
                    Interior::Selling(_) => !self.building_up(pi),
                    Interior::Barracks(_) | Interior::Depot(_) => self.building_up(pi),
                }
            {
                return false;
            }
            let foundation = (pi + 1) as u32;
            let top = self.layer_mark(c, mode);
            // A factory apron belongs to the sale footprint but has no
            // building underneath. Use normal foot slots and keep traffic out.
            if matches!(origin, Interior::Selling(_)) && self.apron_cells.get(&c) == Some(&factory)
            {
                if top != 0
                    && (!self.mark_is_living_infantry(top)
                        || self.units[(top - 1) as usize].side != unit.side)
                {
                    return false;
                }
                return self.spawn_foot_at(unit, mode, 0, false, report);
            }
            if top == foundation && !self.occ_covered.contains_key(&c) {
                stack_over_building = true;
            } else if matches!(origin, Interior::Barracks(_))
                || self.occ_covered.get(&c).copied() != Some(foundation)
                || !self.mark_is_living_infantry(top)
                || (!team
                    && (self.units[(top - 1) as usize].side != unit.side
                        || !self.infantry_sub_free_at(unit.x, unit.y)))
            {
                return false;
            }
            // Survivors and depot crews may share this cell. Only the first
            // covers the building. The others take the ordinary infantry slots.
        } else if let Some(speed) = speed {
            let Some(cell) = self.cell_index(unit.x, unit.y) else {
                return false;
            };
            let mut mover = self.ground_mover_at(unit.id, mode, None);
            mover.speed = speed;
            if self.layer_mark(cell, mode) != 0 || !self.ground_cell_ok_at(cell, false, &mover) {
                return false;
            }
        } else if !self.spawn_cell_open_ready(unit.x, unit.y, mode) {
            return false;
        }
        let id = unit.id;
        let x = unit.x;
        let y = unit.y;
        let pos = self.units.partition_point(|u| u.id < id);
        self.units.insert(pos, unit);
        let mut agent = agent_with_mobility(mode);
        agent.speed_class = speed;
        self.agents.insert(pos, agent);
        self.note_spawned_id(id);
        if stack_over_building {
            self.occ_note_insert_stacked(pos, x, y);
        } else {
            self.occ_note_insert(pos, x, y);
        }
        let _ = self.register_arrival(id, report);
        true
    }

    pub fn credits(&self) -> u32 {
        let Some(p) = self.account(self.human_side) else {
            return 0;
        };
        u32::try_from(p.available()).unwrap_or(u32::MAX)
    }

    pub fn queue(&self) -> &[u8] {
        self.account(self.human_side)
            .map(|p| p.queue.as_slice())
            .unwrap_or(&[])
    }

    pub fn remaining(&self) -> u32 {
        self.account(self.human_side)
            .map(|p| p.remaining)
            .unwrap_or(0)
    }

    /// Stock-resources economy flag passed to [`Battle::enable_production`].
    pub fn stock(&self) -> bool {
        self.account(self.human_side)
            .map(|p| p.stock_mode)
            .unwrap_or(false)
    }

    pub fn produce(&mut self, kind: u8) -> Result<(), &'static str> {
        if self.production.is_none() {
            return Err("disabled");
        }
        if self.winner.is_some() {
            return Err("finished");
        }
        let cost = kind_cost(kind).ok_or("invalid_kind")?;
        let build = kind_build_time(kind).ok_or("invalid_kind")?;
        if !self.has_living_base(self.human_side) {
            return Err("no_base");
        }
        let p = self.account(self.human_side).unwrap();
        if p.available() < cost {
            return Err("no_credits");
        }
        let p = self.account_mut(self.human_side).unwrap();
        if !p.pay_produce(cost) {
            return Err("no_credits");
        }
        let was_empty = p.queue.is_empty();
        p.queue.push(kind);
        if was_empty {
            p.remaining = build;
        }
        Ok(())
    }

    pub fn cancel(&mut self) -> Result<(), &'static str> {
        if self.production.is_none() {
            return Err("disabled");
        }
        if self.winner.is_some() {
            return Err("finished");
        }
        let p = self.account_mut(self.human_side).unwrap();
        let Some(kind) = p.queue.pop() else {
            return Err("empty_queue");
        };
        if let Some(cost) = kind_cost(kind) {
            p.refund(cost);
        }
        // Tail cancel only; head timer unchanged when other items remain.
        if p.queue.is_empty() {
            p.remaining = 0;
        }
        Ok(())
    }

    fn repair_site(&self, id: u32) -> Result<(usize, i32), &'static str> {
        let i = self.index_of(id).ok_or("invalid_target")?;
        let unit = self.units[i];
        if unit.side != self.human_side {
            return Err("invalid_target");
        }
        self.damaged_structure(i)
    }

    fn damaged_structure(&self, i: usize) -> Result<(usize, i32), &'static str> {
        let unit = self.units[i];
        let id = unit.id;
        if unit.kind != KIND_BASE || unit.hp <= 0 {
            return Err("invalid_target");
        }
        if self.agents[i].quarters.as_ref().is_some_and(|q| {
            !q.repairable
                || !q.click_repairable
                || (q.undeploys_to_vehicle && self.structure_size(id) == Some((1, 1)))
        }) {
            return Err("invalid_request");
        }
        let max = self.unit_max_hp(i);
        if unit.hp >= max {
            return Err("full_health");
        }
        Ok((i, max))
    }

    fn check_repair(&self, id: u32) -> Result<(), &'static str> {
        if self.production.is_none() {
            return Err("disabled");
        }
        if self.winner.is_some() {
            return Err("finished");
        }
        self.repair_site(id)?;
        let rules = self.abilities.globals.repair;
        if rules.repair_step == 0 || rules.self_heal_period == 0 {
            return Err("disabled");
        }
        Ok(())
    }

    pub fn can_repair_structure(&self, id: u32) -> bool {
        self.check_repair(id).is_ok()
    }

    pub fn repairing_structure(&self, id: u32) -> bool {
        if let Some(i) = self.index_of(id)
            && self.agents[i].computer_repairing
        {
            return self.units[i].side != SIDE_PLAYER && self.damaged_structure(i).is_ok();
        }
        self.account(self.human_side)
            .is_some_and(|p| p.repairs.binary_search(&id).is_ok())
            && self.can_repair_structure(id)
    }

    /// Local clicks toggle. Explicit orders may be replayed without toggling twice.
    pub fn repair(&mut self, id: u32) -> Result<(), &'static str> {
        self.check_repair(id)?;
        let repairs = &mut self.account_mut(self.human_side).unwrap().repairs;
        match repairs.binary_search(&id) {
            Ok(i) => {
                repairs.remove(i);
            }
            Err(i) => repairs.insert(i, id),
        }
        Ok(())
    }

    pub fn set_auto_repair(&mut self, id: u32, enabled: bool) -> bool {
        if !enabled && let Some(i) = self.index_of(id) {
            self.agents[i].computer_repairing = false;
        }
        if enabled && !self.can_repair_structure(id) {
            return false;
        }
        let Some(p) = self.account_mut(self.human_side) else {
            return false;
        };
        match p.repairs.binary_search(&id) {
            Ok(i) if !enabled => {
                p.repairs.remove(i);
            }
            Err(i) if enabled => p.repairs.insert(i, id),
            _ => {}
        }
        true
    }

    fn repair_price(&self, i: usize, max: i32) -> u32 {
        // Round the step count and base cost before the percentage. The
        // final partial step still costs the full quote.
        let rules = self.abilities.globals.repair;
        let steps = (max as u32 / u32::from(rules.repair_step)).max(1);
        let share = self.abilities.rows[i].veteran.cost / steps;
        (u64::from(share) * u64::from(rules.repair_percent_1000) / 1000)
            .clamp(1, u64::from(u32::MAX)) as u32
    }

    fn restore_structure(&mut self, i: usize, max: i32) -> bool {
        let hp = &mut self.units[i].hp;
        *hp = hp
            .saturating_add(i32::from(self.abilities.globals.repair.repair_step))
            .min(max);
        *hp < max
    }

    pub fn disable_computer_repair(&mut self, id: u32) {
        if let Some(i) = self.index_of(id) {
            self.agents[i].computer_repair_disabled = true;
        }
    }

    pub fn computer_repair_sites(&self) -> &[(u32, u8, Option<u32>)] {
        &self.abilities.repair_sites
    }

    /// The house delay and credit reserve govern starts only. Each active
    /// repair pays its own ledger on the same clock as manual repairs.
    pub fn service_computer_repair(
        &mut self,
        id: u32,
        credits: &mut u32,
        ready: &mut u32,
        reserve: u32,
        delay: [u32; 2],
    ) {
        let Some(i) = self.index_of(id) else { return };
        let rules = self.abilities.globals.repair;
        if self.winner.is_some()
            || self.units[i].side == SIDE_PLAYER
            || self.agents[i].computer_repair_disabled
            || self.building_up(i)
            || self.is_controlled(id)
            || self.is_warped(id)
            || self.temporary_garrison_at(i)
            || rules.repair_step == 0
            || rules.self_heal_period == 0
        {
            return;
        }
        let Ok((_, max)) = self.damaged_structure(i) else {
            return;
        };
        let frame = self.tick.saturating_sub(1);
        if !self.agents[i].computer_repairing {
            if *credits < reserve || frame < *ready {
                return;
            }
            self.agents[i].computer_repairing = true;
            *ready = frame.saturating_add(self.scenario_rng.range(delay[0]..=delay[1]).max(1));
        }
        if rules.self_heal_due(self.tick) {
            let price = self.repair_price(i, max);
            self.agents[i].computer_repairing = if *credits >= price {
                *credits -= price;
                self.restore_structure(i, max)
            } else {
                false
            };
        }
    }

    pub(super) fn tick_building_repairs(&mut self) {
        self.tick_owned_repairs();
        for n in 0..self.human_banks.len() {
            self.human_side = self.human_banks[n].0;
            self.tick_owned_repairs();
        }
        self.human_side = SIDE_PLAYER;
    }

    fn tick_owned_repairs(&mut self) {
        let Some(p) = self.account_mut(self.human_side) else {
            return;
        };
        if p.repairs.is_empty() {
            return;
        }
        let mut repairs = core::mem::take(&mut p.repairs);
        let rules = self.abilities.globals.repair;
        let due = rules.self_heal_due(self.tick);
        repairs.retain(|&id| {
            let Ok((i, max)) = self.repair_site(id) else {
                return false;
            };
            if rules.repair_step == 0 || rules.self_heal_period == 0 {
                return false;
            }
            if !due || self.is_warped(id) {
                return true;
            }
            let price = self.repair_price(i, max);
            self.account_mut(self.human_side)
                .unwrap()
                .pay_repair(u64::from(price))
                && self.restore_structure(i, max)
        });
        self.account_mut(self.human_side).unwrap().repairs = repairs;
    }

    /// Clear orders on living player units. Works even when production is disabled.
    ///
    /// Does not cancel an in-progress war-factory lane delivery: that state lives on
    /// `factory_exits` / `Agent::factory_producer` until the door stride finishes.
    pub fn stop(&mut self, ids: &[u32]) {
        if self.winner.is_some() {
            return;
        }
        self.order_ids.clear();
        for &id in ids {
            if let Some(i) = self.index_of(id)
                && self.player_controls_at(i)
                && !self.leaving_producer(id)
                && !self.unloading_on_ground(id)
            {
                self.order_ids.push(id);
            }
        }
        if self.order_ids.is_empty() {
            return;
        }
        self.reset_order_context(super::OrderReset::Stop);
        self.cancel_engineer_for_orders();
        // Index loop: extract id first so clear_maneuver does not fight order_ids borrow.
        let n = self.order_ids.len();
        for k in 0..n {
            let id = self.order_ids[k];
            if let Some(i) = self.index_of(id) {
                self.stop_bomb_run(i);
                self.agents[i].order = Order::Idle;
                self.agents[i].retaliate = false;
                // Stop clears navigation. While parachuting, an assigned stance
                // survives until touchdown unless replaced by a new destination.
                if !self.parachuting_at(i) {
                    self.cancel_deploy_landing(i);
                }
                self.clear_maneuver(i);
                self.cancel_drain(i, None);
            }
        }
    }

    /// Advance production `next_id` after an exact factory exit spawn (no spiral).
    pub(super) fn note_spawned_id(&mut self, id: u32) {
        for p in self
            .production
            .iter_mut()
            .chain(self.human_banks.iter_mut().map(|(_, bank)| bank))
        {
            p.next_id = p.next_id.max(id.saturating_add(1));
        }
    }

    fn has_living_base(&self, side: u8) -> bool {
        self.units
            .iter()
            .any(|u| u.side == side && u.kind == KIND_BASE && u.hp > 0)
    }

    fn living_base_cell(&self, side: u8) -> Option<(i32, i32)> {
        self.units
            .iter()
            .find(|u| u.side == side && u.kind == KIND_BASE && u.hp > 0)
            .map(|u| (u.x, u.y))
    }

    fn only_bases_alive(&self) -> bool {
        let mut any = false;
        for u in &self.units {
            if u.hp <= 0 {
                continue;
            }
            any = true;
            if u.kind != KIND_BASE {
                return false;
            }
        }
        any && self.has_living_base(self.human_side) && self.has_living_base(SIDE_ENEMY)
    }

    #[cfg(test)]
    fn enemy_mobile_count(&self) -> usize {
        self.units
            .iter()
            .filter(|u| u.side == SIDE_ENEMY && u.hp > 0 && u.kind != KIND_BASE)
            .count()
    }

    fn refund_if_player_base_lost(&mut self) {
        if self.has_living_base(self.human_side) {
            return;
        }
        if let Some(p) = self.account_mut(self.human_side)
            && !p.queue.is_empty()
        {
            p.refund_queue();
        }
    }

    fn tick_income(&mut self) {
        // Campaign funds are scripted; no periodic passive income.
        if self.campaign {
            return;
        }
        let Some(p) = self.account_mut(self.human_side) else {
            return;
        };
        if p.economy_locked {
            return;
        }
        p.income_counter = p.income_counter.saturating_add(1);
        if p.income_counter >= INCOME_INTERVAL {
            p.income_counter = 0;
            p.grant_income(INCOME_AMOUNT);
        }
    }

    fn tick_player_queue(&mut self) {
        if !self.has_living_base(self.human_side) {
            return;
        }
        let (kind, ready) = {
            let Some(p) = self.account_mut(self.human_side) else {
                return;
            };
            if p.queue.is_empty() {
                return;
            }
            if p.remaining > 0 {
                p.remaining -= 1;
            }
            let kind = p.queue[0];
            (kind, p.remaining == 0)
        };
        if !ready {
            return;
        }
        if !self.try_spawn_unit(self.human_side, kind, Order::Idle) {
            // Keep the head order while egress is blocked.
            return;
        }
        let Some(p) = self.account_mut(self.human_side) else {
            return;
        };
        p.queue.remove(0);
        if let Some(&next) = p.queue.first() {
            p.remaining = kind_build_time(next).unwrap_or(0);
        } else {
            p.remaining = 0;
        }
    }

    fn tick_enemy_reinforce(&mut self) {
        // Campaign troops come only from scripted reinforce / story triggers.
        if self.campaign {
            return;
        }
        if !self.has_living_base(SIDE_ENEMY) {
            return;
        }
        if self.winner.is_some() {
            return;
        }
        {
            let Some(p) = self.account_mut(self.human_side) else {
                return;
            };
            if p.economy_locked {
                return;
            }
            p.enemy_counter = p.enemy_counter.saturating_add(1);
            if p.enemy_counter < ENEMY_REINFORCE_INTERVAL {
                return;
            }
            p.enemy_counter = 0;
        }
        let _ = self.try_spawn_unit(SIDE_ENEMY, KIND_INFANTRY, Order::Idle);
    }

    fn tick_stalemate_break(&mut self) {
        if self.campaign {
            return;
        }
        if self.winner.is_some() {
            return;
        }
        let stalemate = self.only_bases_alive();
        {
            let Some(p) = self.account_mut(self.human_side) else {
                return;
            };
            if p.economy_locked {
                return;
            }
            if !stalemate {
                p.stalemate_counter = 0;
                return;
            }
            p.stalemate_counter = p.stalemate_counter.saturating_add(1);
            if p.stalemate_counter < STALEMATE_LIMIT {
                return;
            }
            p.stalemate_counter = 0;
        }
        let target = self
            .units
            .iter()
            .find(|u| u.side == SIDE_PLAYER && u.kind == KIND_BASE && u.hp > 0)
            .map(|u| u.id);
        let order = match target {
            Some(id) => Order::Attack { target: id },
            None => Order::Idle,
        };
        let _ = self.try_spawn_unit(SIDE_ENEMY, KIND_TANK, order);
    }

    fn try_spawn_unit(&mut self, side: u8, kind: u8, order: Order) -> bool {
        let Some((bx, by)) = self.living_base_cell(side) else {
            return false;
        };
        self.ensure_occupancy();
        // Occupancy already marks the base cell; spiral skips it without cloning the map.
        let Some((x, y)) = self.first_free_spiral_open(bx, by) else {
            return false;
        };
        self.insert_spawned(side, kind, x, y, order)
    }

    fn insert_spawned(&mut self, side: u8, kind: u8, x: i32, y: i32, order: Order) -> bool {
        let id = {
            let Some(p) = self.account_mut(self.human_side) else {
                return false;
            };
            // Never mint the unsourced-attacker sentinel as a living unit id.
            let id = if p.next_id == 0 { 1 } else { p.next_id };
            p.next_id = id.saturating_add(1);
            id
        };
        self.note_spawned_id(id);
        let unit = Unit {
            id,
            side,
            x,
            y,
            hp: default_hp(kind),
            kind,
        };
        let mut agent = super::idle_agent();
        agent.order = order;
        let pos = self.units.partition_point(|u| u.id < id);
        self.units.insert(pos, unit);
        self.agents.insert(pos, agent);
        self.occ_note_insert(pos, x, y);
        let _ = self.register_spawned_unit(id);
        true
    }
}

#[cfg(test)]
mod tests;
