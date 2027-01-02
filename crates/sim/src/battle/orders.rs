//! Unit order queues: issue, queue, interrupt, cancel, and execute.
//! Covers every baseline `OrderType`, including force move/attack, attack-move,
//! area guard, designated gather, engineer capture/repair, dock rearm, and
//! runtime alliance intents.
//!
//! Queued work is allocated only for units with pending commands.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use crate::orders::{OrderFocus, OrderKind, OrderSpec};

use super::{
    Battle, KIND_BASE, Order, SIDE_NEUTRAL, maneuvers::Maneuver, scenario::RecruitMission,
};

// Local object interactions have no wire discriminant. Keep the capability
// chosen at issue time so a captured target cannot turn a shot into a repair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum QueuedKind {
    Standard(OrderKind),
    /// A patrol leg goes to the back of its owner's queue when consumed.
    Patrol,
    Object(super::MemberAction),
    Entry(super::BuildingUse),
}

/// One queued / in-flight order for a unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pending {
    issuer: u8,
    kind: QueuedKind,
    focus: OrderFocus,
    /// Shared by all recipients of a single command, even for identical targets.
    sequence: u64,
    /// Relative position within a queued move, preserved across idle checks.
    rank: usize,
}

/// Runtime alliance intent drained by match / diplomacy wiring.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AllianceIntent {
    pub from: u8,
    pub to: u8,
    /// true = form / accept; false = break / cancel.
    pub form: bool,
}

/// Type response to a player's Guard command without a destination.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GuardAction {
    #[default]
    Watch,
    Harvest,
    /// The unit keeps its current orders, including queued waypoints.
    Ignore,
}

/// Gather / dock / rearm / factory side effects for the match layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrderEffect {
    /// Designated ore cell; match should bind miner gather target.
    GatherAt { unit: u32, x: i32, y: i32 },
    /// Resume automatic resource selection with the current load.
    HarvestSearch { unit: u32 },
    /// Stop / interrupt harvest for this unit.
    HarvestStop { unit: u32 },
    /// Dock / return-ore / wing rearm at a friendly pad or refinery.
    RearmDock { unit: u32, dock: u32 },
    /// Enter-transport request; match supplies real passenger sizes.
    /// Only emitted when neither side is Air-zone (baseline EnterTransport).
    Board { unit: u32, carrier: u32 },
    /// Deploy / deploy-selected; match owns morph / brace / soft unload.
    Deploy { unit: u32 },
    /// Cheer accepted for infantry (presentation).
    Cheer { unit: u32 },
    /// Move on a factory building: set producer rally cell (baseline MoveOrder).
    RallyAt { building: u32, x: i32, y: i32 },
    /// Stop on a factory / repair pad: reset rally to the default exit cell.
    RallyReset { building: u32 },
    /// Deploy on a non-primary factory building: crown it primary for its class.
    SetPrimary { building: u32 },
}

/// Order bank owned by [`Battle`].
#[derive(Clone, Debug, Default)]
pub struct OrderBank {
    // Iteration order is deterministic even when actors are added out of order.
    units: BTreeMap<u32, VecDeque<Pending>>,
    // Executing a queue head must not interrupt the remaining waypoints.
    advancing: bool,
    scratch: Vec<u32>,
    /// Reused (unit, pending) pairs for [`Battle::tick_order_queues`].
    ready: Vec<(u32, Pending)>,
    /// Zero until the native mission loop takes over command execution.
    pub(super) next_activation: u64,
    /// Mobile units eligible for a mission visit after movement.
    pub(super) unfold_ready: Vec<u32>,
    pub(super) visit_order: Vec<(u64, u32)>,
    /// Previous ground cells for this tick's successful vehicle crossings.
    /// Keep stable IDs because the living roster can be compacted before input.
    pub(super) vacated_ground: Vec<(usize, u32)>,
    effects: Vec<OrderEffect>,
    alliance: Vec<AllianceIntent>,
    /// Packed pairs `(lo, hi)` of allied sides from runtime toggles.
    ally_pairs: Vec<(u8, u8)>,
    next_sequence: u64,
    first_cheer_at: u32,
    cheer_ready_at: BTreeMap<u8, u32>,
    cheer_cooldown: u32,
    pending_total: u32,
}

impl OrderBank {
    pub fn pending_total(&self) -> u32 {
        self.pending_total
    }

    pub fn drain_effects(&mut self) -> &[OrderEffect] {
        // Caller observes then clears via clear_effects.
        self.effects.as_slice()
    }

    pub fn clear_effects(&mut self) {
        self.effects.clear();
    }

    pub fn drain_alliance(&mut self) -> &[AllianceIntent] {
        self.alliance.as_slice()
    }

    pub fn clear_alliance(&mut self) {
        self.alliance.clear();
    }

    fn depth(&self, unit: u32) -> u32 {
        // A queue cannot exceed the checked global count.
        self.units.get(&unit).map_or(0, |q| q.len() as u32)
    }

    fn new_sequence(&mut self) -> u64 {
        let next = self.next_sequence;
        self.next_sequence = next.wrapping_add(1);
        next
    }

    fn enqueue(&mut self, id: u32, pending: Pending) -> bool {
        let Some(total) = self.pending_total.checked_add(1) else {
            return false;
        };
        let queue = self.units.entry(id).or_default();
        // Formation orders arrive in selection order. Suppress duplicate recipients
        // in this command only, without merging consecutive identical moves.
        if matches!(
            pending.kind,
            QueuedKind::Standard(OrderKind::Move | OrderKind::GuardArea)
        ) && queue.back().is_some_and(|p| p.sequence == pending.sequence)
        {
            return false;
        }
        queue.push_back(pending);
        self.pending_total = total;
        true
    }

    fn discard(&mut self, id: u32) {
        if let Some(orders) = self.units.remove(&id) {
            self.pending_total -= orders.len() as u32;
        }
    }

    fn ally_index(a: u8, b: u8) -> (u8, u8) {
        if a <= b { (a, b) } else { (b, a) }
    }

    fn has_ally_pair(&self, a: u8, b: u8) -> bool {
        let key = Self::ally_index(a, b);
        self.ally_pairs.binary_search(&key).is_ok()
    }

    fn set_ally_pair(&mut self, a: u8, b: u8, form: bool) {
        let key = Self::ally_index(a, b);
        match (self.ally_pairs.binary_search(&key), form) {
            (Err(i), true) => self.ally_pairs.insert(i, key),
            (Ok(i), false) => {
                self.ally_pairs.remove(i);
            }
            _ => {}
        }
    }
}

