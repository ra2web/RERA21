//! Mind-control links, overload, and eligibility for [`Battle`].
//! Parent owns `Agent::special`, `Battle::control`, combat wiring, and tick order.
//!
//! Special warhead hit / status clocks are nested here (`warheads` / `status`) so
//! they share the existing [`Control`] field without editing `battle.rs`.

pub(super) mod sparks;
#[path = "status.rs"]
pub(super) mod status;
#[path = "warheads.rs"]
pub(super) mod warheads;

pub use sparks::{SparkProfile, SparkSample};
pub use warheads::{CombatDamage, WarheadEffects, WarheadHitResult};

use alloc::{borrow::Cow, boxed::Box, vec::Vec};

use super::houses::PowerBlackout;
use super::{
    Agent, Battle, KIND_BASE, MOBILITY_FLY, Order, SIDE_NEUTRAL, SIDE_PLAYER, kind_stats,
    primary_weapon, select_weapon_pref,
};

/// Initial delay from controller creation. Later visits use the active table row.
const OVERLOAD_FIRST_CHECK_FRAMES: u32 = 30;

/// Per-unit special flags (mind control / engineer / capture).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Special {
    pub capacity: u32,
    pub infinite: bool,
    pub immune: bool,
    /// Resolved separately from control and berserk immunity by the rules profile.
    pub immune_psionic_weapons: bool,
    pub powered: bool,
    pub engineer: bool,
    pub capturable: bool,
    pub needs_engineer: bool,
}

/// The first matching ceiling wins. The last band also covers larger loads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Band {
    ceiling: i32,
    damage: i32,
    frames: u32,
}

/// One resolved row per complete band. A battle with default rules needs no heap table.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Overload {
    bands: Cow<'static, [Band]>,
    sparks: Option<Box<SparkProfile>>,
}

impl Overload {
    const DEFAULTS: [Band; 4] = [
        Band {
            ceiling: 3,
            damage: 0,
            frames: 30,
        },
        Band {
            ceiling: 6,
            damage: 50,
            frames: 60,
        },
        Band {
            ceiling: 10,
            damage: 100,
            frames: 60,
        },
        Band {
            ceiling: 50,
            damage: 500,
            frames: 60,
        },
    ];

    /// Each configured column replaces its inherited list in full. Ignore
    /// incomplete trailing rows rather than synthesizing a zero-length timer.
    pub fn from_columns(counts: &[i32], damage: &[i32], frames: &[i32]) -> Self {
        fn column<'a>(values: &'a [i32], defaults: &'a [i32]) -> &'a [i32] {
            if values.is_empty() { defaults } else { values }
        }
        let ceilings = Self::DEFAULTS.map(|b| b.ceiling);
        let amounts = Self::DEFAULTS.map(|b| b.damage);
        let periods = Self::DEFAULTS.map(|b| b.frames as i32);
        let rows = column(counts, &ceilings)
            .iter()
            .zip(column(damage, &amounts))
            .zip(column(frames, &periods))
            .map(|((&ceiling, &damage), &frames)| Band {
                ceiling,
                damage: damage.max(0),
                frames: frames.max(0) as u32,
            });
        if rows.clone().eq(Self::DEFAULTS) {
            return Self::default();
        }
        Self {
            bands: Cow::Owned(rows.collect()),
            sparks: None,
        }
    }

    pub fn with_sparks(mut self, profile: SparkProfile) -> Self {
        self.sparks = Some(Box::new(profile));
        self
    }

    fn band(&self, held: usize) -> (usize, Band) {
        let index = self
            .bands
            .iter()
            .position(|b| usize::try_from(b.ceiling).is_ok_and(|max| held <= max))
            .unwrap_or(self.bands.len() - 1);
        (index, self.bands[index])
    }
}

impl Default for Overload {
    fn default() -> Self {
        Self {
            bands: Cow::Borrowed(&Self::DEFAULTS),
            sparks: None,
        }
    }
}

/// Task assigned to a mobile unit on a control change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlOrders {
    Guard,
    HouseDecision,
}

