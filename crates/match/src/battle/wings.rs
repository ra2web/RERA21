//! Carrier wing sortie queue: launch, ammo via real shots, return, dock, reload, regen.
//! Hangar is a compact queue — sortie pops the front pad (takeoff frees a slot),
//! dock appends at the rear (return reclaim). Zero-ammo head blocks later pads.
//! Recovered deck aircraft occupy their berth throughout independent servicing.
//! Host loss starts crash descent on live craft (sim `begin_crash`); missile
//! pause/tilt/raise live on craft via `begin_missile_stage`.

mod stamp;

use std::collections::{BTreeMap, HashMap, VecDeque, btree_map::Entry};

use rera21_sim::battle::{AirLaunch, Battle, MOBILITY_FLY, Unit};

use super::live::LiveBattle;
use super::{UnitMeta, advance_next_id, configure_techno};
use crate::rules::{Rules, WingRules};

/// Non-deck sorties use their own target and landing refresh.
const TARGET_REFRESH: u32 = 8;
/// The hangar visits its bays before accepting pending designations.
/// A new order is therefore eligible on the following service visit.
const HANGAR_VISIT: u32 = 10;
const LAUNCH_SPACING: u32 = 2 * HANGAR_VISIT;

fn hangar_visit(tick: u32) -> u32 {
    tick.saturating_sub(1)
        .div_ceil(HANGAR_VISIT)
        .saturating_mul(HANGAR_VISIT)
        .saturating_add(1)
}

fn first_launch_visit(tick: u32) -> u32 {
    hangar_visit(tick.saturating_add(1)).saturating_add(HANGAR_VISIT)
}

/// A deck transition is recorded only after the corresponding berth changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeckEvent {
    Launch(u32),
    Recovery(u32),
}

/// Per-session wing lifecycle. Caller runs this immediately after each `Battle::tick`.
#[derive(Default)]
pub(super) struct Wings {
    /// Living carriers keyed by host id (BTree for stable launch / scan order).
    carriers: BTreeMap<u32, Carrier>,
    strikes: BTreeMap<u32, Strike>,
    /// Reused when different firing phases interleave their launchers.
    discharged: Vec<u32>,
    /// Successful launches, in spawn order. Drained before the next sim step.
    pub(super) launched: Vec<u32>,
    pub(super) deck: Vec<DeckEvent>,
    /// Explicit scripted removals can outlive the carrier.
    crashing: Vec<u32>,
    /// Test-only launch injection (combat `air_launches` remain the production path).
    #[cfg(test)]
    test_launches: Vec<AirLaunch>,
}

struct Strike {
    /// Cancelling a designation does not release the airborne team.
    target: Option<u32>,
    edge: (i32, i32),
    planes: Vec<u32>,
    /// The last aircraft to leave starts the same-target recharge.
    returned_at: u32,
}

impl Strike {
    fn recall(&mut self, battle: &mut Battle) {
        self.target = None;
        // A team that already spent a load cannot split into two attacks.
        let empty = self
            .planes
            .iter()
            .any(|&id| matches!(battle.aircraft_ammo(id), Some((0, _))));
        for &id in &self.planes {
            battle.recall_airstrike(id, self.edge, empty);
        }
    }

    fn advance(
        &mut self,
        battle: &mut Battle,
        meta: &mut HashMap<u32, UnitMeta>,
        host: u32,
    ) -> bool {
        let active = !self.planes.is_empty();
        self.planes.retain(|&id| {
            let alive = unit_alive(battle, id);
            if !alive || battle.airstrike_exited(id) {
                if alive {
                    battle.dock_sorties(&[id]);
                }
                meta.remove(&id);
                return false;
            }
            if battle.airstrike_run_complete(id) {
                battle.withdraw_airstrike(id, self.edge);
            }
            true
        });
        if active && self.planes.is_empty() {
            self.returned_at = battle.tick_count();
        }
        if let Some(target) = self.target
            && (!battle.wing_order_active(host, target)
                || !host_usable(battle, host)
                || !target_attackable(battle, host, target))
        {
            self.recall(battle);
        }
        self.target.is_some() || !self.planes.is_empty()
    }

    /// Only a fresh flare can reassign an airborne team. Keep its airframes,
    /// ammunition, velocity and position while steering to the new approach.
    fn retask(&mut self, battle: &mut Battle, host: u32, target: u32) {
        let Some((&first, rest)) = self.planes.split_first() else {
            return;
        };
        let Some((ammo, _)) = battle.aircraft_ammo(first) else {
            self.recall(battle);
            return;
        };
        // An empty team keeps the designation while awaiting replacement.
        // A rejected assignment must not leave a marker or a partial attack.
        if rest
            .iter()
            .any(|&id| battle.aircraft_ammo(id).map(|a| a.0) != Some(ammo))
            || (ammo != 0
                && !self
                    .planes
                    .iter()
                    .all(|&id| battle.redirect_airstrike(id, host, target)))
        {
            self.recall(battle);
            return;
        }
        self.target = Some(target);
    }
}