impl Battle {
    /// The cheer key waits this many steps after each accepted press. Its
    /// clock already runs for 100 steps when the match starts.
    pub fn set_cheer_cooldown(&mut self, ticks: u32) {
        self.order_bank.cheer_cooldown = ticks;
        self.order_bank.cheer_ready_at.clear();
        self.order_bank.first_cheer_at = ticks.saturating_add(1).saturating_sub(100);
    }

    /// Filter the request in place for script and boarding interruptions.
    /// Keep the original selection order for feedback and formation ties.
    /// The admission is valid only for this immediate command.
    pub fn issue_immediate_move(
        &mut self,
        ids: &mut Vec<u32>,
        kind: OrderKind,
        x: i32,
        y: i32,
    ) -> u32 {
        if !matches!(kind, OrderKind::Move | OrderKind::AttackMove) || !self.in_bounds(x, y) {
            return 0;
        }
        ids.retain(|&id| !self.infantry_holds_ground(id));
        self.retain_units_with_a_way(ids, (x, y));
        self.issue_to_selection(
            ids,
            OrderSpec::immediate(kind, OrderFocus::Cell { x, y }),
            true,
        )
    }

    /// Issue one order kind to many units. Returns how many units accepted work.
    ///
    /// Non-queued: clears that unit's queue and executes immediately
    /// (interrupt). Queued: appends behind current work.
    ///
    /// Group Move / ForceMove / AttackMove / Scatter / Attack / ForceAttack /
    /// GuardArea / Gather run as one batch so formation / group-center length is
    /// computed once — never per-unit full-team rescans.
    pub fn issue_player_orders(&mut self, ids: &[u32], spec: OrderSpec) -> u32 {
        self.issue_to_selection(ids, spec, false)
    }

    fn issue_to_selection(&mut self, ids: &[u32], spec: OrderSpec, move_checked: bool) -> u32 {
        if self.winner.is_some() || ids.is_empty() {
            return 0;
        }
        if matches!(
            spec.kind,
            OrderKind::Move
                | OrderKind::ForceMove
                | OrderKind::AttackMove
                | OrderKind::ForceAttack
                | OrderKind::Gather
        ) && spec
            .focus
            .cell()
            .is_some_and(|(x, y)| !self.in_bounds(x, y) || !self.player_dest_playable(x, y))
        {
            return 0;
        }
        let during_descent = matches!(
            spec.kind,
            OrderKind::Move
                | OrderKind::ForceMove
                | OrderKind::AttackMove
                | OrderKind::Deploy
                | OrderKind::DeploySelected
                | OrderKind::Stop
        );
        let mut selected = core::mem::take(&mut self.order_bank.scratch);
        selected.extend(
            ids.iter()
                .copied()
                .filter(|&id| self.player_recipient(id, during_descent) && !self.is_berserk(id)),
        );
        if matches!(
            spec.kind,
            OrderKind::Move | OrderKind::ForceMove | OrderKind::AttackMove
        ) && spec.focus.cell().is_some()
        {
            // Recheck every recipient before replacing waypoints, even when
            // the pointer represented a different member of the selection.
            if !move_checked {
                selected.retain(|&id| !self.infantry_holds_ground(id));
            }
        } else if spec.kind == OrderKind::Guard {
            // A refused command must not clear this member's queued route.
            selected.retain(|&id| self.guard_action(id) != GuardAction::Ignore);
        } else if spec.kind == OrderKind::GuardArea {
            selected.retain(|&id| self.can_post_guard(id, spec.focus));
        } else if spec.kind == OrderKind::Stop {
            // Reject before cancellation so queued waypoints survive the crossing.
            selected.retain(|&id| {
                self.index_of(id)
                    .is_some_and(|i| !self.hover_in_underpass(i))
            });
        } else if spec.kind == OrderKind::ForceAttack
            && let OrderFocus::Cell { x, y } = spec.focus
        {
            selected.retain(|&id| self.ground_attack_reach(&[id], x, y).is_some());
        } else if (spec.kind == OrderKind::ForceAttack
            || (spec.kind == OrderKind::Attack && spec.queued))
            && let Some(ti) = spec.focus.unit().and_then(|target| self.index_of(target))
        {
            // Filter before queue cancellation. Other members may still drive into range.
            selected.retain(|&id| {
                self.index_of(id).is_some_and(|ui| {
                    self.object_order_allowed(ui, ti, spec.kind == OrderKind::ForceAttack)
                })
            });
        }
        // A different first eligible mover can change the nearby cell
        // chosen for a disconnected class. Recheck that smaller selection.
        if (!move_checked || selected.len() != ids.len())
            && !spec.queued
            && matches!(
                spec.kind,
                OrderKind::Move
                    | OrderKind::ForceMove
                    | OrderKind::AttackMove
                    | OrderKind::GuardArea
            )
            && let OrderFocus::Cell { x, y } = spec.focus
        {
            self.retain_units_with_a_way(&mut selected, (x, y));
        }
        if !(spec.queued && matches!(spec.kind, OrderKind::Move | OrderKind::GuardArea)) {
            selected.sort_unstable();
            selected.dedup();
        }
        let accepted = if !spec.queued && Self::batches_as_group(spec.kind) {
            self.execute_group_orders(&selected, spec, ids)
        } else {
            let sequence = if spec.queued {
                self.order_bank.new_sequence()
            } else {
                0
            };
            let mut n = 0u32;
            for (rank, &id) in selected.iter().enumerate() {
                if self.accept_one_order(id, spec, sequence, rank) {
                    n += 1;
                }
            }
            n
        };
        self.order_bank.scratch = selected;
        self.order_bank.scratch.clear();
        accepted
    }

    /// Kinds that must see the full admitted group in one formation / center pass.
    fn batches_as_group(kind: OrderKind) -> bool {
        matches!(
            kind,
            OrderKind::Move
                | OrderKind::ForceMove
                | OrderKind::AttackMove
                | OrderKind::Scatter
                | OrderKind::Attack
                | OrderKind::ForceAttack
                | OrderKind::GuardArea
                | OrderKind::Gather
        )
    }