/// Sparse control links + overload clocks. Empty vecs allocate nothing.
#[derive(Default)]
pub(super) struct Control {
    links: Vec<Link>,
    orders: Option<ControlOrders>,
    changes: alloc::collections::VecDeque<ControlChange>,
    /// Permanent ownership survives the loss of the caster. Only the ring
    /// needs an animation clock, keyed by the victim's stable unit id.
    pub(super) permanent: alloc::collections::BTreeMap<u32, u32>,
    overload: Vec<OverloadClock>,
    sparks: Vec<sparks::Emitter>,
    ring_frame_ticks: u32,
    table: Overload,
    /// Player power grid; powered controllers release when this is false.
    powered: bool,
    /// Distinct campaign houses can share a tactical side but never share energy.
    house_balance: Vec<HouseGrid>,
    changed_grids: Vec<(u8, Option<u32>)>,
    /// Optional C4-warhead verses for overload damage (millipercent).
    overload_verses: Option<[i32; 11]>,
    /// Special warhead bindings + combat-damage knobs.
    warheads: warheads::Warheads,
    /// Hit-status clocks (berserk / parasite / temporal / Ivan / …).
    status: status::Status,
}

/// The blackout belongs to the house, not to the buildings counted this step.
/// Keep the ordinary balance for immediate recovery, including changes during an outage.
#[derive(Default)]
struct HouseGrid {
    slot: u32,
    balance: i64,
    has_load: bool,
    blackout: PowerBlackout,
    side: u8,
}

impl Control {
    fn grid_mut(&mut self, slot: u32) -> &mut HouseGrid {
        let rows = &mut self.house_balance;
        let index = rows
            .binary_search_by_key(&slot, |g| g.slot)
            .unwrap_or_else(|index| {
                rows.insert(
                    index,
                    HouseGrid {
                        slot,
                        ..Default::default()
                    },
                );
                index
            });
        &mut rows[index]
    }

    fn grid(&self, slot: u32) -> Option<&HouseGrid> {
        let rows = &self.house_balance;
        let index = rows.binary_search_by_key(&slot, |g| g.slot).ok()?;
        Some(&rows[index])
    }
}

#[derive(Clone, Copy)]
struct Link {
    started: u32,
    ring: u64,
    owner: u32,
    target: u32,
    original_side: u8,
    original_house: Option<(u32, u8)>,
    controller_house: Option<u32>,
    controller_side: u8,
}

/// Stable transfer data for the mission dispatcher. The controller can be
/// gone when its captive is returned, so retain its last house information.
#[derive(Clone, Copy, Debug)]
pub struct ControlChange {
    pub controller: u32,
    pub controller_house: Option<u32>,
    pub controller_side: u8,
    pub unit: u32,
    pub side: u8,
    pub roll: Option<u8>,
    pub hp: i32,
    pub strength: i32,
}

#[derive(Clone, Copy)]
struct OverloadClock {
    owner: u32,
    countdown: u32,
    flash: u8,
    warned: bool,
    /// Sideways hull angle and speed in milliradians, independent of pitch.
    roll: i16,
    rate: i16,
}

impl OverloadClock {
    fn advance_roll(&mut self) {
        advance_hull_roll(&mut self.roll, &mut self.rate);
    }
}

fn advance_hull_roll(roll: &mut i16, rate: &mut i16) {
    let old = *roll;
    // A rate rounded to zero at the turning point still has a return stroke.
    if *rate == 0 && old == 0 {
        return;
    }
    *roll += *rate;
    if (old > 0 && *roll <= 0) || (old < 0 && *roll >= 0) {
        *roll = 0;
        *rate = 0;
        return;
    }
    if (*roll).unsigned_abs() > 785 {
        *roll = (*roll).clamp(-785, 785);
        *rate = 0;
    }
    // The suspension damps the outward stroke more gently than the return.
    let direction = if old > 0 { 1 } else { -1 };
    *rate -= direction * if *rate * direction > 0 { 2 } else { 5 };
}

/// Read-only occupancy of a controller. Overload flashes on the damage tick.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControlLoad {
    pub held: usize,
    pub capacity: usize,
    pub overloaded: bool,
    pub flashing: bool,
}

impl Battle {
    /// Enable the mission handoff when a consumer is bound to this battle.
    pub fn enable_control_orders(&mut self, orders: ControlOrders) {
        self.control.orders = Some(orders);
    }