struct Carrier {
    aircraft: String,
    alternate: bool,
    ammo_max: u16,
    flight_level: u32,
    next_launch: Option<u32>,
    /// A standing designation survives rearming, but not a stop order.
    assigned: bool,
    /// Ready times in recovery order. Servicing aircraft count toward
    /// the hull's docked count but cannot be dispatched yet.
    servicing: VecDeque<u32>,
    reload: u16,
    regen: u16,
    /// Host-shared hangar reload countdown; `None` while empty.
    next_reload: Option<u16>,
    /// Docked hangar queue ammo (index 0 = sortie head).
    hangar: VecDeque<u16>,
    air: Vec<Airborne>,
    regen_left: Vec<u16>,
    capacity: usize,
    /// Latest AirLaunch target for refresh / validity checks.
    target: u32,
}

#[derive(Clone, Copy, Debug)]
struct Airborne {
    craft: u32,
    ammo: u16,
    /// Actual carrier cell targeted by the current return order.
    return_to: Option<(i32, i32)>,
    returning: bool,
    last_refresh: u32,
    /// True while pause/tilt/raise staging blocks Attack.
    staging: bool,
    on_deck: bool,
    /// Remaining discharges of this magazine’s strafing pass.
    pass_left: u8,
    pass_size: u8,
}

impl Airborne {
    /// A lost target ends a pass that has already released ordnance. A
    /// recall before the first release leaves the entire magazine available.
    fn abandon_pass(&mut self, battle: &mut Battle) {
        if self.pass_left < self.pass_size {
            self.pass_left = self.pass_size;
            self.ammo = self.ammo.saturating_sub(1);
            let _ = battle.spend_craft_ammo(self.craft, 1);
        }
    }
}

impl Wings {
    /// Resolve pending orders before aircraft move or release ordnance.
    /// Weapons and completed berth transfers still settle after combat.
    pub(super) fn refresh_formations(&mut self, battle: &mut Battle) {
        for (&host, call) in &mut self.strikes {
            if let Some(target) = call.target
                && !battle.wing_order_active(host, target)
            {
                call.recall(battle);
            }
        }
        let tick = battle.tick_count();
        if self.carriers.is_empty() || hangar_visit(tick) != tick {
            return;
        }
        for (&host, carrier) in &self.carriers {
            if carrier.flight_level == 0
                || !carrier.assigned
                || !carrier.air.iter().any(|a| a.on_deck && !a.returning)
                || !host_usable(battle, host)
            {
                continue;
            }
            let target = battle
                .wing_redirect(host, carrier.target)
                .unwrap_or(carrier.target);
            if !battle.wing_order_active(host, target) || !target_attackable(battle, host, target) {
                continue;
            }
            for slot in &carrier.air {
                if slot.on_deck && !slot.returning {
                    battle.resume_deck_formation(slot.craft);
                }
            }
        }
    }

    pub(super) fn designated_targets(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.strikes
            .iter()
            .filter_map(|(&host, call)| call.target.map(|target| (host, target)))
    }

