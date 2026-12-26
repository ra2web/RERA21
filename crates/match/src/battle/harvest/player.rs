//! Player-directed mining. The same admission checks serve hover and dispatch.
use super::super::{
    BattleResponse, BattleSession, OrderKind, OrderTarget, Request, orders, player_owned,
    unit_by_sorted_id, unit_visible, valid_ids_len,
};
use super::{Battle, dock};

impl BattleSession {
    /// A repaint can read the same cutting pose repeatedly without spending
    /// another animation step. Cargo loading keeps its own mission clock.
    pub fn harvest_animation(&self, id: u32) -> Option<u32> {
        let miner = self.harvest.miners.get(&id)?;
        if miner.phase != super::Phase::Harvesting {
            return None;
        }
        let battle = self.battle.as_ref()?;
        let unit = unit_by_sorted_id(battle.units(), id)?;
        if unit.hp <= 0 || !unit_visible(unit, self.vision.as_ref(), battle) {
            return None;
        }
        miner.shovel_time
    }

    /// Native overlay prices may be shared by several different resource types.
    pub fn set_map_resources(&mut self, cells: &[[i32; 4]], gems: &[[i32; 2]]) -> bool {
        if !self.set_map_ore(cells) {
            return false;
        }
        self.harvest.field.mark_gems(gems);
        true
    }

    fn selectable_miner(&self, battle: &Battle, id: u32) -> bool {
        self.harvest.miners.contains_key(&id) && !battle.is_warped(id) && !battle.is_berserk(id)
    }

    /// The order still targets the building. Show its unloading tile only
    /// while this miner has a live claim or an uncontested explicit return.
    pub fn approach_destination(&self, id: u32, target: u32) -> Option<(i32, i32)> {
        let miner = self.harvest.miners.get(&id)?;
        let anchor = miner.target_ref?;
        let docks = &self.harvest.docks;
        if !matches!(miner.phase, super::Phase::MovingToRefinery | super::Phase::Docking)
            || docks.held_by_other(anchor, id)
            || (docks.forced_pad(id) != Some(anchor) && docks.holders.get(&anchor) != Some(&id))
            || self.player_order_target(id)? != (OrderTarget::Approach { target })
        {
            return None;
        }
        let battle = self.battle.as_ref()?;
        let rules = self.rules.as_ref()?;
        let pad = unit_by_sorted_id(battle.units(), target)?;
        if (pad.x, pad.y) != anchor
            || !battle.has_refinery_dock(target)
            || !player_owned(battle, &[id])
            || !self.selectable_miner(battle, id)
            || !dock::is_ready_mining_dock(
                battle,
                rules,
                &self.unit_meta,
                pad,
                super::SIDE_PLAYER,
                dock::miner_dock_allow(rules, &self.unit_meta, id),
            )
        {
            return None;
        }
        let (w, h) = battle.structure_size(target)?;
        Some(dock::docking_tile(pad.x, pad.y, w, h))
    }

    /// Re-selecting the active cutter on its own deposit cannot start a drive.
    pub fn cutting_at(&self, id: u32, x: i32, y: i32) -> bool {
        let Some(battle) = self.battle.as_ref() else { return false };
        self.harvest.miners.get(&id).is_some_and(|m| m.phase == super::Phase::Harvesting
            && m.target_ore == Some((x, y)))
            && !battle.worker_in_transit(id)
            && unit_by_sorted_id(battle.units(), id)
                .is_some_and(|u| u.hp > 0 && (u.x, u.y) == (x, y))
    }

    /// Only revealed, live ore is actionable. Ordinary terrain retains Move.
    pub fn can_gather(&self, ids: &[u32], x: i32, y: i32) -> bool {
        if !self.explored_cell(x, y) || self.harvest.field.stock((x, y)) <= 0 {
            return false;
        }
        self.battle.as_ref().is_some_and(|b| {
            valid_ids_len(ids)
                && player_owned(b, ids)
                && ids.iter().any(|&id| self.selectable_miner(b, id))
        })
    }