    pub fn next_control_change(&mut self) -> Option<ControlChange> {
        self.control.changes.pop_front()
    }

    fn control_changed(&mut self, link: Link, ti: usize) {
        let Some(orders) = self.control.orders else {
            return;
        };
        let unit = self.units[ti];
        // A guard handoff still clears scripts, but has no AI choice to draw.
        let roll = (orders == ControlOrders::HouseDecision && self.computer_controlled(ti))
            .then(|| self.scenario_rng.range(1..=100) as u8);
        self.control.changes.push_back(ControlChange {
            controller: link.owner,
            controller_house: link.controller_house,
            controller_side: link.controller_side,
            unit: unit.id,
            side: unit.side,
            roll,
            hp: unit.hp,
            strength: self.unit_max_hp(ti),
        });
    }

    /// Bind special flags on a living unit. Does not change HP or orders.
    pub fn configure_special(&mut self, id: u32, special: Special) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        // The controller owns the clock even with no links. An upgrade or
        // allegiance change can rebind the same controller during a visit.
        if special.infinite {
            self.ensure_overload_clock(id);
        } else if self.agents[i].special.infinite {
            self.control.overload.retain(|clock| clock.owner != id);
        }
        self.agents[i].special = special;
        true
    }

    /// Replace the battle-wide overload table (infinite controllers).
    pub fn set_overload(&mut self, o: Overload) {
        self.control.table = o;
    }

    pub(super) fn begin_grid_visits(&mut self) {
        self.control.changed_grids.clear();
    }

    fn grid_key(&self, ui: usize) -> (u8, Option<u32>) {
        (self.units[ui].side, self.controlling_house(ui))
    }

    pub(super) fn dirty_grid(&mut self, ui: usize) {
        let key = self.grid_key(ui);
        if !self.control.changed_grids.contains(&key) {
            self.control.changed_grids.push(key);
        }
    }

    pub(super) fn visit_grid_site(&mut self, ui: usize) {
        let hp = self.units[ui].hp;
        if self.agents[ui].grid_visit_hp != hp {
            self.dirty_grid(ui);
            self.agents[ui].grid_visit_hp = hp;
        }
    }

    /// Health used for house settlement. A late hit becomes observable on the
    /// building's next visit. If any site has already invalidated the grid,
    /// settlement instead recalculates the entire house at current health.
    pub fn grid_health(&self, ui: usize) -> i32 {
        let hp = self.units[ui].hp;
        let last = self.agents[ui].grid_visit_hp;
        if last > 0
            && hp > 0
            && hp != last
            && !self.control.changed_grids.contains(&self.grid_key(ui))
        {
            last
        } else {
            hp
        }
    }

    /// Update player power. Powered controllers drop links when unpowered.
    pub fn set_control_power(&mut self, powered: bool) {
        self.control.powered = powered;
    }

    /// The campaign host supplies one signed contribution per live building.
    /// Retain the allocation in between steps. House slots need not be dense.
    pub fn begin_house_grid(&mut self) {
        self.control.house_balance.retain_mut(|grid| {
            grid.balance = 0;
            grid.has_load = false;
            grid.blackout.remaining() > 0
        });
    }

    /// Returns the contribution to the combined tactical side's detection grid.
    pub fn add_house_power(&mut self, slot: u32, net: i32) -> i32 {
        let grid = self.control.grid_mut(slot);
        grid.balance += i64::from(net);
        grid.has_load |= net < 0;
        if grid.blackout.remaining() > 0 {
            net.min(0)
        } else {
            net
        }
    }

    /// Each new outage restarts the house timer. Selling or capturing a plant
    /// after infiltration cannot move the outage to another owner.
    pub fn blackout_mission_house(&mut self, slot: u32, side: u8, frames: u32) {
        let grid = self.control.grid_mut(slot);
        grid.side = side;
        grid.blackout.restart(frames);
    }

    /// Once per house visit, independently of how often the grid is rebuilt.
    pub fn advance_mission_blackouts(&mut self) {
        for grid in &mut self.control.house_balance {
            grid.blackout.advance();
        }
    }

    pub fn mission_blacked_out(&self, slot: u32) -> bool {
        self.control
            .grid(slot)
            .is_some_and(|g| g.blackout.remaining() > 0)
    }

    /// Active (tactical side, campaign house, remaining logic steps) in slot order.
    pub fn mission_blackouts(&self) -> impl Iterator<Item = (u8, u32, u32)> + '_ {
        self.control.house_balance.iter().filter_map(|grid| {
            let remaining = grid.blackout.remaining();
            (remaining > 0).then_some((grid.side, grid.slot, remaining))
        })
    }

    /// Whether the mission house that owns `id` covers its power drain. `None`
    /// outside missions and for the player, whose production keeps the balance.
    pub fn mission_grid_online(&self, id: u32) -> Option<bool> {
        self.house_powered(self.index_of(id)?)
    }

    pub(super) fn house_powered(&self, ui: usize) -> Option<bool> {
        let grid = self.control.grid(self.controlling_house(ui)?)?;
        Some(grid.balance >= 0 && (!grid.has_load || grid.blackout.remaining() == 0))
    }

    /// A drained building cannot fire or work, whatever its supply.
    pub(super) fn weapon_powered(&self, ui: usize) -> bool {
        self.supplied(ui)
            && (self.units[ui].kind != KIND_BASE || !self.is_drain_victim(self.units[ui].id))
    }

    /// Both the scenario switch and insufficient grid output can be bypassed by
    /// a charged tower. Power follows the current owner on capture or release.
    pub(super) fn supplied(&self, ui: usize) -> bool {
        if ui >= self.units.len() || ui >= self.agents.len() || self.offline_at(ui) {
            return false;
        }
        let u = self.units[ui];
        if u.kind != KIND_BASE {
            return true;
        }
        let a = &self.agents[ui];
        (!a.special.needs_engineer || a.commissioned)
            && (self.abilities.rows[ui].overpower.has_chargers_to_power_on()
                || self.grid_supplied(ui))
    }

    /// The grid state excludes power provided by the infantry themselves.
    pub(super) fn grid_supplied(&self, ui: usize) -> bool {
        let u = self.units[ui];
        if !self.abilities.rows[ui].turned_on {
            return false;
        }
        if !self.agents[ui].special.powered {
            return true;
        }
        !self.grid_drained(u.side)
            && if u.side == SIDE_PLAYER {
                self.control.powered
            } else {
                self.detector_powered(ui, true)
            }
    }

    /// Active links as `(controller_id, target_id)` in sparse storage order.
    pub fn control_links(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.control.links.iter().map(|l| (l.owner, l.target))
    }

    /// Current ownership alone cannot distinguish links with different
    /// release destinations, acquisition order or impending damage.
    pub(super) fn stamp_control(&self, stamp: &mut super::SyncStamp) {
        self.stamp_parasites(stamp);
        self.stamp_drains(stamp);
        let c = &self.control;
        if c.links.is_empty()
            && c.permanent.is_empty()
            && c.overload.is_empty()
            && c.sparks.is_empty()
            && c.changes.is_empty()
        {
            return;
        }
        stamp.word(c.links.len() as u32);
        for link in &c.links {
            stamp.word(link.owner);
            stamp.word(link.target);
            stamp.word(u32::from(link.original_side));
            stamp.optional(link.original_house.map(|(id, _)| id));
            if let Some((_, side)) = link.original_house {
                stamp.word(u32::from(side));
            }
            stamp.optional(link.controller_house);
            stamp.word(u32::from(link.controller_side));
        }
        stamp.word(c.permanent.len() as u32);
        for &id in c.permanent.keys() {
            stamp.word(id);
        }
        stamp.word(c.overload.len() as u32);
        for clock in &c.overload {
            stamp.word(clock.owner);
            stamp.word(clock.countdown);
        }
        if !c.sparks.is_empty() {
            stamp.word(c.sparks.len() as u32);
            for system in &c.sparks {
                system.stamp(stamp);
            }
        }
        stamp.word(c.changes.len() as u32);
        for change in &c.changes {
            stamp.word(change.controller);
            stamp.optional(change.controller_house);
            stamp.word(u32::from(change.controller_side));
            stamp.word(change.unit);
            stamp.word(u32::from(change.side));
            stamp.optional(change.roll.map(u32::from));
            stamp.word(change.hp as u32);
            stamp.word(change.strength as u32);
        }
    }

    pub fn control_load(&self, id: u32) -> Option<ControlLoad> {
        let i = self.index_of(id)?;
        let special = self.agents[i].special;
        if self.units[i].hp <= 0 || special.capacity == 0 {
            return None;
        }
        let held = self.link_count(id);
        let capacity = special.capacity as usize;
        let overloaded = special.infinite && held > capacity;
        let flashing = overloaded
            && self
                .control
                .overload
                .iter()
                .any(|clock| clock.owner == id && clock.flash > 0);
        Some(ControlLoad {
            held,
            capacity,
            overloaded,
            flashing,
        })
    }

    pub fn permanent_control(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.control
            .permanent
            .iter()
            .map(|(&id, &start)| (id, self.tick.saturating_sub(start)))
    }

    pub fn timed_control_links(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        self.control.links.iter().map(|l| {
            let age = self
                .impact_age(l.ring)
                .unwrap_or_else(|| self.tick.saturating_sub(l.started));
            (l.owner, l.target, age)
        })
    }

    /// A looping clip lives exactly as long as its capture link.
    pub fn set_control_ring_clock(&mut self, frame_ticks: u32) {
        self.control.ring_frame_ticks = frame_ticks;
    }

    pub(super) fn control_ring_live(&self, slot: u64) -> bool {
        // Both links and their clocks are appended in capture order.
        self.control
            .links
            .binary_search_by_key(&slot, |l| l.ring)
            .is_ok()
    }

    /// Whether `id` is currently under a temporary mind-control link.
    pub fn is_controlled(&self, id: u32) -> bool {
        self.control.links.iter().any(|l| l.target == id)
    }

    /// Both kinds of captive and a controller with live links are excluded
    /// from new links, transport boarding and garrison admission.
    pub(super) fn engaged_in_control(&self, id: u32) -> bool {
        self.control.permanent.contains_key(&id)
            || self
                .control
                .links
                .iter()
                .any(|l| l.owner == id || l.target == id)
    }

    /// Whether attacker index `ai` may mind-control target index `ti` (range ignored).
    pub(super) fn control_eligible(&self, ai: usize, ti: usize) -> bool {
        if ai >= self.units.len() || ti >= self.units.len() || ai == ti {
            return false;
        }
        let attacker = self.units[ai];
        let target = self.units[ti];
        if attacker.hp <= 0 || target.hp <= 0 {
            return false;
        }
        let special = self.agents[ai].special;
        if special.capacity == 0 {
            return false;
        }
        // Power belongs to the tower's current house.
        if special.powered && !self.weapon_powered(ai) {
            return false;
        }
        // Nested control: a controlled unit cannot itself acquire.
        if self.is_controlled(attacker.id) {
            return false;
        }
        if !self.valid_control_target(attacker.side, self.controlling_house(ai), ti) {
            return false;
        }
        if self.agents[ai].spec.is_some() {
            if !self.primary_can_hit_target(ai, ti) {
                return false;
            }
        } else if target.kind == KIND_BASE {
            return false;
        }
        special.infinite
            || special.capacity == 1
            || self.link_count(attacker.id) < (special.capacity as usize)
    }

    fn valid_control_target(&self, side: u8, house: Option<u32>, ti: usize) -> bool {
        let target = self.units[ti];
        // Guard and ordinary orders require a hostile contact. A forced
        // designation can name an allied house, but never our own unit.
        let same_owner = match (house, self.controlling_house(ti)) {
            (None, None) => side == target.side,
            (a, b) => a == b,
        };
        if target.hp <= 0
            || self.agents[ti].special.immune
            || same_owner
            || self.engaged_in_control(target.id)
            || self.bunker_vehicle_link(ti).is_some()
        {
            return false;
        }
        if self.agents[ti].mobility == MOBILITY_FLY {
            return false;
        }
        // A loaded vehicle remains a valid target. The occupants are
        // not independent targets, and do not change house with its hull.
        if self.status_invulnerable(target.id)
            || (target.kind == KIND_BASE && self.carrier_has_cargo(target.id))
        {
            return false;
        }
        // Unfinished kind-2 (buildup window) cannot be mind-controlled; ready clears the gate.
        if self.building_up(ti) {
            return false;
        }
        true
    }

    /// Passive acquisition uses the passenger's own manager and allegiance.
    pub(in crate::battle) fn rider_can_control(
        &self,
        id: u32,
        side: u8,
        house: Option<u32>,
        agent: &Agent,
        ti: usize,
    ) -> bool {
        let special = agent.special;
        !self.is_controlled(id)
            && (special.infinite || self.link_count(id) < (special.capacity as usize))
            && self.valid_control_target(side, house, ti)
            && self.control_primary_hits(agent, ti)
    }

    /// Whether mind-controller `ai` may auto-acquire a new victim.
    /// False when capacity is 0, or finite slots are already full (single- or multi-slot).
    /// Infinite controllers never fill; manual single-slot attack may still retarget via fire.
    pub(super) fn control_can_auto_acquire(&self, ai: usize) -> bool {
        if ai >= self.units.len() {
            return false;
        }
        let special = self.agents[ai].special;
        if special.capacity == 0 {
            return false;
        }
        if special.infinite {
            return true;
        }
        let held = self.link_count(self.units[ai].id);
        held < (special.capacity as usize)
    }

    /// Direct warhead effects have no preceding launch visit.
    pub(super) fn control_fire(&mut self, ai: usize, ti: usize) -> bool {
        self.control_contact(ai, ti, false)
    }

    /// Revalidate the target at contact. A launched weapon has already
    /// disclosed the shot and rearmed, and may have received a new order.
    pub(super) fn control_contact(&mut self, ai: usize, ti: usize, launched: bool) -> bool {
        if !self.control_eligible(ai, ti) {
            return false;
        }
        let owner_id = self.units[ai].id;
        let special = self.agents[ai].special;
        let new_side = self.units[ai].side;
        let house = self.controlling_house(ai);
        if !launched {
            self.disclose_fire(ai, ti, self.agents[ai].ballistics[0].concealed_fire);
            self.agents[ai].order = Order::Idle;
            self.agents[ai].retaliate = false;
            self.clear_maneuver(ai);
            self.agents[ai].cooldown = self.primary_rof(ai);
        }
        self.transfer_control(owner_id, new_side, house, special.capacity, ti);
        true
    }

    pub(in crate::battle) fn transfer_control(
        &mut self,
        owner_id: u32,
        new_side: u8,
        controller_house: Option<u32>,
        capacity: u32,
        ti: usize,
    ) {
        // Infinite acquisition permits another shot. A single slot still
        // replaces its previous occupant only when a valid hit arrives.
        if capacity == 1 {
            self.release_owner_links(owner_id);
        }
        let target_id = self.units[ti].id;
        let original_side = self.units[ti].side;
        let link = Link {
            started: self.tick,
            ring: self.admit_control_ring(self.control.ring_frame_ticks),
            owner: owner_id,
            target: target_id,
            original_side,
            original_house: self.agents[ti].house,
            controller_house,
            controller_side: new_side,
        };
        self.switch_control(
            ti,
            new_side,
            link.controller_house.map(|slot| (slot, new_side)),
        );

        self.emit_visual(
            ti,
            super::CombatVisualKind::ControlTaken {
                previous_side: original_side,
            },
        );
        self.record_campaign_event(super::CampaignEvent::Controlled {
            target: target_id,
            controller: owner_id,
            controller_house: link.controller_house,
        });
        self.control.links.push(link);
        self.control_changed(link, ti);
    }

    /// Advance infinite-controller overload clocks and apply table damage.
    /// Empty overload list is O(1). Controller death restores victims the same tick.
    /// Always ends with [`Battle::tick_status`] so hit-status clocks advance every tick.
    pub(super) fn tick_control(&mut self) {
        if !self.control.overload.is_empty() {
            self.tick_overload_clocks();
        }
        self.tick_status();
    }

    fn tick_overload_clocks(&mut self) {
        let mut i = 0;
        while i < self.control.overload.len() {
            let owner = self.control.overload[i].owner;
            let Some(ai) = self.index_of(owner) else {
                self.control.overload.remove(i);
                continue;
            };
            if self.units[ai].hp <= 0 || !self.agents[ai].special.infinite {
                self.control.overload.remove(i);
                continue;
            }
            let clock = &mut self.control.overload[i];
            clock.advance_roll();
            clock.flash = clock.flash.saturating_sub(1);
            if clock.countdown > 0 {
                clock.countdown -= 1;
                i += 1;
                continue;
            }
            let (index, band) = self.control.table.band(self.link_count(owner));
            let clock = &mut self.control.overload[i];
            clock.countdown = band.frames;
            let raw = band.damage;
            if raw == 0 {
                clock.warned = false;
                i += 1;
                continue;
            }
            clock.flash = 10;
            let warn = !clock.warned;
            clock.warned = true;
            let (position, _) = self.surface_position_at(ai);
            self.overload_damage(ai, raw);
            let lethal = self.units[ai].hp <= 0;
            if lethal {
                self.release_owner_links(owner);
                self.control.overload.remove(i);
                self.combat_fell(ai, 0);
            }
            if warn {
                self.emit_visual(ai, super::CombatVisualKind::ControlOverload);
            }
            self.emit_overload_sparks(position);
            if lethal {
                continue;
            }
            if index > 0 {
                let sign = if self.scenario_rng.range(0..=100) < 50 {
                    -1
                } else {
                    1
                };
                self.control.overload[i].rate = sign * if index == 1 { 15 } else { 30 };
            }
            i += 1;
        }
    }

    /// Only infinite controllers have the extra sideways suspension state.
    pub fn overload_roll_mrad_at(&self, ui: usize) -> i16 {
        if !self.agents.get(ui).is_some_and(|a| a.special.infinite) {
            return 0;
        }
        let id = self.units[ui].id;
        self.control
            .overload
            .iter()
            .find(|clock| clock.owner == id)
            .map_or(0, |clock| clock.roll)
    }

    /// Detach scenario units from the mind-control graph without HP damage.
    /// First drops links where `ids` are targets (no side restore — caller takes over).
    /// Outgoing links restore the other victims while live controllers keep their clock.
    pub(super) fn detach_scenario_control(&mut self, ids: &[u32]) {
        if ids.is_empty() || self.control.links.is_empty() {
            return;
        }
        self.control.links.retain(|l| !ids.contains(&l.target));
        // Phase 2: release outgoing control and restore remaining victims.
        for &id in ids {
            if self.is_controlling(id) {
                self.release_owner_links(id);
            }
        }
    }

    /// A permanent takeover first returns a captive to its previous owner.
    pub(super) fn release_controlled_target(&mut self, id: u32) {
        if let Some(i) = self.control.links.iter().position(|link| link.target == id) {
            let link = self.control.links.remove(i);
            self.restore_victim(link);
        }
    }

    /// A reactor stores the original owner with the passenger. The controller
    /// keeps its slot until the normal link sweep sees the completed boarding.
    pub(super) fn restore_reactor_passenger(&mut self, id: u32) {
        if let Some(&link) = self.control.links.iter().find(|link| link.target == id) {
            self.restore_victim(link);
        }
    }

    /// Drop invalid links in reverse capture order. A change to a victim's
    /// house by another rule supersedes the recorded temporary owner.
    pub(super) fn release_lost_control(&mut self) {
        for i in (0..self.control.links.len()).rev() {
            let link = self.control.links[i];
            if !self.index_of(link.target).is_some_and(|ti| {
                self.units[ti].hp > 0
                    && self.units[ti].side == link.controller_side
                    && self.controlling_house(ti) == link.controller_house
            }) {
                self.control.links.remove(i);
                continue;
            }
            let live = if let Some(ai) = self.index_of(link.owner) {
                self.units[ai].hp > 0
                    && self.units[ai].side == link.controller_side
                    && self.controlling_house(ai) == link.controller_house
                    && (!self.agents[ai].special.powered || self.weapon_powered(ai))
            } else {
                self.transport
                    .open_rider(link.owner)
                    .is_some_and(|(slot, carrier, side)| {
                        side == link.controller_side
                            && self.owner_slot(side, self.transport.rider_combat(slot).1.house)
                                == link.controller_house
                            && self.index_of(carrier).is_some_and(|c| self.units[c].hp > 0)
                    })
            };
            if !live {
                self.control.links.remove(i);
                self.restore_victim(link);
            }
        }
    }

    fn is_controlling(&self, id: u32) -> bool {
        self.control.links.iter().any(|l| l.owner == id)
    }

    fn link_count(&self, owner: u32) -> usize {
        self.control
            .links
            .iter()
            .filter(|l| l.owner == owner)
            .count()
    }

    fn carrier_has_cargo(&self, carrier_id: u32) -> bool {
        self.passengers_of(carrier_id).next().is_some()
    }

    pub(super) fn primary_can_hit_target(&self, ai: usize, ti: usize) -> bool {
        self.control_primary_hits(&self.agents[ai], ti)
    }

    fn control_primary_hits(&self, attacker: &Agent, ti: usize) -> bool {
        let Some(spec) = attacker.spec.as_ref() else {
            return false;
        };
        let air = self.air_target(ti);
        let armor = self.agents[ti].spec.map_or(0, |s| s.armor);
        let pref = self.agent_weapon_preference(attacker, ti, air);
        // A secondary weapon selected by the surface rules cannot capture.
        matches!(
            select_weapon_pref(spec, air, armor, pref, attacker.naval.promoted),
            Some((0, _))
        )
    }

    fn primary_rof(&self, ai: usize) -> u16 {
        match self.agents[ai].spec.as_ref() {
            Some(spec) => primary_weapon(spec).rof,
            None => kind_stats(self.units[ai].kind).cooldown,
        }
    }

    fn ensure_overload_clock(&mut self, owner: u32) {
        if self.control.overload.iter().any(|c| c.owner == owner) {
            return;
        }
        self.control.overload.push(OverloadClock {
            owner,
            countdown: OVERLOAD_FIRST_CHECK_FRAMES,
            flash: 0,
            warned: false,
            roll: 0,
            rate: 0,
        });
    }

    fn release_owner_links(&mut self, owner: u32) {
        for i in (0..self.control.links.len()).rev() {
            if self.control.links[i].owner != owner {
                continue;
            }
            let link = self.control.links.remove(i);
            self.restore_victim(link);
        }
    }

    fn restore_victim(&mut self, link: Link) {
        let Some(ti) = self.index_of(link.target) else {
            return;
        };
        if self.units[ti].hp <= 0 {
            return;
        }
        // Explicit skirmish: if the recorded owner already lost, park as neutral.
        let side = if self.skirmish_configured() && self.skirmish_eliminated(link.original_side) {
            SIDE_NEUTRAL
        } else {
            link.original_side
        };
        self.emit_visual(ti, super::CombatVisualKind::ControlReleased);
        self.switch_control(ti, side, link.original_house);
        self.record_campaign_event(super::CampaignEvent::OwnerChanged { id: link.target });
        self.control_changed(link, ti);
    }

    pub(super) fn switch_control(&mut self, ti: usize, side: u8, house: Option<(u32, u8)>) {
        let id = self.units[ti].id;
        self.cancel_unit_orders(&[id]);
        self.clear_carrier_orders(id);
        self.cancel_capture(&[id]);
        self.cancel_garrison(&[id]);
        self.cancel_entry(&[id]);
        if self.units[ti].kind == super::KIND_BASE {
            self.set_auto_repair(id, false);
        }
        self.transfer_owner(ti, side, house);
        let agent = &mut self.agents[ti];
        agent.order = Order::Idle;
        agent.explicit_fire = None;
        agent.retaliate = false;
        agent.sleeping = false;
        agent.hunting = false;
        agent.firing_goal = None;
        // Clear the scheduled discharge and pending contact but retain the
        // guard deadline if the new owner leaves the unit on watch.
        agent.scan.ordered();
        // Discard the old target's remaining rounds. Keep the actual timer
        // from the last shot, without charging another full reload.
        agent.burst = Default::default();
        self.clear_maneuver(ti);
    }
}

#[cfg(test)]
mod overload_tests;

#[cfg(test)]
mod tests;