    pub(super) fn strike_tick(
        &mut self,
        battle: &mut Battle,
        rules: Option<&Rules>,
        support: &super::support::Support,
        meta: &mut HashMap<u32, UnitMeta>,
        next_id: &mut u32,
    ) {
        if self.strikes.is_empty() && battle.air_launches().is_empty() {
            return;
        }
        let now = battle.tick_count();
        self.strikes
            .retain(|&host, call| call.advance(battle, meta, host));
        let Some(rules) = rules else { return };
        for i in 0..battle.air_launches().len() {
            let AirLaunch { host, target } = battle.air_launches()[i];
            let Some(wing) = wing_rules(Some(rules), meta, host) else {
                continue;
            };
            let Some(strike) = &wing.strike else { continue };
            let Some(side) = unit_side(battle, host) else {
                continue;
            };
            if target == 0 || !host_usable(battle, host) || !target_attackable(battle, host, target)
            {
                continue;
            }
            let (aircraft, count, recharge) =
                if battle.veteran_level(host) == Some(rera21_sim::battle::VeteranLevel::Elite) {
                    (
                        &strike.elite_aircraft,
                        strike.elite_count,
                        strike.elite_recharge,
                    )
                } else {
                    (&wing.aircraft, wing.count, wing.reload)
                };
            if let Some(call) = self.strikes.get_mut(&host) {
                if !call.planes.is_empty() {
                    if call.target != Some(target) {
                        call.retask(battle, host, target);
                    }
                    continue;
                }
                if call.target == Some(target)
                    && now.saturating_sub(call.returned_at) < u32::from(recharge)
                {
                    continue;
                }
            }
            let Some(plane) = rules.get(aircraft).filter(|p| p.primary.is_some()) else {
                continue;
            };
            let abilities = rules.abilities(plane.index);
            let (initial_ammo, ammo) = abilities
                .filter(|p| p.ammo != 0)
                .map_or((1, 1), |p| (p.initial_ammo, p.ammo));
            let profile = rera21_sim::battle::FixedWingProfile {
                landing: abilities.map_or(Default::default(), |p| {
                    super::abilities::landing(rules, plane, p)
                }),
                attitude: abilities.map_or(Default::default(), |p| p.flight_attitude),
                speed: plane.speed,
                turn_step32: abilities.map_or(0, |p| p.aircraft_turn_step32),
                flight_level: rules.flight_level_of(plane),
                initial_ammo,
                ammo,
                reload_ticks: 0,
                attack_rate_ticks: abilities.map_or(0, |p| p.aircraft_attack_rate_ticks),
                slowdown_distance: abilities.map_or(0, |p| p.aircraft_slowdown_distance),
            };
            let edge = battle
                .airstrike_edge(host)
                .unwrap_or_else(|| support.sortie_edge(battle, side));
            let Some(entry) = battle.airstrike_entry(edge) else {
                continue;
            };
            let mut planes = Vec::with_capacity(usize::from(count));
            for _ in 0..count {
                let live = &mut LiveBattle::new(battle, rules, meta, next_id);
                let Some(id) = spawn_craft(live, aircraft, side, entry, Departure::Strike(host))
                else {
                    break;
                };
                if !battle.start_airstrike(id, host, target, profile, planes.is_empty()) {
                    battle.dock_sorties(&[id]);
                    meta.remove(&id);
                    break;
                }
                battle.configure_craft(id, initial_ammo, ammo, plane.naval.crashable);
                self.launched.push(id);
                planes.push(id);
            }
            if !planes.is_empty() {
                self.strikes.insert(
                    host,
                    Strike {
                        target: Some(target),
                        edge,
                        planes,
                        returned_at: 0,
                    },
                );
            }
        }
    }

    /// The hull shows physical deck occupancy, including craft being rearmed.
    /// Before the first launch the hangar is always full.
    pub(super) fn empty_hull(&self, host: u32) -> bool {
        self.carriers
            .get(&host)
            .is_some_and(|c| c.alternate && c.hangar.is_empty() && c.servicing.is_empty())
    }

    pub(super) fn docked(&self, host: u32, wing: &WingRules) -> (usize, usize) {
        // The queue is created on first launch. Before that all berths are occupied.
        match self.carriers.get(&host) {
            Some(carrier) => (
                carrier.hangar.len() + carrier.servicing.len(),
                carrier.capacity,
            ),
            None => {
                let capacity = usize::from(wing.count);
                (capacity, capacity)
            }
        }
    }

    #[cfg(test)]
    fn tick(
        &mut self,
        battle: &mut Battle,
        rules: Option<&Rules>,
        meta: &mut HashMap<u32, UnitMeta>,
        next_id: &mut u32,
    ) {
        self.service(battle, rules, meta, next_id, &Default::default());
    }

    /// Advance reload/regen, honour launch requests, drive airborne craft, dock, and reap.
    pub(super) fn service(
        &mut self,
        battle: &mut Battle,
        rules: Option<&Rules>,
        meta: &mut HashMap<u32, UnitMeta>,
        next_id: &mut u32,
        support: &super::support::Support,
    ) {
        let tick = battle.tick_count();
        #[cfg(test)]
        let has_launch = !battle.air_launches().is_empty() || !self.test_launches.is_empty();
        #[cfg(not(test))]
        let has_launch = !battle.air_launches().is_empty();
        self.deck.clear();
        if !has_launch && self.carriers.is_empty() && self.crashing.is_empty() {
            return;
        }

        self.reap_crashing(battle, meta);
        self.decay_cooldowns();
        self.reap_hosts(battle, meta);

        // Launch requests are Copy and remain immutable for the session
        // phase. Read one at a time; there is no per-tick queue allocation.
        for i in 0..battle.air_launches().len() {
            let launch = battle.air_launches()[i];
            self.handle_launch(battle, rules, meta, next_id, launch, tick);
        }
        #[cfg(test)]
        for launch in core::mem::take(&mut self.test_launches) {
            self.handle_launch(battle, rules, meta, next_id, launch, tick);
        }

        for (&host, carrier) in &mut self.carriers {
            if carrier.assigned
                && let Some(target) = battle.wing_redirect(host, carrier.target)
                && !battle.admitting_wing_order(host)
                && target_attackable(battle, host, target)
            {
                carrier.designate(battle, host, target, tick);
            }
            if carrier.flight_level != 0 && hangar_visit(tick) == tick {
                while carrier.servicing.front().is_some_and(|&due| tick >= due) {
                    carrier.servicing.pop_front();
                    carrier.hangar.push_back(carrier.ammo_max);
                }
                if carrier.assigned
                    && carrier.air.is_empty()
                    && carrier.next_launch.is_none()
                    && !carrier.hangar.is_empty()
                    && battle.wing_can_launch(host, carrier.target)
                {
                    carrier.next_launch = Some(tick.saturating_add(HANGAR_VISIT));
                }
            }
            if carrier.next_launch.is_some_and(|due| tick >= due) {
                let target = carrier.target;
                carrier.next_launch = None;
                if let Some(rules) = rules {
                    let live = &mut LiveBattle::new(battle, rules, meta, next_id);
                    let (launched, deck) = (&mut self.launched, &mut self.deck);
                    Self::dispatch(
                        carrier,
                        launched,
                        deck,
                        live,
                        AirLaunch { host, target },
                        tick,
                    );
                }
            }
        }
        self.drive_airborne(battle, meta, tick, support);
    }