    /// An escort can own the cursor even when another member can harvest.
    pub fn gather_pointer(&self, ids: &[u32], x: i32, y: i32) -> bool {
        if self.harvest.field.stock((x, y)) <= 0 || !self.explored_cell(x, y) {
            return false;
        }
        self.battle.as_ref().is_some_and(|battle| {
            battle
                .cell_pointer_member(ids, x, y)
                .is_some_and(|id| self.selectable_miner(battle, id))
        })
    }

    /// A resource click is resolved per recipient before orders reach the
    /// planner or replay journal. Keep the selection order within each group.
    pub fn split_resource_click(&self, request: &mut Request) -> Option<Request> {
        let (ids, x, y, forced) = match request {
            Request::Gather { ids, x, y } => (ids, *x, *y, false),
            Request::AttackGround { ids, x, y } => (ids, *x, *y, true),
            _ => return None,
        };
        if ids.len() < 2 || !self.can_gather(ids, x, y) {
            return None;
        }
        let battle = self.battle.as_ref()?;
        let mut other = Vec::new();
        ids.retain(|&id| {
            let gather = self.selectable_miner(battle, id)
                && (!forced || battle.ground_attack_reach(&[id], x, y).is_none());
            let keep = if forced { !gather } else { gather };
            if !keep {
                other.push(id);
            }
            keep
        });
        if other.is_empty() {
            return None;
        }
        Some(if forced {
            Request::Gather { ids: other, x, y }
        } else {
            Request::Move { ids: other, x, y }
        })
    }

    pub(in crate::battle) fn mining_dock_order(&self, ids: &[u32], target: u32) -> Option<Request> {
        let b = self.battle.as_ref()?;
        let rules = self.rules.as_ref()?;
        let pad = unit_by_sorted_id(b.units(), target)?;
        if !valid_ids_len(ids)
            || !player_owned(b, ids)
            || !unit_visible(pad, self.vision.as_ref(), b)
        {
            return None;
        }
        let ids: Vec<_> = ids
            .iter()
            .copied()
            .filter(|&id| {
                self.selectable_miner(b, id)
                    && dock::is_ready_mining_dock(
                        b,
                        rules,
                        &self.unit_meta,
                        pad,
                        super::SIDE_PLAYER,
                        dock::miner_dock_allow(rules, &self.unit_meta, id),
                    )
            })
            .collect();
        (!ids.is_empty()).then_some(Request::Dock { ids, target })
    }

    pub(in crate::battle) fn gather_units(
        &mut self,
        ids: &[u32],
        x: i32,
        y: i32,
    ) -> BattleResponse {
        if !self.can_gather(ids, x, y) {
            return BattleResponse::error("invalid_gather");
        }
        let Some(battle) = self.battle.as_ref() else {
            return BattleResponse::error("no_session");
        };
        let miners: Vec<_> = ids
            .iter()
            .copied()
            .filter(|&id| self.selectable_miner(battle, id))
            // A cutter already working this cell has no new destination.
            // Keep its current load deadline and do not issue a zero-length
            // drive. Other selected workers can still take the command.
            .filter(|&id| !self.cutting_at(id, x, y))
            .collect();
        if miners.is_empty() {
            return self.snapshot_shots(Vec::new(), Vec::new());
        }
        self.issue_mining_order(&miners, x, y, None)
    }

    pub(in crate::battle) fn dock_miners(&mut self, ids: &[u32], target: u32) -> BattleResponse {
        let Some(Request::Dock { ids, .. }) = self.mining_dock_order(ids, target) else {
            return BattleResponse::error("invalid_dock");
        };
        self.issue_mining_order(&ids, -1, -1, Some(target))
    }

