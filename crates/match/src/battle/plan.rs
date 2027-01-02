//! Local waypoints use the same per-actor order queue and target checks as
//! live orders. No actions reach the simulation while the route is edited.
use super::{
    BattleSession, KIND_BASE, MemberAction, Mission, OrderKind, Request, orders, unit_by_sorted_id,
    unit_visible,
};
use rera21_sim::battle::KIND_INFANTRY;
use rera21_sim::orders::{OrderFocus, OrderSpec};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanBlock {
    Locked,
    Building,
    Aircraft,
    Terminal,
    Continuous,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Order(OrderKind),
    Group,
    Entry,
    Patrol,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedOrder {
    // Canonical membership for route rendering and waypoint lookup.
    ids: Vec<u32>,
    // A move may have a different formation order from its member index.
    selection: Option<Vec<u32>>,
    action: Action,
    focus: OrderFocus,
    circuit: Vec<(i32, i32)>,
}

// Save only the ordered recipients, not the derived sorted index. This also
// keeps internal-only actions out of the public network command vocabulary.
#[derive(Serialize, Deserialize)]
enum StoredAction {
    Group,
    Entry,
    Patrol,
    Order(u8),
}

impl Serialize for PlannedOrder {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let kind = match self.action {
            Action::Order(k) => StoredAction::Order(k as u8),
            Action::Group => StoredAction::Group,
            Action::Entry => StoredAction::Entry,
            Action::Patrol => StoredAction::Patrol,
        };
        (
            self.members(),
            kind,
            self.cell(),
            self.target(),
            &self.circuit,
        )
            .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PlannedOrder {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        type Saved = (
            Vec<u32>,
            StoredAction,
            Option<(i32, i32)>,
            Option<u32>,
            Vec<(i32, i32)>,
        );
        let (ids, kind, cell, unit, circuit) = Saved::deserialize(decoder)?;
        let bounds = -super::MAX_MAP_AXIS..=super::MAX_MAP_AXIS;
        if ids.is_empty()
            || !matches!(kind, StoredAction::Patrol) && !circuit.is_empty()
            || cell
                .iter()
                .chain(&circuit)
                .any(|(x, y)| !bounds.contains(x) || !bounds.contains(y))
        {
            return Err(D::Error::custom("invalid waypoint"));
        }
        let (action, focus) = match (kind, cell, unit) {
            (StoredAction::Group, None, Some(id)) => (Action::Group, OrderFocus::Unit { id }),
            (StoredAction::Entry, None, Some(id)) => (Action::Entry, OrderFocus::Unit { id }),
            (StoredAction::Patrol, None, None) if circuit.len() >= 3 => {
                return Ok(Self::patrol(ids, circuit));
            }
            (StoredAction::Order(k), cell, unit) => {
                use OrderKind::*;
                let kind = OrderKind::from_u8(k)
                    .ok_or_else(|| D::Error::custom("invalid waypoint action"))?;
                let focus = match (kind, cell, unit) {
                    (Move | ForceAttack | AttackMove | GuardArea | Gather, Some((x, y)), None) => {
                        OrderFocus::Cell { x, y }
                    }
                    (
                        Attack | ForceAttack | Repair | Capture | PlaceBomb | EnterTransport | Dock
                        | Occupy | GuardArea,
                        None,
                        Some(id),
                    ) => OrderFocus::Unit { id },
                    _ => return Err(D::Error::custom("invalid waypoint target")),
                };
                (Action::Order(kind), focus)
            }
            _ => return Err(D::Error::custom("invalid waypoint shape")),
        };
        Ok(Self::new(ids, action, focus))
    }
}

impl PlannedOrder {
    pub fn from_request(request: Request) -> Result<Self, Request> {
        use OrderFocus::{Cell, Unit};
        let (ids, action, focus) = match request {
            Request::GroupTarget { ids, target } => (ids, Action::Group, Unit { id: target }),
            Request::EnterFacility { ids, target } => (ids, Action::Entry, Unit { id: target }),
            Request::EngineerRepair { id, target } | Request::Infiltrate { id, target } => (
                vec![id],
                Action::Order(OrderKind::Repair),
                Unit { id: target },
            ),
            Request::Move { ids, x, y } => (ids, Action::Order(OrderKind::Move), Cell { x, y }),
            Request::GuardArea { ids, x, y } => {
                (ids, Action::Order(OrderKind::GuardArea), Cell { x, y })
            }
            Request::Escort { ids, target } => (
                ids,
                Action::Order(OrderKind::GuardArea),
                Unit { id: target },
            ),
            Request::AttackMove { ids, x, y } => {
                (ids, Action::Order(OrderKind::AttackMove), Cell { x, y })
            }
            Request::Gather { ids, x, y } => (ids, Action::Order(OrderKind::Gather), Cell { x, y }),
            Request::Attack { ids, target } => {
                (ids, Action::Order(OrderKind::Attack), Unit { id: target })
            }
            Request::ForceAttack { ids, target } => (
                ids,
                Action::Order(OrderKind::ForceAttack),
                Unit { id: target },
            ),
            Request::AttackGround { ids, x, y } => {
                (ids, Action::Order(OrderKind::ForceAttack), Cell { x, y })
            }
            Request::Capture { id, target } => (
                vec![id],
                Action::Order(OrderKind::Capture),
                Unit { id: target },
            ),
            Request::PlantCharge { id, target } => (
                vec![id],
                Action::Order(OrderKind::PlaceBomb),
                Unit { id: target },
            ),
            Request::Board { ids, target } => (
                ids,
                Action::Order(OrderKind::EnterTransport),
                Unit { id: target },
            ),
            Request::Dock { ids, target } => {
                (ids, Action::Order(OrderKind::Dock), Unit { id: target })
            }
            Request::Garrison { ids, target } => {
                (ids, Action::Order(OrderKind::Occupy), Unit { id: target })
            }
            other => return Err(other),
        };
        Ok(Self::new(ids, action, focus))
    }

    fn new(mut ids: Vec<u32>, action: Action, focus: OrderFocus) -> Self {
        let selection = if matches!(
            action,
            Action::Order(OrderKind::Move | OrderKind::AttackMove | OrderKind::GuardArea)
                | Action::Patrol
        ) && !ids.is_sorted()
        {
            let mut seen = HashSet::with_capacity(ids.len());
            ids.retain(|id| seen.insert(*id));
            Some(ids.clone())
        } else {
            None
        };
        ids.sort_unstable();
        ids.dedup();
        Self {
            ids,
            selection,
            action,
            focus,
            circuit: Vec::new(),
        }
    }

    pub fn patrol(ids: Vec<u32>, cells: Vec<(i32, i32)>) -> Self {
        let mut order = Self::new(ids, Action::Patrol, OrderFocus::None);
        order.circuit = cells;
        order
    }

    pub fn members(&self) -> &[u32] {
        self.selection.as_deref().unwrap_or(&self.ids)
    }

    pub fn for_members(&self, ids: Vec<u32>) -> Self {
        let mut order = Self::new(ids, self.action, self.focus);
        order.circuit.clone_from(&self.circuit);
        order
    }

    pub fn patrol_leg(&self) -> bool {
        matches!(
            self.action,
            Action::Order(OrderKind::Move | OrderKind::AttackMove)
        )
    }
    pub fn make_advance(&mut self) {
        if self.patrol_leg() {
            self.action = Action::Order(OrderKind::AttackMove);
        }
    }
    pub fn advance(&self) -> bool {
        matches!(
            self.action,
            Action::Order(OrderKind::AttackMove) | Action::Patrol
        )
    }
    pub fn cell(&self) -> Option<(i32, i32)> {
        self.focus.cell()
    }
    pub fn target(&self) -> Option<u32> {
        self.focus.unit()
    }
    pub fn ids(&self) -> &[u32] {
        &self.ids
    }
    pub fn attack(&self) -> bool {
        matches!(
            self.action,
            Action::Group
                | Action::Order(OrderKind::Attack | OrderKind::ForceAttack | OrderKind::AttackMove)
        )
    }

    fn ends_for(&self, session: &BattleSession, id: u32) -> Option<PlanBlock> {
        let terminal = match self.action {
            Action::Order(OrderKind::ForceAttack) if self.cell().is_some() => {
                return Some(PlanBlock::Continuous);
            }
            Action::Order(kind) => kind.terminal() || kind == OrderKind::Dock,
            Action::Entry | Action::Patrol => true,
            Action::Group => matches!(
                session.group_pointer(&[id], self.target()?),
                Some(
                    MemberAction::Capture
                        | MemberAction::Occupy
                        | MemberAction::Infiltrate
                        | MemberAction::Repair
                        | MemberAction::EnterFacility
                )
            ),
        };
        terminal.then_some(PlanBlock::Terminal)
    }
}
impl BattleSession {
    /// A live wall click can send non-shooters toward the wall. Recording a
    /// waypoint must never start that movement or grant them forced fire.
    pub fn plan_order(&self, request: Request) -> Result<PlannedOrder, Request> {
        let request = match request {
            Request::AttackTerrain {
                mut ids,
                x,
                y,
                force: false,
            } if self.wall_at(x, y) => {
                ids.retain(|id| {
                    matches!(
                        self.scenery_action(std::slice::from_ref(id), x, y, false),
                        Some(super::SceneryAction::Attack { .. })
                    )
                });
                if ids.is_empty() {
                    return Err(Request::AttackTerrain {
                        ids,
                        x,
                        y,
                        force: false,
                    });
                }
                Request::AttackGround { ids, x, y }
            }
            other => other,
        };
        PlannedOrder::from_request(request)
    }

    pub fn can_patrol(&self, id: u32) -> bool {
        let Some(battle) = self.battle.as_ref() else {
            return false;
        };
        let Some(unit) = unit_by_sorted_id(battle.units(), id) else {
            return false;
        };
        if !battle.player_controls(id)
            || unit.hp <= 0
            || unit.kind == KIND_BASE
            || battle.infantry_holds_ground(id)
            || battle.aircraft_offset_256(id).is_some()
            || battle.sortie_home(id).is_some()
        {
            return false;
        }
        let Some(rules) = self.rules.as_ref() else {
            return true;
        };
        let Some(techno) = super::techno_for(&self.unit_meta, rules, id) else {
            return false;
        };
        !rules
            .abilities(techno.index)
            .is_some_and(|profile| profile.prevent_attack_move)
    }

    fn planning_locked(&self) -> bool {
        self.mission.as_ref().is_some_and(Mission::input_locked)
            || self.battle.as_ref().is_none_or(|b| b.winner().is_some())
    }

    /// A route is edited in the UI, with no reservations or world mutations.
    pub fn check_waypoint(
        &self,
        previous: &[PlannedOrder],
        step: &PlannedOrder,
    ) -> Result<(), PlanBlock> {
        if self.planning_locked() {
            return Err(PlanBlock::Locked);
        }
        let battle = self.battle.as_ref().ok_or(PlanBlock::Locked)?;
        if step.ids.is_empty() {
            return Err(PlanBlock::Invalid);
        }
        for &id in &step.ids {
            let Some(unit) = unit_by_sorted_id(battle.units(), id) else {
                return Err(PlanBlock::Invalid);
            };
            if unit.hp <= 0 || !battle.player_controls(id) {
                return Err(PlanBlock::Invalid);
            }
            if unit.kind == KIND_BASE {
                return Err(PlanBlock::Building);
            }
            if battle.aircraft_offset_256(id).is_some() || battle.sortie_home(id).is_some() {
                return Err(PlanBlock::Aircraft);
            }
            if let Some(last) = previous
                .iter()
                .rev()
                .find(|prior| prior.ids.binary_search(&id).is_ok())
                && let Some(block) = last.ends_for(self, id)
            {
                return Err(block);
            }
        }
        Ok(())
    }

    /// Install each actor's first order synchronously. A new click or Stop in
    /// this same simulation tick must supersede it and discard only that
    /// actor's remaining steps. Unrelated pending session actions stay queued.
    pub fn commit_plan(&mut self, steps: impl Iterator<Item = PlannedOrder>) -> bool {
        if self.planning_locked() {
            return false;
        }
        let mut started = HashSet::<u32>::new();
        let mut ended = HashSet::<u32>::new();
        for mut step in steps {
            let Some(battle) = self.battle.as_ref() else {
                break;
            };
            if let Some(target) = step.target()
                && !unit_by_sorted_id(battle.units(), target).is_some_and(|unit| {
                    unit.hp > 0 && unit_visible(unit, self.vision.as_ref(), battle)
                })
            {
                continue;
            }
            // Editing has finished. Stable filtering and partitioning retain
            // the original order within each immediate or queued subset.
            if let Some(selection) = step.selection.take() {
                step.ids = selection;
            }
            step.ids.retain(|&id| {
                if ended.contains(&id)
                    || battle.sortie_home(id).is_some()
                    || battle.aircraft_offset_256(id).is_some()
                    || !unit_by_sorted_id(battle.units(), id).is_some_and(|u| {
                        battle.player_controls(id) && u.hp > 0 && u.kind != KIND_BASE
                    })
                {
                    return false;
                }
                match (step.action, step.focus) {
                    (Action::Order(OrderKind::Move | OrderKind::AttackMove), _) => {
                        !battle.infantry_holds_ground(id)
                    }
                    (Action::Order(OrderKind::GuardArea), focus) => battle.can_guard(&[id], focus),
                    (Action::Patrol, _) => self.can_patrol(id),
                    (Action::Order(OrderKind::Attack), OrderFocus::Unit { id: target }) => {
                        !battle.infantry_holds_ground(id) || battle.can_player_attack(&[id], target)
                    }
                    (Action::Order(OrderKind::ForceAttack), OrderFocus::Unit { id: target }) => {
                        battle.can_force_attack(&[id], target)
                    }
                    (Action::Order(OrderKind::ForceAttack), OrderFocus::Cell { x, y }) => {
                        battle.ground_attack_reach(&[id], x, y).is_some()
                    }
                    (Action::Group, OrderFocus::Unit { id: target }) => {
                        battle.group_pointer(&[id], target).is_some_and(|action| {
                            !matches!(action, MemberAction::NoFire | MemberAction::Approach)
                                || !battle.infantry_holds_ground(id)
                        })
                    }
                    _ => true,
                }
            });
            let (first, rest): (Vec<_>, Vec<_>) = step
                .ids
                .iter()
                .copied()
                .partition(|id| !started.contains(id));
            for (mut ids, queued) in [(first, false), (rest, true)] {
                if ids.is_empty() {
                    continue;
                }
                let terminal: Vec<_> = ids
                    .iter()
                    .copied()
                    .filter(|&id| step.ends_for(self, id).is_some())
                    .collect();
                let battle = self.battle.as_mut().expect("live session");
                match step.action {
                    Action::Patrol => {
                        if !battle.order_patrol(&ids, &step.circuit, queued) {
                            continue;
                        }
                        if !queued {
                            self.harvest.interrupt(&ids, battle.tick_count());
                        }
                    }
                    Action::Order(kind) => {
                        if !orders::dispatch_order(
                            battle,
                            &ids,
                            OrderSpec {
                                kind,
                                focus: step.focus,
                                queued,
                            },
                            self.width,
                            self.height,
                        )
                        .is_ok()
                        {
                            continue;
                        }
                    }
                    Action::Group => {
                        let Some(target) = step.target() else {
                            continue;
                        };
                        if queued {
                            if !battle.queue_group_target(&ids, target) {
                                continue;
                            }
                        } else {
                            ids = battle.order_group_target(ids, target);
                            battle.cancel_unit_orders(&ids);
                            self.harvest.interrupt(&ids, battle.tick_count());
                        }
                    }
                    Action::Entry => {
                        let Some(target) = step.target() else {
                            continue;
                        };
                        if queued {
                            if !battle.queue_facility_entry(&ids, target) {
                                continue;
                            }
                        } else {
                            let Some(kind) = battle.facility_kind(target) else {
                                continue;
                            };
                            if !battle.enter(&ids, target, kind) {
                                continue;
                            }
                            battle.cancel_unit_orders(&ids);
                            self.harvest.interrupt(&ids, battle.tick_count());
                        }
                    }
                }
                if !queued {
                    if let Some(mission) = self.mission.as_mut() {
                        mission.detach_orders(&ids);
                    }
                    started.extend(ids);
                }
                ended.extend(terminal);
            }
        }
        if started.is_empty() {
            return false;
        }
        self.apply_session_order_effects();
        true
    }

    pub fn cheer_age(&self, id: u32) -> Option<u32> {
        self.battle.as_ref()?.cheer_age(id)
    }

    /// The cheer key, for all soldiers of the player. False when it has to wait.
    pub fn cheer_player(&mut self) -> bool {
        if self.planning_locked() {
            return false;
        }
        let Some(battle) = self.battle.as_mut() else {
            return false;
        };
        let ids: Vec<_> = (battle.units().iter().enumerate())
            .filter(|&(i, u)| u.kind == KIND_INFANTRY && battle.player_controls_at(i))
            .map(|(_, u)| u.id)
            .collect();
        let accepted = battle.order_cheer(&ids);
        self.apply_session_order_effects();
        accepted
    }
}

#[cfg(test)]
mod tests;