    fn decay_cooldowns(&mut self) {
        for carrier in self.carriers.values_mut() {
            let ammo_max = carrier.ammo_max;
            let reload_rate = carrier.reload;

            // Regen clocks: finished pads append full ammo at hangar rear.
            let before = carrier.regen_left.len();
            carrier.regen_left.retain_mut(|left| {
                *left = left.saturating_sub(1);
                *left > 0
            });
            let restored = before - carrier.regen_left.len();
            carrier
                .hangar
                .extend(std::iter::repeat_n(ammo_max, restored));

            if carrier.flight_level != 0 {
                continue;
            }
            // Non-deck launches retain their shared replenishment cycle.
            if !carrier.hangar.is_empty() {
                let left = {
                    let ticks = carrier.next_reload.get_or_insert(reload_rate);
                    if *ticks > 0 {
                        *ticks = ticks.saturating_sub(1);
                    }
                    *ticks
                };
                if left == 0 {
                    for ammo in &mut carrier.hangar {
                        if *ammo < ammo_max {
                            *ammo += 1;
                        }
                    }
                    carrier.next_reload = Some(reload_rate);
                }
            } else {
                carrier.next_reload = None;
            }
        }
    }

    fn reap_crashing(&mut self, battle: &Battle, meta: &mut HashMap<u32, UnitMeta>) {
        if self.crashing.is_empty() {
            return;
        }
        self.crashing.retain(|&id| {
            let keep = unit_alive(battle, id);
            if !keep {
                meta.remove(&id);
            }
            keep
        });
    }

    fn reap_hosts(&mut self, battle: &mut Battle, meta: &mut HashMap<u32, UnitMeta>) {
        let mut drop_hosts = Vec::new();
        for (&host, carrier) in &self.carriers {
            if host_usable(battle, host) {
                continue;
            }
            // Mother-ship lost: airborne craft crash-descend; dock only if crash refused.
            let mut dock = Vec::new();
            for slot in &carrier.air {
                let craft = slot.craft;
                if !unit_alive(battle, craft) {
                    meta.remove(&craft);
                    continue;
                }
                if battle.is_crashing(craft) {
                    self.crashing.push(craft);
                    continue;
                }
                if battle.begin_crash(craft, 0) {
                    meta.remove(&craft);
                    continue;
                }
                dock.push(craft);
            }
            if !dock.is_empty() {
                battle.dock_sorties(&dock);
                for id in &dock {
                    meta.remove(id);
                }
            }
            drop_hosts.push(host);
        }
        for host in drop_hosts {
            battle.cancel_wing_launch(host);
            self.carriers.remove(&host);
        }
    }

    fn handle_launch(
        &mut self,
        battle: &mut Battle,
        rules: Option<&Rules>,
        meta: &mut HashMap<u32, UnitMeta>,
        next_id: &mut u32,
        launch: AirLaunch,
        tick: u32,
    ) {
        if !host_usable(battle, launch.host) {
            return;
        }
        if let Entry::Vacant(slot) = self.carriers.entry(launch.host) {
            let Some(wing) = wing_rules(rules, meta, launch.host) else {
                return;
            };
            let Some(mut carrier) = Carrier::from_wing(wing, launch.target) else {
                return;
            };
            if let Some(catalog) = rules
                && let Some(plane) = catalog.get(&carrier.aircraft)
            {
                carrier.flight_level = u32::from(catalog.flight_level_of(plane));
            }
            let _ = battle.configure_wing(launch.host, wing.slots);
            slot.insert(carrier);
        }
        let Some(carrier) = self.carriers.get_mut(&launch.host) else {
            return;
        };
        carrier.designate(battle, launch.host, launch.target, tick);
        if carrier.next_launch.is_none() {
            if carrier.flight_level == 0 {
                if let Some(rules) = rules {
                    let live = &mut LiveBattle::new(battle, rules, meta, next_id);
                    let (launched, deck) = (&mut self.launched, &mut self.deck);
                    Self::dispatch(carrier, launched, deck, live, launch, tick);
                }
            } else if carrier.air.is_empty() && carrier.hangar.front().is_some_and(|&a| a != 0) {
                carrier.next_launch = Some(first_launch_visit(tick));
            }
        }
    }