    fn issue_mining_order(
        &mut self,
        ids: &[u32],
        x: i32,
        y: i32,
        target: Option<u32>,
    ) -> BattleResponse {
        let Some(battle) = self.battle.as_mut() else {
            return BattleResponse::error("no_session");
        };
        let (kind, result) = match target {
            Some(dock) => (
                OrderKind::Dock,
                orders::dispatch_dock_rearm(battle, ids, dock, false, self.width, self.height),
            ),
            None => (
                OrderKind::Gather,
                orders::dispatch_gather(battle, ids, x, y, false, self.width, self.height),
            ),
        };
        if let Some(code) = result.err() {
            return BattleResponse::error(code);
        }
        let tick = battle.tick_count();
        battle.note_player_move_flash();
        battle.cancel_boarding(ids);
        if let Some(mission) = self.mission.as_mut() {
            mission.detach_orders(ids);
        }
        // A later Move or Stop in this same game tick must win. Consume the
        // effects now so a stale gather cannot be replayed over that command.
        self.apply_session_order_effects();
        self.feedback
            .record_order(kind, tick, ids[0], x, y, target.unwrap_or(0), false);
        self.snapshot_shots(Vec::new(), Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Phase, ResourceKind, WorkClock};
    use super::*;
    use serde_json::json;

    fn session() -> BattleSession {
        let mut session = BattleSession::new();
        let open = json!({
            "op":"start","profileId":"yuri","width":24,"height":24,"blocked":[],
            "campaign":true, "guarding":[1],
            "units":[
                {"id":1,"side":0,"kind":1,"x":10,"y":10,"hp":100},
                {"id":2,"side":0,"kind":2,"x":2,"y":2,"hp":500},
                {"id":3,"side":0,"kind":1,"x":12,"y":10,"hp":100},
                {"id":4,"side":1,"kind":2,"x":18,"y":18,"hp":500}
            ],
            "types":{"1":"CMIN","2":"GAREFN","3":"TANK","4":"GAREFN"},
            "rules":{
                "VehicleTypes":[["0","CMIN"],["1","TANK"]],
                "BuildingTypes":[["0","GAREFN"]],
                "CMIN":[["Harvester","yes"],["Strength","100"],["Speed","4"],["Storage","12"],["Dock","GAREFN"]],
                "TANK":[["Strength","100"],["Speed","5"]],
                "GAREFN":[["Strength","500"],["Refinery","yes"]]
            }
        });
        let start = session.handle(open.to_string().as_bytes());
        assert!(matches!(start, BattleResponse::State { .. }), "{start:?}");
        assert!(session.set_map_resources(&[[10, 10, 11, 17], [10, 11, 11, 17]], &[[10, 10]]));
        session
    }

    fn send(session: &mut BattleSession, order: Request) {
        let result = session.dispatch(order);
        assert!(matches!(result, BattleResponse::State { .. }), "{result:?}");
    }

    #[test]
    fn mixed_ore_click_preserves_each_actors_cell_order() {
        for ids in [vec![1, 3], vec![3, 1]] {
            let mut s = session();
            assert!(s.gather_pointer(&ids, 10, 11));
            assert!(!s.gather_pointer(&ids, 12, 11));
            let mut order = Request::Gather { ids, x: 10, y: 11 };
            let escort = s.split_resource_click(&mut order).unwrap();
            assert!(matches!(&order, Request::Gather { ids, .. } if ids == &[1]));
            assert!(matches!(&escort, Request::Move { ids, x: 10, y: 11 } if ids == &[3]));
            send(&mut s, order);
            send(&mut s, escort);
            assert!(s.player_order_target(3).is_some());
            assert_eq!(
                s.harvest.order_target(1),
                Some(OrderTarget::Move { x: 10, y: 11 })
            );
            send(&mut s, Request::Stop { ids: vec![3] });
            assert_eq!(
                s.harvest.order_target(1),
                Some(OrderTarget::Move { x: 10, y: 11 })
            );
        }
    }

    #[test]
    fn shovel_cadence_survives_a_load_and_stops_with_the_order() {
        let mut s = session();
        assert_eq!(s.harvest_animation(1), None);
        send(&mut s, Request::Gather { ids: vec![1], x: 10, y: 10 });
        for (ticks, frame) in [(1, 0), (8, 8), (8, 16), (2, 18), (1, 19), (1, 20)] {
            send(&mut s, Request::Step { ticks, selected: vec![1] });
            assert_eq!(s.harvest_animation(1), Some(frame));
            assert_eq!(s.harvest_animation(1), Some(frame));
        }
        assert_eq!(s.harvest.miners[&1].cargo, 17);
        send(&mut s, Request::Stop { ids: vec![1] });
        assert_eq!(s.harvest_animation(1), None);
    }

    #[test]
    fn repeating_gather_on_the_active_cell_preserves_the_cut_deadline() {
        let mut s = session();
        let gather = || Request::Gather { ids: vec![1], x: 10, y: 10 };
        send(&mut s, gather());
        for ticks in [1, 8, 8, 2] {
            send(&mut s, Request::Step { ticks, selected: vec![1] });
            let clock = s.harvest.miners[&1].clock;
            let pose = s.harvest_animation(1);
            assert!(s.cutting_at(1, 10, 10));
            assert!(!s.cutting_at(1, 10, 11));
            assert!(matches!(clock, WorkClock::Cutting(_)));
            send(&mut s, gather());
            assert!(s.player_order_target(1).is_none());
            assert_eq!(s.harvest.miners[&1].clock, clock);
            assert_eq!(s.harvest_animation(1), pose);
            assert_eq!(s.harvest.miners[&1].cargo, 0);
        }
        send(&mut s, Request::Step { ticks: 1, selected: vec![1] });
        assert_eq!(s.harvest.miners[&1].cargo, 17);
        send(&mut s, Request::Gather { ids: vec![1], x: 10, y: 11 });
        assert_eq!(s.player_order_target(1), Some(OrderTarget::Move { x: 10, y: 11 }));
    }

    #[test]
    fn prior_vehicle_claim_ends_in_guard_without_starting_a_new_search() {
        let mut s = session();
        assert!(s.set_map_resources(&[[12, 10, 11, 17], [10, 10, 11, 17]], &[]));
        send(&mut s, Request::Gather { ids: vec![1], x: 12, y: 10 });
        assert_eq!(s.harvest.miners[&1].phase, Phase::MoveToClaim);
        assert_eq!(s.player_order_target(1), Some(OrderTarget::Move { x: 12, y: 10 }));
        for _ in 0..40 {
            send(&mut s, Request::Step { ticks: 8, selected: vec![1] });
        }
        let unit = &s.battle.as_ref().unwrap().units()[0];
        assert_eq!((unit.x, unit.y), (11, 10));
        assert_eq!(s.harvest.miners[&1].phase, Phase::Stationed);
        assert_eq!(s.harvest.miners[&1].cargo, 0);
        assert!(s.player_order_target(1).is_none());
        send(&mut s, Request::Gather { ids: vec![1], x: 10, y: 10 });
        assert_eq!(s.player_order_target(1), Some(OrderTarget::Move { x: 10, y: 10 }));
    }

    #[test]
    fn stop_at_rest_holds_placed_and_cutting_workers_until_reordered() {
        let mut s = session();
        let stop = || Request::Stop { ids: vec![1] };
        let gather = || Request::Gather { ids: vec![1], x: 10, y: 10 };
        let hold = |s: &mut BattleSession, cargo| {
            for _ in 0..8 {
                send(s, Request::Step { ticks: 8, selected: vec![1] });
                let m = &s.harvest.miners[&1];
                assert_eq!(m.phase, Phase::Stationed);
                assert_eq!(m.cargo, cargo);
                assert!(s.player_order_target(1).is_none());
                assert!(s.miner_view(1).unwrap().gathering.is_none());
            }
        };
        send(&mut s, stop());
        hold(&mut s, 0);
        send(&mut s, gather());
        for ticks in [8, 8, 4] {
            send(&mut s, Request::Step { ticks, selected: vec![1] });
        }
        assert_eq!(s.harvest.miners[&1].cargo, 17);
        send(&mut s, stop());
        hold(&mut s, 17);
        send(&mut s, stop());
        send(&mut s, gather());
        send(&mut s, Request::Step { ticks: 1, selected: vec![1] });
        assert!(s.miner_view(1).unwrap().gathering.is_some());
    }

    #[test]
    fn stop_during_drive_keeps_the_stride_and_restarts_harvest_after_arrival() {
        let mut s = session();
        assert!(s.set_map_resources(&[[10, 11, 11, 17]], &[]));
        assert!(s.battle.as_mut().unwrap().configure_motion(1, 8));
        let step = || Request::Step { ticks: 1, selected: vec![1] };
        send(&mut s, Request::Gather { ids: vec![1], x: 10, y: 11 });
        for _ in 0..180 {
            send(&mut s, step());
            if s.battle.as_ref().unwrap().worker_in_transit(1) {
                break;
            }
        }
        assert!(s.battle.as_ref().unwrap().worker_in_transit(1));
        send(&mut s, Request::Stop { ids: vec![1] });
        assert_eq!(s.harvest.miners[&1].phase, Phase::Stopping);
        assert!(s.player_order_target(1).is_none());
        for _ in 0..180 {
            send(&mut s, step());
            if !s.battle.as_ref().unwrap().worker_in_transit(1) {
                break;
            }
            assert_eq!(s.harvest.miners[&1].phase, Phase::Stopping);
            assert!(s.player_order_target(1).is_none());
        }
        let b = s.battle.as_ref().unwrap();
        let unit = unit_by_sorted_id(b.units(), 1).unwrap();
        assert_eq!((unit.x, unit.y), (10, 11));
        assert_eq!(s.harvest.miners[&1].clock, WorkClock::Restart(b.tick_count() + 1));
        send(&mut s, step());
        assert!(s.miner_view(1).unwrap().gathering.is_some());
    }

    #[test]
    fn stop_on_empty_ground_does_not_redirect_to_a_neighbouring_deposit() {
        for manual in [false, true] {
            let mut s = session();
            assert!(s.set_map_resources(&[[10, 12, 11, 17]], &[]));
            assert!(s.battle.as_mut().unwrap().configure_motion(1, 8));
            let step = || Request::Step { ticks: 1, selected: vec![1] };
            let order = if manual {
                Request::Move { ids: vec![1], x: 10, y: 16 }
            } else {
                Request::Gather { ids: vec![1], x: 10, y: 12 }
            };
            send(&mut s, order);
            for _ in 0..180 {
                send(&mut s, step());
                if s.battle.as_ref().unwrap().worker_in_transit(1) {
                    break;
                }
            }
            assert!(s.battle.as_ref().unwrap().worker_in_transit(1));
            let clock = s.harvest.miners[&1].clock;
            send(&mut s, Request::Stop { ids: vec![1] });
            assert_eq!(s.harvest.miners[&1].phase, Phase::Stopping);
            if manual {
                assert!(matches!(clock, WorkClock::PlayerMove(_)));
                assert_eq!(s.harvest.miners[&1].clock, clock);
            } else {
                assert_eq!(s.harvest.miners[&1].clock, WorkClock::Ready);
            }
            for _ in 0..180 {
                send(&mut s, step());
                if !s.battle.as_ref().unwrap().worker_in_transit(1) {
                    break;
                }
            }
            for _ in 0..8 {
                assert_eq!(s.harvest.miners[&1].phase, Phase::Stationed);
                assert_eq!(s.harvest.miners[&1].clock, WorkClock::Ready);
                assert!(s.player_order_target(1).is_none());
                assert!(s.miner_view(1).unwrap().gathering.is_none());
                send(&mut s, Request::Step { ticks: 8, selected: vec![1] });
            }
            let unit = unit_by_sorted_id(s.battle.as_ref().unwrap().units(), 1).unwrap();
            assert_eq!((unit.x, unit.y), (10, 11));
            assert_eq!(s.harvest.miners[&1].cargo, 0);
        }
    }

    #[test]
    fn stop_only_claims_its_own_orders_in_a_mixed_batch() {
        let mut s = session();
        send(&mut s, Request::Move { ids: vec![1, 3], x: 10, y: 20 });
        send(&mut s, Request::Stop { ids: vec![3] });
        assert_eq!(s.harvest.miners[&1].phase, Phase::Interrupted);
        send(&mut s, Request::Stop { ids: vec![1] });
        assert_eq!(s.harvest.miners[&1].phase, Phase::Stationed);
        send(&mut s, Request::Move { ids: vec![1], x: 10, y: 20 });
        send(&mut s, Request::Step { ticks: 1, selected: vec![1] });
        assert!(matches!(s.harvest.miners[&1].clock, WorkClock::PlayerMove(_)));
    }

    #[test]
    fn guard_and_explicit_gather_preserve_identity_even_at_equal_prices() {
        let mut s = session();
        assert!(s.can_gather(&[1], 10, 10));
        assert!(!s.can_gather(&[3], 10, 10));
        assert!(!s.can_gather(&[1, 4], 10, 10));
        assert!(!s.can_gather(&[1], 11, 10));
        for _ in 0..5 {
            send(
                &mut s,
                Request::Step {
                    ticks: 8,
                    selected: vec![],
                },
            );
        }
        assert_eq!(s.harvest.miners[&1].phase, Phase::Stationed);
        assert_eq!(s.harvest.miners[&1].cargo, 0);
        send(
            &mut s,
            Request::Gather {
                ids: vec![1, 3],
                x: 10,
                y: 10,
            },
        );
        assert_eq!(
            s.harvest.order_target(1),
            Some(OrderTarget::Move { x: 10, y: 10 })
        );
        assert!(s.player_order_target(3).is_none());
        send(
            &mut s,
            Request::Step {
                ticks: 1,
                selected: vec![],
            },
        );
        assert!(s.miner_view(1).unwrap().gathering.is_some());
        for ticks in [8, 8, 2] {
            send(&mut s, Request::Step { ticks, selected: vec![] });
            assert_eq!(s.harvest.miners[&1].cargo, 0);
        }
        send(&mut s, Request::Step { ticks: 1, selected: vec![] });
        let m = &s.harvest.miners[&1];
        assert_eq!((m.ore_loads, m.gem_loads, m.cargo), (0, 1, 17));
        assert_eq!(m.next_bail(), Some((ResourceKind::Gem, 17)));
        assert!(s.miner_view(1).unwrap().gathering.is_some());
        send(&mut s, Request::Stop { ids: vec![1] });
        assert_eq!(s.harvest.miners[&1].cargo, 17);
        assert!(s.miner_view(1).unwrap().gathering.is_none());
        assert!(s.harvest.order_target(1).is_none());
    }

    #[test]
    fn interrupted_miner_visits_move_until_stop_or_a_new_gather_order() {
        let mut s = session();
        assert!(s.set_map_resources(&[[9, 10, 11, 17]], &[]));
        s.rules.as_mut().unwrap().general.move_ticks = 3;
        s.rules.as_mut().unwrap().general.harvest_ticks = 90;
        assert!(s.battle.as_mut().unwrap().configure_motion(1, 8));
        let advance = |session: &mut BattleSession| {
            send(session, Request::Step { ticks: 1, selected: vec![1] });
            session.harvest.miners[&1].clock
        };
        send(&mut s, Request::Move { ids: vec![1], x: 10, y: 20 });
        let WorkClock::PlayerMove(first) = advance(&mut s) else {
            panic!("missing first Move visit");
        };
        assert!((4..=6).contains(&first));
        for _ in 2..first {
            assert_eq!(advance(&mut s), WorkClock::PlayerMove(first));
        }
        let WorkClock::PlayerMove(next) = advance(&mut s) else {
            panic!("missing second Move visit");
        };
        assert!((first + 3..=first + 5).contains(&next));
        send(&mut s, Request::Stop { ids: vec![1] });
        assert_eq!(advance(&mut s), WorkClock::Ready);
        send(&mut s, Request::Move { ids: vec![1], x: 10, y: 20 });
        assert!(matches!(advance(&mut s), WorkClock::PlayerMove(_)));
        send(&mut s, Request::Gather { ids: vec![1], x: 9, y: 10 });
        let WorkClock::Search(due) = advance(&mut s) else {
            panic!("Move must release the clock to Harvest");
        };
        let now = s.battle.as_ref().unwrap().tick_count();
        assert!((now + 90..=now + 92).contains(&due));
    }

    #[test]
    fn final_stride_keeps_the_mining_line_until_rest_and_a_new_move_takes_over() {
        let mut s = session();
        // Leave enough time between visits for the whole adjacent stride.
        s.rules.as_mut().unwrap().general.harvest_ticks = 180;
        assert!(s.battle.as_mut().unwrap().configure_motion(1, 8));
        send(&mut s, Request::Gather { ids: vec![1], x: 10, y: 11 });
        let mut saw_last_stride = false;
        for _ in 0..180 {
            send(&mut s, Request::Step { ticks: 1, selected: vec![1] });
            let battle = s.battle.as_ref().unwrap();
            let u = unit_by_sorted_id(battle.units(), 1).unwrap();
            if (u.x, u.y) != (10, 11) {
                continue;
            }
            assert!(battle.player_order_target(1).is_none());
            if !battle.worker_in_transit(1) {
                break;
            }
            saw_last_stride = true;
            assert_eq!(s.player_order_target(1), Some(OrderTarget::Move { x: 10, y: 11 }));
        }
        assert!(saw_last_stride);
        let miner = &s.harvest.miners[&1];
        assert_eq!(miner.phase, Phase::AtOre);
        assert!(matches!(miner.clock, WorkClock::Search(_)));
        assert!(s.player_order_target(1).is_none());
        assert!(s.miner_view(1).unwrap().gathering.is_none());
        send(&mut s, Request::Move { ids: vec![1], x: 16, y: 13 });
        send(&mut s, Request::Step { ticks: 1, selected: vec![1] });
        assert_eq!(s.player_order_target(1), Some(OrderTarget::Move { x: 16, y: 13 }));
        assert_eq!(s.harvest.miners[&1].phase, Phase::Interrupted);
        assert!(s.harvest.miners[&1].target_ore.is_none());
        assert_eq!(s.harvest.miners[&1].cargo, 0);
    }

    #[test]
    fn approach_uses_the_current_berth_without_retargeting_the_order() {
        let mut s = session();
        let dock = s.contextual_order(&[1], 2).unwrap();
        send(&mut s, dock);
        assert_eq!(s.player_order_target(1), Some(OrderTarget::Approach { target: 2 }));
        assert_eq!(s.approach_destination(1, 2), Some((5, 3)));
        assert_eq!(s.approach_destination(1, 4), None);
        assert_eq!(s.approach_destination(3, 2), None);

        // A queued worker cannot claim the current holder's berth.
        assert!(s.harvest.docks.try_reserve((2, 2), 3));
        assert_eq!(s.approach_destination(1, 2), None);
        s.harvest.docks.release_for(3);
        s.harvest.docks.clear_force(1);
        assert_eq!(s.approach_destination(1, 2), None);
        assert!(s.harvest.docks.try_reserve((2, 2), 1));
        assert_eq!(s.approach_destination(1, 2), Some((5, 3)));
        // An ownership change invalidates a cached berth before the economy pass.
        assert!(s.battle.as_mut().unwrap().power_capture(1, 1));
        assert_eq!(s.approach_destination(1, 2), None);
    }

    #[test]
    fn same_tick_replacement_releases_berth_and_preserves_the_last_command() {
        let mut s = session();
        assert!(s.contextual_order(&[1], 4).is_none());
        assert!(s.contextual_order(&[3], 2).is_none());
        let dock = s.contextual_order(&[1, 3], 2).unwrap();
        assert!(matches!(&dock,Request::Dock{ids,target:2} if ids == &[1]));
        send(&mut s, dock);
        assert_eq!(
            s.harvest.order_target(1),
            Some(OrderTarget::Approach { target: 2 })
        );
        assert_eq!(s.harvest.docks.forced_pad(1), Some((2, 2)));
        send(
            &mut s,
            Request::Gather {
                ids: vec![1],
                x: 10,
                y: 11,
            },
        );
        assert_eq!(s.harvest.docks.forced_pad(1), None);
        assert_eq!(s.approach_destination(1, 2), None);
        send(
            &mut s,
            Request::Move {
                ids: vec![1],
                x: 16,
                y: 13,
            },
        );
        send(
            &mut s,
            Request::Step {
                ticks: 1,
                selected: vec![],
            },
        );
        assert!(s.harvest.order_target(1).is_none());
        assert_eq!(s.harvest.miners[&1].phase, Phase::Interrupted);
        assert_eq!(
            s.player_order_target(1),
            Some(OrderTarget::Move { x: 16, y: 13 })
        );
    }
}