    /// One-shot group execute: clear queues, then call the multi-id helpers once.
    fn execute_group_orders(&mut self, ids: &[u32], spec: OrderSpec, selection: &[u32]) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        if !spec.kind.target_optional() && spec.focus.is_none() {
            return 0;
        }
        // These orders interrupt only admitted actors. A guard route can
        // still be refused when resolving the protected object's cell.
        if !matches!(
            spec.kind,
            OrderKind::Attack | OrderKind::Gather | OrderKind::GuardArea
        ) {
            self.cancel_unit_orders(ids);
        }
        match spec.kind {
            OrderKind::Move => {
                let Some((x, y)) = spec.focus.cell() else {
                    return 0;
                };
                if x == i32::MIN || y == i32::MIN || x == i32::MAX || y == i32::MAX {
                    return 0;
                }
                if !self.in_bounds(x, y) {
                    return 0;
                }
                // Buildings: rally markers; mobiles: one shared formation assign.
                for &id in ids {
                    if let Some(i) = self.index_of(id)
                        && self.units[i].kind == KIND_BASE
                        && self.units[i].hp > 0
                    {
                        self.order_bank
                            .effects
                            .push(OrderEffect::RallyAt { building: id, x, y });
                    }
                }
                self.move_mobile_group(ids, x, y, Some(selection));
                self.count_group_moved(ids)
            }
            OrderKind::ForceMove => {
                let Some((x, y)) = spec.focus.cell() else {
                    return 0;
                };
                if x == i32::MIN || y == i32::MIN || x == i32::MAX || y == i32::MAX {
                    return 0;
                }
                if !self.in_bounds(x, y) {
                    return 0;
                }
                for &id in ids {
                    self.force_move_one(id, x, y);
                }
                self.count_group_moved(ids)
            }
            OrderKind::AttackMove => {
                if let OrderFocus::Cell { x, y } = spec.focus {
                    if !self.in_bounds(x, y) || !self.player_dest_playable(x, y) {
                        return 0;
                    }
                    self.attack_move(ids, x, y);
                    return self.count_group_moved(ids);
                }
                let mut n = 0u32;
                for &id in ids {
                    if self.exec_attack_move(id, spec.focus) {
                        n = n.saturating_add(1);
                    }
                }
                n
            }
            OrderKind::Scatter => {
                // One group-center pass for the whole selection (not per-unit length).
                self.scatter(ids);
                self.count_group_moved(ids)
            }
            OrderKind::Attack => {
                let Some(target) = spec.focus.unit() else {
                    return 0;
                };
                self.attack(ids, target);
                self.order_ids.len() as u32
            }
            OrderKind::ForceAttack => {
                let mut n = 0u32;
                for &id in ids {
                    if self.exec_attack(id, spec.focus, true) {
                        n = n.saturating_add(1);
                    }
                }
                n
            }
            OrderKind::GuardArea => self.send_guards(ids, spec.focus, selection),
            OrderKind::Gather => {
                let mut n = 0u32;
                for &id in ids {
                    if self.exec_gather(id, spec.focus) {
                        self.cancel_unit_orders(&[id]);
                        n = n.saturating_add(1);
                    }
                }
                n
            }
            _ => 0,
        }
    }

    fn count_group_moved(&mut self, ids: &[u32]) -> u32 {
        let mut n = 0u32;
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if u.hp <= 0 {
                continue;
            }
            if u.kind == KIND_BASE {
                n = n.saturating_add(1);
                continue;
            }
            if matches!(self.agents[i].order, Order::Move { .. }) {
                n = n.saturating_add(1);
                self.order_bank
                    .effects
                    .push(OrderEffect::HarvestStop { unit: id });
            }
        }
        n
    }

    /// Typed helpers — same path as [`Self::issue_player_orders`].
    pub fn order_move(&mut self, ids: &[u32], x: i32, y: i32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::Move,
                focus: OrderFocus::Cell { x, y },
                queued,
            },
        )
    }

    pub fn order_force_move(&mut self, ids: &[u32], x: i32, y: i32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::ForceMove,
                focus: OrderFocus::Cell { x, y },
                queued,
            },
        )
    }

    /// Issue one immediate order and borrow just the units that can engage.
    /// The host can interrupt their tasks without touching other selected units.
    pub fn order_attack_now(&mut self, ids: &[u32], target: u32) -> &[u32] {
        if self.order_attack(ids, target, false) == 0 {
            return &[];
        }
        &self.order_ids
    }

    /// Return the accepted selection and its response without cloning the IDs.
    pub fn order_attack_with_feedback(&mut self, ids: &[u32], target: u32) -> (&[u32], bool) {
        if self.order_attack(ids, target, false) == 0 {
            return (&[], false);
        }
        let control = self
            .order_ids
            .iter()
            .any(|&id| self.uses_control_weapon(id));
        (&self.order_ids, control)
    }

    pub fn order_attack(&mut self, ids: &[u32], target: u32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::Attack,
                focus: OrderFocus::Unit { id: target },
                queued,
            },
        )
    }

    pub fn order_force_attack(&mut self, ids: &[u32], target: u32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::ForceAttack,
                focus: OrderFocus::Unit { id: target },
                queued,
            },
        )
    }

    pub fn order_attack_move(&mut self, ids: &[u32], x: i32, y: i32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::AttackMove,
                focus: OrderFocus::Cell { x, y },
                queued,
            },
        )
    }

    pub fn order_guard(&mut self, ids: &[u32], queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::Guard,
                focus: OrderFocus::None,
                queued,
            },
        )
    }

    pub fn order_guard_area(&mut self, ids: &[u32], x: i32, y: i32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::GuardArea,
                focus: OrderFocus::Cell { x, y },
                queued,
            },
        )
    }

    pub fn order_stop(&mut self, ids: &[u32]) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::Stop,
                focus: OrderFocus::None,
                queued: false,
            },
        )
    }

    pub fn order_scatter(&mut self, ids: &[u32], queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::Scatter,
                focus: OrderFocus::None,
                queued,
            },
        )
    }

    pub fn order_gather(&mut self, ids: &[u32], x: i32, y: i32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::Gather,
                focus: OrderFocus::Cell { x, y },
                queued,
            },
        )
    }

    pub fn order_capture(&mut self, id: u32, target: u32, queued: bool) -> u32 {
        self.issue_player_orders(
            &[id],
            OrderSpec {
                kind: OrderKind::Capture,
                focus: OrderFocus::Unit { id: target },
                queued,
            },
        )
    }

    pub fn order_repair_engineer(&mut self, id: u32, target: u32, queued: bool) -> u32 {
        self.issue_player_orders(
            &[id],
            OrderSpec {
                kind: OrderKind::Repair,
                focus: OrderFocus::Unit { id: target },
                queued,
            },
        )
    }

    pub fn order_occupy(&mut self, ids: &[u32], target: u32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::Occupy,
                focus: OrderFocus::Unit { id: target },
                queued,
            },
        )
    }

    pub fn order_enter_transport(&mut self, ids: &[u32], target: u32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::EnterTransport,
                focus: OrderFocus::Unit { id: target },
                queued,
            },
        )
    }

    pub fn order_dock_rearm(&mut self, ids: &[u32], dock: u32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::Dock,
                focus: OrderFocus::Unit { id: dock },
                queued,
            },
        )
    }

    /// The cheer key. Each accepted press starts the waiting time, also when
    /// no soldier is able to cheer. A map trigger calls [`Self::cheer`] and
    /// neither waits nor starts the time.
    pub fn order_cheer(&mut self, ids: &[u32]) -> bool {
        let ready = self
            .order_bank
            .cheer_ready_at
            .get(&self.human_side)
            .copied()
            .unwrap_or(self.order_bank.first_cheer_at);
        if self.winner.is_some() || self.tick < ready {
            return false;
        }
        let next = self
            .tick
            .saturating_add(self.order_bank.cheer_cooldown)
            .saturating_add(1);
        self.order_bank.cheer_ready_at.insert(self.human_side, next);
        self.cheer(ids);
        true
    }

    /// Soldiers on guard raise their arms. The others ignore it.
    pub fn cheer(&mut self, ids: &[u32]) {
        for &id in ids {
            if let Some(i) = self.index_of(id)
                && self.can_cheer(i)
            {
                self.agents[i].cheered = Some(self.tick);
                self.order_bank
                    .effects
                    .push(OrderEffect::Cheer { unit: id });
            }
        }
    }

    fn can_cheer(&self, i: usize) -> bool {
        let unit = &self.units[i];
        unit.kind == super::KIND_INFANTRY
            && matches!(
                self.inventory_mission(unit.id),
                Some(RecruitMission::Guard | RecruitMission::AreaGuard)
            )
            && self.at_rest(i)
            && !self.swimming(unit.id)
    }

    /// Steps since the unit last started to cheer.
    pub fn cheer_age(&self, id: u32) -> Option<u32> {
        self.tick
            .checked_sub(self.agents[self.index_of(id)?].cheered?)
    }

    pub fn order_deploy(&mut self, id: u32) -> u32 {
        self.issue_player_orders(
            &[id],
            OrderSpec {
                kind: OrderKind::Deploy,
                focus: OrderFocus::None,
                queued: false,
            },
        )
    }

    pub fn order_deploy_selected(&mut self, ids: &[u32]) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::DeploySelected,
                focus: OrderFocus::None,
                queued: false,
            },
        )
    }

    /// Factory rally point (Move on a building).
    pub fn order_rally(&mut self, building: u32, x: i32, y: i32) -> u32 {
        self.order_move(&[building], x, y, false)
    }

    /// Crown primary factory (Deploy on a building).
    pub fn order_set_primary(&mut self, building: u32) -> u32 {
        self.order_deploy(building)
    }

    /// Alias for dock / hangar reload.
    pub fn order_reload(&mut self, ids: &[u32], dock: u32, queued: bool) -> u32 {
        self.order_dock_rearm(ids, dock, queued)
    }

    /// Alias for enter-transport / load.
    pub fn order_load(&mut self, ids: &[u32], carrier: u32, queued: bool) -> u32 {
        self.order_enter_transport(ids, carrier, queued)
    }

    pub fn order_place_bomb(&mut self, ids: &[u32], target: u32, queued: bool) -> u32 {
        self.issue_player_orders(
            ids,
            OrderSpec {
                kind: OrderKind::PlaceBomb,
                focus: OrderFocus::Unit { id: target },
                queued,
            },
        )
    }

    pub fn order_repeat_capture(&mut self, id: u32, target: u32, queued: bool) -> u32 {
        self.issue_player_orders(
            &[id],
            OrderSpec {
                kind: OrderKind::RepeatCapture,
                focus: OrderFocus::Unit { id: target },
                queued,
            },
        )
    }

    /// Queue a diplomacy toggle. Overlay updates immediately for order queries;
    /// intents are drained for the diplomacy / match parent to persist seats.
    pub fn toggle_alliance(&mut self, from: u8, to: u8, form: bool) -> bool {
        if from == to || from == SIDE_NEUTRAL || to == SIDE_NEUTRAL {
            return false;
        }
        if !self.is_combatant(from) || !self.is_combatant(to) {
            return false;
        }
        if self.skirmish_eliminated(from) || self.skirmish_eliminated(to) {
            return false;
        }
        self.order_bank.set_ally_pair(from, to, form);
        self.order_bank
            .alliance
            .push(AllianceIntent { from, to, form });
        true
    }

    /// Hostile check that honours runtime alliance overlay from this bank.
    pub fn orders_hostile(&self, a: u8, b: u8) -> bool {
        if a == b {
            return false;
        }
        if self.order_bank.has_ally_pair(a, b) {
            return false;
        }
        self.hostile(a, b)
    }

    /// Allied check that honours runtime alliance overlay.
    pub fn orders_allied(&self, a: u8, b: u8) -> bool {
        if a == b {
            return true;
        }
        if self.order_bank.has_ally_pair(a, b) {
            return true;
        }
        self.allied(a, b)
    }

    /// A new external order interrupts waypoints. Internal execution uses
    /// the same movement helpers but consumes only the queue head.
    pub fn cancel_unit_orders(&mut self, ids: &[u32]) {
        if self.order_bank.advancing || self.order_bank.units.is_empty() {
            return;
        }
        for &id in ids {
            self.order_bank.discard(id);
        }
    }

    /// Attach one mixed selection to the same queue as movement waypoints.
    /// An individual may be entering a building while a teammate shoots it.
    pub fn queue_group_target(&mut self, ids: &[u32], target: u32) -> bool {
        let sequence = self.order_bank.new_sequence();
        let mut added = false;
        for &id in ids {
            if let Some(action) = self.group_pointer(&[id], target) {
                added |= self.order_bank.enqueue(
                    id,
                    Pending {
                        issuer: self.human_side,
                        kind: QueuedKind::Object(action),
                        rank: 0,
                        focus: OrderFocus::Unit { id: target },
                        sequence,
                    },
                );
            }
        }
        added
    }

    pub fn queue_facility_entry(&mut self, ids: &[u32], target: u32) -> bool {
        let Some(kind) = self.facility_kind(target) else {
            return false;
        };
        let Some(batch) = self.facility_entrants(ids, target) else {
            return false;
        };
        let sequence = self.order_bank.new_sequence();
        let mut added = false;
        for id in batch {
            added |= self.order_bank.enqueue(
                id,
                Pending {
                    issuer: self.human_side,
                    kind: QueuedKind::Entry(kind),
                    rank: 0,
                    focus: OrderFocus::Unit { id: target },
                    sequence,
                },
            );
        }
        added
    }

    fn advance_object_group(&mut self, group: &[(u32, Pending)], ids: &mut Vec<u32>) {
        let Some(target) = group[0].1.focus.unit() else {
            return;
        };
        ids.clear();
        match group[0].1.kind {
            QueuedKind::Object(_) => {
                ids.extend(group.iter().filter_map(|&(id, pending)| {
                    (QueuedKind::Object(self.group_pointer(&[id], target)?) == pending.kind)
                        .then_some(id)
                }));
                if ids.is_empty() {
                    return;
                }
                *ids = self.order_group_target(core::mem::take(ids), target);
            }
            QueuedKind::Entry(kind) if self.facility_kind(target) == Some(kind) => {
                ids.extend(group.iter().map(|&(id, _)| id));
                let Some(batch) = self.facility_entrants(ids, target) else {
                    return;
                };
                if !self.enter(&batch, target, kind) {
                    return;
                }
                *ids = batch;
            }
            _ => return,
        }
        for &unit in ids.iter() {
            self.order_bank
                .effects
                .push(OrderEffect::HarvestStop { unit });
        }
    }

    /// Install a ring behind any incoming one-way legs. Each unit advances
    /// independently, but those reaching the same leg together share its
    /// formation. The sequence and storage remain stable across laps.
    pub fn order_patrol(&mut self, ids: &[u32], cells: &[(i32, i32)], queued: bool) -> bool {
        if self.winner.is_some()
            || ids.is_empty()
            || cells.len() < 3
            || cells
                .iter()
                .any(|&(x, y)| !self.in_bounds(x, y) || !self.player_dest_playable(x, y))
            || ids.iter().any(|&id| {
                !self.living_player(id)
                    || self.is_berserk(id)
                    || self
                        .index_of(id)
                        .is_none_or(|i| self.units[i].kind == KIND_BASE)
            })
        {
            return false;
        }
        let Some(count) = cells
            .len()
            .checked_mul(ids.len())
            .and_then(|n| u32::try_from(n).ok())
        else {
            return false;
        };
        if self.order_bank.pending_total.checked_add(count).is_none() {
            return false;
        }
        if !queued {
            self.cancel_unit_orders(ids);
            self.attack_move(ids, cells[0].0, cells[0].1);
        }
        let start = usize::from(!queued);
        for &(x, y) in cells[start..].iter().chain(&cells[..start]) {
            let sequence = self.order_bank.new_sequence();
            for (rank, &id) in ids.iter().enumerate() {
                self.order_bank.enqueue(
                    id,
                    Pending {
                        issuer: self.human_side,
                        kind: QueuedKind::Patrol,
                        focus: OrderFocus::Cell { x, y },
                        sequence,
                        rank,
                    },
                );
            }
        }
        true
    }

    /// Advance at most one ready head per idle actor in a simulation step.
    pub fn tick_order_queues(&mut self) {
        if self.winner.is_some() || self.order_bank.units.is_empty() {
            return;
        }
        let mut queues = core::mem::take(&mut self.order_bank.units);
        let mut ready = core::mem::take(&mut self.order_bank.ready);
        ready.clear();
        queues.retain(|&id, queue| {
            if !self.player_recipient(id, true)
                || !self.human_banks.is_empty()
                    && queue.front().is_some_and(|head| {
                        self.index_of(id)
                            .is_none_or(|i| self.units[i].side != head.issuer)
                    })
            {
                self.order_bank.pending_total -= queue.len() as u32;
                return false;
            }
            if self.unit_order_idle(id)
                && let Some(head) = queue.pop_front()
            {
                if head.kind == QueuedKind::Patrol {
                    queue.push_back(head);
                } else {
                    self.order_bank.pending_total -= 1;
                }
                ready.push((id, head));
            }
            !queue.is_empty()
        });
        self.order_bank.units = queues;
        if !ready.is_empty() {
            // Keep unrelated orders distinct. Group members that became
            // ready together share a destination spiral or a scatter center.
            ready.sort_unstable_by_key(|(id, p)| (p.sequence, p.rank, *id));
            self.order_bank.advancing = true;
            let mut ids = core::mem::take(&mut self.order_bank.scratch);
            let previous = self.human_side;
            for group in ready.chunk_by(|a, b| a.1.sequence == b.1.sequence) {
                let head = group[0].1;
                self.human_side = head.issuer;
                let kind = match head.kind {
                    QueuedKind::Standard(kind) => kind,
                    QueuedKind::Patrol => OrderKind::AttackMove,
                    _ => {
                        self.advance_object_group(group, &mut ids);
                        continue;
                    }
                };
                let spec = OrderSpec::immediate(kind, head.focus);
                if matches!(
                    spec.kind,
                    OrderKind::Move
                        | OrderKind::AttackMove
                        | OrderKind::Scatter
                        | OrderKind::GuardArea
                ) {
                    ids.clear();
                    ids.extend(group.iter().filter_map(|&(id, _)| {
                        let valid = match kind {
                            OrderKind::Scatter => true,
                            OrderKind::GuardArea => {
                                !self.is_berserk(id) && self.can_post_guard(id, head.focus)
                            }
                            _ => !self.infantry_holds_ground(id),
                        };
                        valid.then_some(id)
                    }));
                    self.execute_group_orders(&ids, spec, &ids);
                } else {
                    for &(id, _) in group {
                        self.execute_order(id, spec);
                    }
                }
            }
            self.human_side = previous;
            ids.clear();
            self.order_bank.scratch = ids;
            self.order_bank.advancing = false;
        }
        ready.clear();
        self.order_bank.ready = ready;
    }

    /// Read-only pending depth for UI / tests.
    pub fn unit_order_depth(&self, id: u32) -> u32 {
        self.order_bank.depth(id)
    }

    /// Side-effect buffer since last clear (gather / rearm / cheer / harvest /
    /// factory rally / primary).
    pub fn order_effects(&self) -> &[OrderEffect] {
        self.order_bank.effects.as_slice()
    }

    pub fn clear_order_effects(&mut self) {
        self.order_bank.clear_effects();
    }

    pub fn alliance_intents(&self) -> &[AllianceIntent] {
        self.order_bank.alliance.as_slice()
    }

    pub fn clear_alliance_intents(&mut self) {
        self.order_bank.clear_alliance();
    }

    fn accept_one_order(&mut self, id: u32, spec: OrderSpec, sequence: u64, rank: usize) -> bool {
        if !spec.kind.target_optional() && spec.focus.is_none() {
            return false;
        }
        if spec.queued {
            self.order_bank.enqueue(
                id,
                Pending {
                    issuer: self.human_side,
                    kind: QueuedKind::Standard(spec.kind),
                    rank,
                    focus: spec.focus,
                    sequence,
                },
            )
        } else {
            self.cancel_unit_orders(&[id]);
            self.execute_order(id, spec)
        }
    }

    fn execute_order(&mut self, id: u32, spec: OrderSpec) -> bool {
        match spec.kind {
            OrderKind::Move => self.exec_move(id, spec.focus, false),
            OrderKind::ForceMove => self.exec_move(id, spec.focus, true),
            OrderKind::Attack => self.exec_attack(id, spec.focus, false),
            OrderKind::ForceAttack => self.exec_attack(id, spec.focus, true),
            OrderKind::AttackMove => self.exec_attack_move(id, spec.focus),
            OrderKind::Guard => self.exec_guard(id),
            OrderKind::GuardArea => {
                self.can_post_guard(id, spec.focus)
                    && self.send_guards(&[id], spec.focus, &[id]) != 0
            }
            OrderKind::Capture | OrderKind::RepeatCapture => self.exec_capture(id, spec.focus),
            OrderKind::Occupy => self.exec_occupy(id, spec.focus),
            OrderKind::Deploy | OrderKind::DeploySelected => self.exec_deploy(id),
            OrderKind::Stop => self.exec_stop(id),
            OrderKind::Cheer => self.order_cheer(&[id]),
            OrderKind::Dock => self.exec_dock(id, spec.focus),
            OrderKind::Gather => self.exec_gather(id, spec.focus),
            OrderKind::Repair => self.exec_repair(id, spec.focus),
            OrderKind::Scatter => {
                self.scatter(&[id]);
                self.order_bank
                    .effects
                    .push(OrderEffect::HarvestStop { unit: id });
                true
            }
            OrderKind::EnterTransport => self.exec_enter_transport(id, spec.focus),
            OrderKind::PlaceBomb => spec.focus.unit().is_some_and(|target| {
                self.can_plant_charge(id, target) && self.exec_attack(id, spec.focus, true)
            }),
        }
    }

    fn exec_move(&mut self, id: u32, focus: OrderFocus, force: bool) -> bool {
        let Some((x, y)) = focus.cell() else {
            return false;
        };
        if x == i32::MIN || y == i32::MIN || x == i32::MAX || y == i32::MAX {
            return false;
        }
        if !self.in_bounds(x, y) || self.infantry_holds_ground(id) {
            return false;
        }
        // Factory / pad Move: change rally point instead of pathing (baseline MoveOrder).
        if let Some(i) = self.index_of(id)
            && self.units[i].kind == KIND_BASE
            && self.units[i].hp > 0
        {
            self.order_bank
                .effects
                .push(OrderEffect::RallyAt { building: id, x, y });
            return true;
        }
        if !force && !self.player_dest_playable(x, y) {
            return false;
        }
        if force {
            self.force_move_one(id, x, y);
        } else {
            self.move_to(&[id], x, y);
        }
        self.order_bank
            .effects
            .push(OrderEffect::HarvestStop { unit: id });
        true
    }

    /// Deploy on a factory crowns primary; otherwise match morph / unload / brace.
    fn exec_deploy(&mut self, id: u32) -> bool {
        if let Some(i) = self.index_of(id)
            && self.units[i].kind == KIND_BASE
            && self.units[i].hp > 0
        {
            self.order_bank
                .effects
                .push(OrderEffect::SetPrimary { building: id });
            return true;
        }
        self.order_bank
            .effects
            .push(OrderEffect::Deploy { unit: id });
        self.order_bank
            .effects
            .push(OrderEffect::HarvestStop { unit: id });
        true
    }

    /// Force-move: skip playable-mask rejection; still requires in-bounds.
    fn force_move_one(&mut self, id: u32, x: i32, y: i32) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        if !self.player_controls_at(i) || !self.accepts_move_destination(i) {
            return;
        }
        self.cancel_boarding(&[id]);
        self.cancel_capture(&[id]);
        let Some(i) = self.index_of(id) else {
            return;
        };
        self.agents[i].garrison_target = None;
        self.leave_stance(i);
        self.assign_move_mission(i, x, y);
        self.agents[i].path_outside = true;
        self.agents[i].outside_source = super::MoveSource::Player;
        self.agents[i].maneuver = Maneuver::None;
        self.agents[i].sleeping = false;
        self.agents[i].hunting = false;
    }

    fn exec_attack(&mut self, id: u32, focus: OrderFocus, force: bool) -> bool {
        if force && let OrderFocus::Cell { x, y } = focus {
            if !self.order_ground_one(id, x, y) {
                return false;
            }
            self.order_bank
                .effects
                .push(OrderEffect::HarvestStop { unit: id });
            return true;
        }
        let Some(target) = focus.unit() else {
            return false;
        };
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        if self.units[ti].hp <= 0 || target == id {
            return false;
        }
        // A queued target may have left the gun's reach.
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if !self.object_order_allowed(ui, ti, force) {
            return false;
        }
        if !force {
            // Ordinary attack: must be hostile under overlay-aware check.
            if !self.hostile_contact(ui, ti) {
                return false;
            }
            self.attack(&[id], target);
        } else {
            self.force_attack_one(id, target);
        }
        self.order_bank
            .effects
            .push(OrderEffect::HarvestStop { unit: id });
        true
    }

    /// Force-attack: any living non-self target (terrain / friendly / hostile).
    fn force_attack_one(&mut self, id: u32, target: u32) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        if !self.player_controls_at(i) {
            return;
        }
        let Some(ti) = self.index_of(target) else {
            return;
        };
        if self.units[ti].hp <= 0 {
            return;
        }
        self.cancel_boarding(&[id]);
        self.cancel_capture(&[id]);
        let Some(i) = self.index_of(id) else {
            return;
        };
        self.agents[i].garrison_target = None;
        self.assign_explicit_attack(i, target);
        self.agents[i].explicit_fire = Some(super::ExplicitFire::Forced(self.units[ti].side));
        self.mark_way(i, (self.units[ti].x, self.units[ti].y));
        self.agents[i].sleeping = false;
        self.agents[i].hunting = false;
    }

    fn exec_attack_move(&mut self, id: u32, focus: OrderFocus) -> bool {
        let Some((x, y)) = focus.cell() else {
            return false;
        };
        // Targeted attack-move (object under cursor) → force-style attack.
        if let Some(target) = focus.unit() {
            return self.exec_attack(id, OrderFocus::Unit { id: target }, false);
        }
        self.attack_move(&[id], x, y);
        self.order_bank
            .effects
            .push(OrderEffect::HarvestStop { unit: id });
        true
    }

    fn guard_action(&self, id: u32) -> GuardAction {
        let Some(i) = self.index_of(id) else {
            return GuardAction::Ignore;
        };
        let action = self.agents[i].search.guard_action;
        if action == GuardAction::Harvest
            && (self.is_warped(id)
                || self.chrono_frozen(i)
                || self.leaving_producer(id)
                || self.unloading_on_ground(id)
                || self.hover_in_underpass(i))
        {
            return GuardAction::Ignore;
        }
        action
    }

    fn exec_guard(&mut self, id: u32) -> bool {
        let effect = match self.guard_action(id) {
            GuardAction::Ignore => return false,
            GuardAction::Watch => {
                self.set_guard(&[id], true);
                OrderEffect::HarvestStop { unit: id }
            }
            GuardAction::Harvest => {
                // Retire the old drive without cutting a committed stride
                // short. The economic mission owns the next destination.
                self.stop(&[id]);
                if let Some(i) = self.index_of(id) {
                    self.agents[i].sleeping = false;
                }
                self.resume_worker_harvest(id);
                OrderEffect::HarvestSearch { unit: id }
            }
        };
        self.order_bank.effects.push(effect);
        true
    }

    pub(in crate::battle) fn valid_escort(&self, i: usize, target: usize) -> bool {
        i != target && self.units[target].has_combat_position() && self.declared_ally(i, target)
    }

    fn can_post_guard(&self, id: u32, focus: OrderFocus) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if !self.can_watch_area(i)
            || !self.accepts_move_destination(i)
            || self.chrono_frozen(i)
            || self.deployment_blocks_move(i)
            || self.infantry_holds_ground_at(i)
            || self.agents[i].search.unarmed
        {
            return false;
        }
        match focus {
            OrderFocus::Unit { id } => self.index_of(id).is_some_and(|t| self.valid_escort(i, t)),
            OrderFocus::Cell { x, y } => self.in_bounds(x, y) && self.player_dest_playable(x, y),
            _ => false,
        }
    }

    pub fn can_guard(&self, ids: &[u32], focus: OrderFocus) -> bool {
        ids.iter()
            .any(|&id| self.player_controls(id) && self.can_post_guard(id, focus))
    }

    /// Route the group only once. Each sentry holds its assigned formation
    /// cell, or keeps a stable object id when guarding a moving unit.
    fn send_guards(&mut self, ids: &[u32], focus: OrderFocus, selection: &[u32]) -> u32 {
        let protected = focus.unit().and_then(|id| self.index_of(id));
        let Some((x, y)) = focus.cell().or_else(|| {
            let target = self.units[protected?];
            Some((target.x, target.y))
        }) else {
            return 0;
        };
        if !self.move_mobile_group(ids, x, y, Some(selection)) {
            return 0;
        }
        let mut sent = 0;
        for k in 0..self.order_ids.len() {
            let id = self.order_ids[k];
            let Some(i) = self.index_of(id) else { continue };
            // A unit already touching the protected footprint has arrived.
            // Do not drive it around an occupied cell to find a different slot.
            if protected.is_some_and(|ti| self.adjacent_to_capture_target(i, ti)) {
                self.agents[i].order = Order::Idle;
                self.agents[i].maneuver = Maneuver::None;
            }
            let a = &mut self.agents[i];
            a.way.group_walk = false;
            let post = match a.order {
                Order::Move { x, y } => {
                    a.maneuver = Maneuver::GuardMove;
                    (x, y)
                }
                Order::Idle => (self.units[i].x, self.units[i].y),
                _ => continue,
            };
            self.post_guard(i, post, focus.unit());
            self.order_bank
                .effects
                .push(OrderEffect::HarvestStop { unit: id });
            sent += 1;
        }
        sent
    }

    fn exec_capture(&mut self, id: u32, focus: OrderFocus) -> bool {
        let Some(target) = focus.unit() else {
            return false;
        };
        let ok = self.capture(id, target);
        if ok {
            self.order_bank
                .effects
                .push(OrderEffect::HarvestStop { unit: id });
        }
        ok
    }

    fn exec_repair(&mut self, id: u32, focus: OrderFocus) -> bool {
        let Some(target) = focus.unit() else {
            return false;
        };
        // Engineer repair first; spy infiltrate when repair is rejected.
        if self.repair_building(id, target) {
            self.order_bank
                .effects
                .push(OrderEffect::HarvestStop { unit: id });
            return true;
        }
        if self.infiltrate(id, target) {
            self.order_bank
                .effects
                .push(OrderEffect::HarvestStop { unit: id });
            return true;
        }
        false
    }

    fn exec_occupy(&mut self, id: u32, focus: OrderFocus) -> bool {
        let Some(target) = focus.unit() else {
            return false;
        };
        let ok = self.garrison(&[id], target);
        if ok {
            self.order_bank
                .effects
                .push(OrderEffect::HarvestStop { unit: id });
        }
        ok
    }

    fn exec_enter_transport(&mut self, id: u32, focus: OrderFocus) -> bool {
        let Some(target) = focus.unit() else {
            return false;
        };
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        if self.units[ti].hp <= 0 {
            return false;
        }
        // Baseline EnterTransportOrder.isAllowed: neither side may be Air-zone.
        if self.agents[ti].mobility == super::MOBILITY_FLY {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.agents[ui].mobility == super::MOBILITY_FLY || !self.mutual_order_partners(ui, ti) {
            return false;
        }
        // Approach the carrier; match applies real passenger sizes via Board effect.
        let (x, y) = (self.units[ti].x, self.units[ti].y);
        self.move_to(&[id], x, y);
        self.order_bank.effects.push(OrderEffect::Board {
            unit: id,
            carrier: target,
        });
        self.order_bank
            .effects
            .push(OrderEffect::HarvestStop { unit: id });
        true
    }

    fn exec_dock(&mut self, id: u32, focus: OrderFocus) -> bool {
        let Some(dock) = focus.unit() else {
            return false;
        };
        let Some(di) = self.index_of(dock) else {
            return false;
        };
        if self.units[di].hp <= 0 || self.units[di].kind != KIND_BASE {
            return false;
        }
        if self.facility_kind(dock) == Some(super::BuildingUse::Service) {
            if !self.enter(&[id], dock, super::BuildingUse::Service) {
                return false;
            }
            self.order_bank
                .effects
                .push(OrderEffect::HarvestStop { unit: id });
            return true;
        }
        if !self.orders_allied(self.human_side, self.units[di].side)
            && self.units[di].side != self.human_side
        {
            return false;
        }
        let (x, y) = (self.units[di].x, self.units[di].y);
        // The economy reserves a refinery berth, not the building origin.
        // Finish the current drive segment before recalling or rerouting.
        if self.index_of(id).is_some_and(|i| self.agents[i].worker) {
            self.stop(&[id]);
            self.order_bank
                .effects
                .push(OrderEffect::RearmDock { unit: id, dock });
            return true;
        }
        // Sortie craft: dock_sorties; ground units: move to dock cell.
        self.dock_sorties(&[id]);
        if self.living_player(id)
            && let Some(i) = self.index_of(id)
            && self.unit_mobile(i)
        {
            self.move_to(&[id], x, y);
        }
        self.order_bank
            .effects
            .push(OrderEffect::RearmDock { unit: id, dock });
        self.order_bank
            .effects
            .push(OrderEffect::HarvestStop { unit: id });
        true
    }

    fn exec_gather(&mut self, id: u32, focus: OrderFocus) -> bool {
        let Some((x, y)) = focus.cell() else {
            return false;
        };
        if !self.in_bounds(x, y) || !self.move_mobile_group(&[id], x, y, None) {
            return false;
        }
        self.pin_resource_target(id, x, y);
        self.order_bank
            .effects
            .push(OrderEffect::GatherAt { unit: id, x, y });
        true
    }

    fn exec_stop(&mut self, id: u32) -> bool {
        let divert = self
            .index_of(id)
            .and_then(|i| self.takeoff_stop_destination(i));
        self.cancel_unit_orders(&[id]);
        self.stop(&[id]);
        if let Some(order) = divert
            && let Some(i) = self.index_of(id)
        {
            self.agents[i].order = order;
        }
        self.order_bank
            .effects
            .push(OrderEffect::HarvestStop { unit: id });
        // Buildings with a rally book reset to the default exit cell (baseline StopOrder).
        if let Some(i) = self.index_of(id)
            && self.units[i].kind == KIND_BASE
            && self.units[i].hp > 0
        {
            self.order_bank
                .effects
                .push(OrderEffect::RallyReset { building: id });
        }
        true
    }

    fn living_player(&self, id: u32) -> bool {
        self.player_recipient(id, false)
    }

    fn player_recipient(&self, id: u32, during_descent: bool) -> bool {
        match self.index_of(id) {
            Some(i) => {
                self.player_controls_at(i)
                    && self.agents[i].motion.bridge_fall == 0
                    && (during_descent || !self.parachuting_at(i))
                    && !self.offline_at(i)
                    && !self.grip_blocks_action(i)
                    && !self.carried_by_magnet(id)
            }
            None => false,
        }
    }

    /// Snapshot serials only on visits which can compact the active roster.
    /// The caller returns the cleared buffer to the order bank.
    pub(super) fn take_active_visits(&mut self) -> Vec<(u64, u32)> {
        let mut active = core::mem::take(&mut self.order_bank.visit_order);
        active.extend(
            self.units
                .iter()
                .zip(&self.agents)
                .filter(|(u, _)| u.hp > 0)
                .map(|(u, a)| (a.activation, u.id)),
        );
        active.sort_unstable();
        active
    }

    /// Consume one synchronized choice for a house decision. Only call from
    /// the ordered simulation update, never from presentation or previews.
    pub fn next_ai_choice(&mut self, range: core::ops::RangeInclusive<u32>) -> u32 {
        self.scenario_rng.range(range)
    }

    /// A mission visit schedules one simulation deadline. Draw only when
    /// arming a visit, so presentation never advances the scenario stream.
    pub fn next_mission_interval(&mut self, base: u32) -> u32 {
        base.saturating_add(self.scenario_rng.range(0..=2)).max(1)
    }

    /// Grid ownership can transfer ahead of the end of a vehicle track.
    pub fn worker_in_transit(&self, id: u32) -> bool {
        self.index_of(id).is_some_and(|i| {
            let a = &self.agents[i];
            a.move_cooldown > 0 && a.motion.stride != 0
        })
    }

    /// Only a plain drive has Move visits. After reserving the last cell,
    /// continue an existing drive until the stride finishes. An idle worker
    /// coasting after Stop must not start a new Move mission.
    pub fn worker_move_active(&self, id: u32, finishing: bool) -> bool {
        self.index_of(id).is_some_and(|i| {
            let a = &self.agents[i];
            a.worker
                && self.units[i].hp > 0
                && !a.sleeping
                && !a.hunting
                && matches!(a.maneuver, Maneuver::None)
                && (matches!(a.order, Order::Move { .. })
                    || (finishing
                        && matches!(a.order, Order::Idle)
                        && a.move_cooldown > 0
                        && a.motion.stride != 0))
        })
    }

    /// A manual route, attack or hold retains control over the worker.
    pub fn worker_order_active(&self, id: u32) -> bool {
        self.index_of(id).is_some_and(|i| {
            let a = &self.agents[i];
            !matches!(a.order, Order::Idle)
                || !matches!(a.maneuver, Maneuver::None)
                || a.sleeping
                || a.hunting
                || (a.move_cooldown > 0 && a.motion.stride != 0)
        })
    }

    /// Idle for queue purposes: agent order is Idle (maneuver may still be Hold/Advance).
    fn unit_order_idle(&self, id: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 || self.parachuting_at(i) {
            return false;
        }
        matches!(self.agents[i].order, Order::Idle)
    }
}

#[cfg(test)]
mod tests;