    fn dispatch(
        carrier: &mut Carrier,
        launched: &mut Vec<u32>,
        deck: &mut Vec<DeckEvent>,
        live: &mut LiveBattle<'_>,
        launch: AirLaunch,
        tick: u32,
    ) {
        // Hangar queue: front is head; zero ammo does not skip past it.
        if carrier.hangar.front().copied().unwrap_or(0) == 0
            || !target_attackable(live.battle, launch.host, launch.target)
            || (carrier.flight_level != 0
                && !live.battle.wing_can_launch(launch.host, launch.target))
        {
            return;
        }

        let Some(host_pos) = unit_pos(live.battle, launch.host) else {
            return;
        };
        let Some(side) = unit_side(live.battle, launch.host) else {
            return;
        };
        let aircraft = &carrier.aircraft;
        let ammo_max = carrier.ammo_max;
        let catalog = live.rules;
        let Some(plane) = catalog.get(aircraft) else {
            return;
        };
        carrier.flight_level = u32::from(catalog.flight_level_of(plane));
        let ability = catalog.abilities(plane.index);
        let flight = rera21_sim::battle::FixedWingProfile {
            landing: Default::default(),
            attitude: ability.map_or(Default::default(), |p| p.flight_attitude),
            speed: plane.speed,
            turn_step32: ability.map_or(0, |a| a.aircraft_turn_step32),
            flight_level: catalog.flight_level_of(plane),
            slowdown_distance: ability.map_or(0, |a| a.aircraft_slowdown_distance),
            attack_rate_ticks: ability.map_or(0, |a| a.aircraft_attack_rate_ticks),
            initial_ammo: 0,
            ammo: 0,
            reload_ticks: 0,
        };

        // Low-turn aircraft projectiles strafe. One ammo buys a pass,
        // not a single depth charge. Guided anti-ship missiles fire once.
        let pass_size = plane
            .primary
            .as_ref()
            .map_or(1, |gun| if gun.ballistics.turn == 1 { 5 } else { 1 });
        let stage = catalog.missile_staging_for(aircraft);
        let departure = if flight.flight_level > 0 && stage.is_none() {
            Departure::Deck(launch.host)
        } else {
            Departure::Free
        };

        // Commit the head only after a successful launch. Retrying a rejected
        // order here would attempt the same aircraft forever in a single tick.
        while let Some(ammo) = carrier.hangar.front().copied().filter(|&a| a > 0) {
            let Some(craft) = spawn_craft(live, aircraft, side, host_pos, departure) else {
                break;
            };
            // Bind before Attack so a failed engage still has sortie_home for dock.
            if !live.battle.bind_sortie(craft, launch.host) {
                live.meta.remove(&craft);
                break;
            }
            let pad_ammo = ammo.clamp(1, ammo_max);
            let _ = live
                .battle
                .configure_craft(craft, pad_ammo, ammo_max, plane.naval.crashable);
            // MissileSpawn craft: pause → tilt → optional raise before Attack.
            let staging = if let Some((pause, tilt, raise)) = stage {
                live.battle.begin_missile_stage(craft, pause, tilt, raise)
            } else {
                false
            };
            let on_deck = !staging && carrier.flight_level > 0;
            if on_deck {
                if !live.battle.start_deck_flight(craft, flight) {
                    live.battle.dock_sorties(&[craft]);
                    live.meta.remove(&craft);
                    break;
                }
            } else if !staging
                && (!live.battle.sortie_may_takeoff(craft)
                    || !live.battle.sortie_attack(craft, launch.host, launch.target))
            {
                live.battle.dock_sorties(&[craft]);
                live.meta.remove(&craft);
                break;
            }
            carrier.hangar.pop_front();
            launched.push(craft);
            if !staging {
                deck.push(DeckEvent::Launch(launch.host));
            }
            carrier.air.push(Airborne {
                craft,
                ammo: pad_ammo,
                return_to: None,
                returning: false,
                last_refresh: tick,
                staging,
                on_deck,
                pass_left: pass_size,
                pass_size,
            });
            if on_deck {
                carrier.next_launch = carrier.following_launch(tick);
                break;
            }
        }
    }

    fn drive_airborne(
        &mut self,
        battle: &mut Battle,
        meta: &mut HashMap<u32, UnitMeta>,
        tick: u32,
        support: &super::support::Support,
    ) {
        if self.carriers.is_empty() {
            return;
        }
        if self.carriers.values().any(|c| !c.air.is_empty()) {
            index_discharges(&mut self.discharged, battle.shots());
        }

        for (&host, carrier) in &mut self.carriers {
            let target = carrier.target;
            let regen = carrier.regen;
            let ammo_max = carrier.ammo_max;
            let host_pos = unit_pos(battle, host);
            let host_ok = host_usable(battle, host);
            let deck = carrier.flight_level != 0;
            let service = deck && hangar_visit(tick) == tick;
            let legal = target_attackable(battle, host, target);
            // The host can already show a new attack while the hangar
            // still owns its last valid assignment. This is not a recall.
            let target_ok = legal
                && (!deck
                    || battle.wing_order_active(host, target)
                    || (battle.admitting_wing_order(host)
                        && battle.wing_redirect(host, target).is_some()));
            // Stop cancels the pending launch immediately. Aircraft already
            // in the air collect the recall at the next hangar visit. Loss
            // of a target or permission to engage still invalidates it now.
            let recall_due = !legal || (!target_ok && service);
            if !target_ok && carrier.assigned {
                carrier.assigned = false;
                carrier.next_launch = None;
                battle.cancel_wing_launch(host);
            }

            let mut dock_ids = Vec::new();
            let mut clear_meta = Vec::new();
            let mut regenerate = 0usize;
            let mut keep_len = 0usize;

            for i in 0..carrier.air.len() {
                let mut slot = carrier.air[i];
                let craft_id = slot.craft;

                if !unit_alive(battle, craft_id) || battle.is_controlled(craft_id) {
                    if unit_alive(battle, craft_id) {
                        dock_ids.push(craft_id);
                    }
                    clear_meta.push(craft_id);
                    regenerate += 1;
                    continue;
                }
                if !host_ok {
                    dock_ids.push(craft_id);
                    clear_meta.push(craft_id);
                    regenerate += 1;
                    continue;
                }

                if battle.is_crashing(craft_id) {
                    // Crash descent owns the craft; drop from hangar tracking.
                    clear_meta.push(craft_id);
                    regenerate += 1;
                    continue;
                }

                // Finish missile staging → first Attack.
                if slot.staging {
                    if battle.missile_ready(craft_id) {
                        let _ = battle.clear_missile_stage(craft_id);
                        slot.staging = false;
                        if battle.sortie_may_takeoff(craft_id)
                            && battle.sortie_attack(craft_id, host, target)
                        {
                            slot.last_refresh = tick;
                        } else {
                            slot.returning = true;
                            if battle.sortie_return(craft_id) {
                                slot.return_to = host_pos;
                                slot.last_refresh = tick;
                            }
                        }
                    }
                    carrier.air[keep_len] = slot;
                    keep_len += 1;
                    continue;
                }

                if !target_ok {
                    slot.on_deck = false;
                }
                if slot.on_deck && !slot.returning {
                    // The remaining flight receives its last formation
                    // waypoint on the same visit as the final launch.
                    if tick != slot.last_refresh && service {
                        battle.assemble_deck_flight(craft_id);
                    }
                    if carrier.next_launch.is_some() {
                        carrier.air[keep_len] = slot;
                        keep_len += 1;
                        continue;
                    }
                    slot.on_deck = false;
                    slot.returning = !battle.sortie_attack(craft_id, host, target);
                    slot.last_refresh = tick;
                }
                let n = shots_from_count(battle.shots(), &self.discharged, craft_id);
                if n > 0 {
                    let size = u32::from(slot.pass_size);
                    let discharged = size - u32::from(slot.pass_left) + n;
                    slot.pass_left = (size - discharged % size) as u8;
                    let spent = (discharged / size).min(u32::from(slot.ammo)) as u16;
                    if spent != 0 {
                        slot.ammo -= spent;
                        let _ = battle.spend_craft_ammo(craft_id, spent);
                    }
                }

                let refresh = if deck {
                    service && tick != slot.last_refresh
                } else {
                    tick.saturating_sub(slot.last_refresh) >= TARGET_REFRESH
                };
                // A recall can be superseded until the berth actually takes
                // the aircraft. Charge this step's shots before deciding
                // whether the returning crew can accept another attack.
                if slot.ammo == 0 || recall_due {
                    slot.returning = true;
                } else if refresh && (!slot.returning || (deck && carrier.assigned)) {
                    slot.last_refresh = tick;
                    slot.returning = !battle.sortie_may_takeoff(craft_id)
                        || !battle.sortie_attack(craft_id, host, target);
                    if !slot.returning {
                        slot.return_to = None;
                    }
                }

                if slot.returning
                    && let (Some((hx, hy)), Some((cx, cy))) = (host_pos, unit_pos(battle, craft_id))
                {
                    let over_deck = if carrier.flight_level != 0 {
                        // An exhausted aircraft first gets its normal departure
                        // route. The hangar takes it back at the next service.
                        if target_ok
                            && battle.deck_needs_egress(craft_id)
                            && let Some(side) = unit_side(battle, host)
                        {
                            let edge = support.sortie_edge(battle, side);
                            let recall = hangar_visit(tick.saturating_add(1));
                            battle.route_deck_egress(craft_id, edge, recall);
                        }
                        // Touchdown leaves the aircraft in the world until the
                        // hangar services its berth. Only then can the hull
                        // show a parked aircraft and begin rearming it.
                        let docked = battle.recover_deck_flight(craft_id);
                        if !legal {
                            // Take the direct return route before closing an
                            // interrupted pass. Only a completed run flies on.
                            slot.abandon_pass(battle);
                        }
                        docked && service
                    } else {
                        chebyshev(hx, hy, cx, cy) <= 1
                    };
                    if over_deck {
                        dock_ids.push(craft_id);
                        clear_meta.push(craft_id);
                        carrier.recover(slot, tick);
                        self.deck.push(DeckEvent::Recovery(host));
                        continue;
                    }
                    // No remote docking or replacement of a living aircraft.
                    // Keep an active route intact while the pad remains still.
                    let needs_order = carrier.flight_level == 0
                        && (slot.return_to != host_pos || (refresh && battle.order_idle(craft_id)));
                    if needs_order && battle.sortie_land(craft_id, hx, hy) {
                        slot.return_to = host_pos;
                        slot.last_refresh = tick;
                    }
                }

                carrier.air[keep_len] = slot;
                keep_len += 1;
            }

            carrier.air.truncate(keep_len);
            if regen == 0 {
                carrier
                    .hangar
                    .extend(std::iter::repeat_n(ammo_max, regenerate));
            } else {
                carrier
                    .regen_left
                    .extend(std::iter::repeat_n(regen, regenerate));
            }
            debug_assert!(
                carrier.hangar.len()
                    + carrier.servicing.len()
                    + carrier.air.len()
                    + carrier.regen_left.len()
                    <= carrier.capacity
            );

            if !dock_ids.is_empty() {
                dock_ids.sort_unstable();
                dock_ids.dedup();
                battle.dock_sorties(&dock_ids);
            }
            for id in clear_meta {
                meta.remove(&id);
            }
        }
    }
}

impl Carrier {
    fn recover(&mut self, slot: Airborne, tick: u32) {
        // An interrupted strafing pass still has a magazine in flight.
        // Replenish its missing rounds at the berth before the next launch.
        if self.flight_level != 0 && (slot.ammo < self.ammo_max || slot.pass_left < slot.pass_size)
        {
            self.servicing
                .push_back(tick.saturating_add(u32::from(self.reload)));
        } else {
            self.hangar.push_back(slot.ammo);
        }
    }

    /// Both a weapon dispatch and a new command during reload nominate
    /// the same objective. The next hangar visit passes it to active craft.
    fn designate(&mut self, battle: &mut Battle, host: u32, target: u32, tick: u32) {
        self.target = target;
        self.assigned = self.flight_level != 0;
        if !self.assigned {
            return;
        }
        battle.accept_wing_mission(host, target);
        if hangar_visit(tick) == tick {
            // This visit preceded the order. Do not run it a second time
            // for the new target, or interrupt a launch already in progress.
            for slot in &mut self.air {
                if !slot.on_deck && !slot.staging {
                    slot.last_refresh = tick;
                }
            }
        }
    }

    /// A ready berth leads the flight. An aircraft still rearming joins
    /// at its own service deadline, respecting separation from the leader.
    fn following_launch(&self, tick: u32) -> Option<u32> {
        let separated = tick.saturating_add(LAUNCH_SPACING);
        if self.hangar.front().is_some_and(|&ammo| ammo > 0) {
            Some(separated)
        } else {
            self.servicing
                .front()
                .map(|&due| separated.max(hangar_visit(due).saturating_add(HANGAR_VISIT)))
        }
    }

    fn from_wing(wing: &WingRules, target: u32) -> Option<Self> {
        let capacity = usize::from(wing.count);
        let ammo_max = wing.ammo.max(1);
        if capacity == 0 || wing.strike.is_some() || wing.aircraft.trim().is_empty() {
            return None;
        }
        Some(Self {
            aircraft: wing.aircraft.clone(),
            alternate: wing.alternate,
            ammo_max,
            flight_level: 0,
            next_launch: None,
            assigned: false,
            servicing: VecDeque::new(),
            reload: wing.reload,
            regen: wing.regen,
            next_reload: None,
            hangar: VecDeque::from(vec![ammo_max; capacity]),
            air: Vec::new(),
            regen_left: Vec::new(),
            capacity,
            target,
        })
    }
}

fn wing_rules<'a>(
    rules: Option<&'a Rules>,
    meta: &HashMap<u32, UnitMeta>,
    host: u32,
) -> Option<&'a WingRules> {
    let type_id = meta.get(&host)?.type_id.as_ref()?;
    rules?.get(type_id)?.wing.as_ref()
}

#[derive(Clone, Copy)]
enum Departure {
    Free,
    Deck(u32),
    Strike(u32),
}

fn spawn_craft(
    live: &mut LiveBattle<'_>,
    aircraft: &str,
    side: u8,
    at: (i32, i32),
    departure: Departure,
) -> Option<u32> {
    let rules = live.rules;
    let techno = rules.get(aircraft)?;
    if !advance_next_id(live.battle, live.meta, live.next_id) {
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
    let placed = match departure {
        Departure::Strike(host) => {
            live.battle
                .place_airstrike(unit, host, rules.flight_level_of(techno))
        }
        Departure::Deck(host) => live.battle.place_deck_flight(unit, host),
        Departure::Free => live.battle.reinforce_as(unit, MOBILITY_FLY),
    };
    if !placed {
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
    live.battle
        .set_air_height(id, u32::from(rules.flight_level_of(techno)));
    *live.next_id = live.next_id.saturating_add(1);
    Some(id)
}

fn host_usable(battle: &Battle, host: u32) -> bool {
    unit_alive(battle, host) && !battle.is_controlled(host)
}

fn unit_alive(battle: &Battle, id: u32) -> bool {
    matches!(super::unit_by_sorted_id(battle.units(), id), Some(u) if u.hp > 0)
}

fn unit_pos(battle: &Battle, id: u32) -> Option<(i32, i32)> {
    super::unit_by_sorted_id(battle.units(), id)
        .filter(|u| u.hp > 0)
        .map(|u| (u.x, u.y))
}

fn unit_side(battle: &Battle, id: u32) -> Option<u8> {
    super::unit_by_sorted_id(battle.units(), id)
        .filter(|u| u.hp > 0)
        .map(|u| u.side)
}

fn target_attackable(battle: &Battle, host: u32, target: u32) -> bool {
    use rera21_sim::battle::{SIDE_ALLY, SIDE_NEUTRAL, SIDE_PLAYER};

    if target == 0 {
        return battle.wing_ground_target(host).is_some();
    }
    if target == host {
        return false;
    }
    let Some(t) = super::unit_by_sorted_id(battle.units(), target).filter(|u| u.hp > 0) else {
        return false;
    };
    let Some(h) = super::unit_by_sorted_id(battle.units(), host).filter(|u| u.hp > 0) else {
        return false;
    };
    if battle.wing_forced_target(host, target) {
        return true;
    }
    // Configured skirmish: hostile rejects self / same team; legal enemy #4 is attackable.
    if battle.skirmish_configured() {
        return battle.hostile(h.side, t.side);
    }
    // Legacy campaign / unconfigured: keep same-owner + ally / neutral gates.
    if t.side == h.side || t.side == SIDE_NEUTRAL {
        return false;
    }
    if h.side == SIDE_PLAYER && t.side == SIDE_ALLY {
        return false;
    }
    true
}

/// The event stream stays in execution order. Build a compact index only
/// when a later phase resumes with a lower launcher id.
fn index_discharges(ids: &mut Vec<u32>, shots: &[rera21_sim::battle::Shot]) {
    ids.clear();
    if !shots.is_sorted_by_key(|s| s.from) {
        ids.extend(
            shots
                .iter()
                .filter(|s| s.effect.contact.is_launch())
                .map(|s| s.from),
        );
        ids.sort_unstable();
    }
}

fn shots_from_count(shots: &[rera21_sim::battle::Shot], ids: &[u32], craft: u32) -> u32 {
    if !ids.is_empty() {
        let start = ids.partition_point(|&id| id < craft);
        return ids[start..].partition_point(|&id| id == craft) as u32;
    }
    let start = shots.partition_point(|s| s.from < craft);
    shots[start..]
        .iter()
        .take_while(|s| s.from == craft)
        .filter(|s| s.effect.contact.is_launch())
        .count() as u32
}

fn chebyshev(ax: i32, ay: i32, bx: i32, by: i32) -> i32 {
    (ax - bx).abs().max((ay - by).abs())
}

#[cfg(test)]
mod tests;
