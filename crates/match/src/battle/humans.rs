//! One world, one controller per human house. The active controller lends
//! its sidebar and sight to the existing command handlers. Only the view
//! translates the local house to the desktop's side zero.
use super::*;
use std::mem::swap;

#[derive(Default)]
pub(super) struct Human {
    pub(super) factory: Factory,
    pub(super) vision: Option<VisionState>,
    pub(super) screen: Option<ScreenSight>,
    satellite: vision::SatelliteSight,
    pending_chrono: Option<(usize, i32, i32, support::PowerOwner)>,
    home_center: Option<[i32; 3]>,
    building_delivery: Option<(u32, u32)>,
    packing: Vec<producer_orders::Packing>,
    feedback: feedback::SessionFeedback,
}

impl BattleSession {
    /// A defeated player can leave even while the other teams keep playing.
    pub fn local_human_defeated(&self) -> bool {
        self.settlement.defeated(self.local_side)
    }

    pub(super) fn open_humans(
        &mut self,
        seats: &[SkirmishSeat],
        countries: &[(u8, String)],
        default_faction: u8,
    ) {
        self.local_side = SIDE_PLAYER;
        self.humans.clear();
        let Some(battle) = &mut self.battle else {
            return;
        };
        for seat in seats.iter().filter(|s| s.cpu == 0 && s.side != SIDE_PLAYER) {
            let side = seat.side;
            let credits = self.settlement.players().seat(side).credits;
            if !battle.register_human_bank(side, credits) {
                continue;
            }
            let country = countries
                .iter()
                .find(|(s, _)| *s == side)
                .map(|(_, name)| name.as_str());
            let faction = country
                .and_then(|name| self.rules.as_ref()?.country(name))
                .and_then(|country| {
                    (0..=2).find(|&i| crate::rules::faction_side(i) == Some(country.side))
                })
                .unwrap_or(default_faction);
            let mut factory = Factory::new(faction);
            factory.set_country(country);
            if let Some(rules) = &self.rules {
                factory.set_max_tech(i32::from(rules.mp.tech_level));
                battle.select_human(side);
                factory.refresh(battle, rules, &self.unit_meta);
                battle.select_human(SIDE_PLAYER);
            }
            self.humans.insert(
                side,
                Human {
                    factory,
                    vision: self
                        .vision
                        .as_ref()
                        .map(|_| VisionState::new(self.width, self.height)),
                    screen: self.screen_sight.as_ref().map(ScreenSight::empty_like),
                    ..Default::default()
                },
            );
        }
    }

    /// Canonical side of the player at this machine.
    pub fn local_side(&self) -> u8 {
        self.local_side
    }

    /// The projection is an involution. It also maps desktop side IDs back to seats.
    pub fn view_side(&self, side: u8) -> u8 {
        Self::project_side(self.local_side, side)
    }

    pub(super) fn project_side(viewer: u8, side: u8) -> u8 {
        if side == SIDE_PLAYER {
            viewer
        } else if side == viewer {
            SIDE_PLAYER
        } else {
            side
        }
    }

    pub(super) fn actor(&self) -> u8 {
        self.battle.as_ref().map_or(SIDE_PLAYER, Battle::human_side)
    }

    /// Zero's state lives in the active slot unless another house is visiting.
    /// During a visit it is parked at the visitor's key, preserving sorted order.
    fn exchange_human(&mut self, side: u8) {
        let other = self.humans.get_mut(&side).expect("registered human");
        swap(&mut self.factory, &mut other.factory);
        swap(&mut self.vision, &mut other.vision);
        swap(&mut self.screen_sight, &mut other.screen);
        swap(&mut self.satellite, &mut other.satellite);
        swap(&mut self.support.pending_chrono, &mut other.pending_chrono);
        swap(&mut self.home_center, &mut other.home_center);
        swap(&mut self.building_delivery, &mut other.building_delivery);
        swap(&mut self.packing, &mut other.packing);
        swap(&mut self.feedback, &mut other.feedback);
    }

    pub(super) fn select_actor(&mut self, side: u8) {
        let current = self.actor();
        if current == side {
            return;
        }
        if current != SIDE_PLAYER {
            self.exchange_human(current);
        }
        if side != SIDE_PLAYER {
            self.exchange_human(side);
        }
        self.battle.as_mut().unwrap().select_human(side);
        self.support.select_human(side);
    }

    /// Iterate in the same order on every peer, irrespective of its camera.
    pub(super) fn visit_humans(&mut self, mut visit: impl FnMut(&mut Self)) {
        if self.humans.is_empty() {
            visit(self);
            return;
        }
        let prior = self.actor();
        self.select_actor(SIDE_PLAYER);
        visit(self);
        use rera21_profiles::seats::{ONLINE_INITIAL_SEATS, side_for_row};
        for side in (1..ONLINE_INITIAL_SEATS).filter_map(side_for_row) {
            if self.humans.contains_key(&side) {
                self.select_actor(side);
                visit(self);
            }
        }
        self.select_actor(prior);
    }

    pub(super) fn apply_human_sight(&mut self, side: u8, reveal: bool) {
        if !self.bindings.apply_side_sight(side, reveal) && !self.humans.contains_key(&side) {
            return;
        }
        let prior = self.actor();
        self.select_actor(side);
        if reveal {
            self.feed_whole_map();
        } else if let Some(vision) = self.vision.as_mut() {
            vision.apply_effect(SightEffect::Reset);
            if let Some(screen) = &mut self.screen_sight {
                screen.plane.apply_effect(SightEffect::Reset);
            }
        }
        self.select_actor(prior);
    }

    pub(super) fn stamp_humans(&self, stamp: &mut rera21_sim::battle::SyncStamp) {
        let current = self.actor();
        if current == SIDE_PLAYER {
            self.factory.stamp_production(stamp);
        } else {
            self.humans[&current].factory.stamp_production(stamp);
        }
        for (&side, other) in &self.humans {
            stamp.word(side.into());
            let factory = if side == current {
                &self.factory
            } else {
                &other.factory
            };
            factory.stamp_production(stamp);
        }
    }

    fn registered_human(&self, side: u8) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|battle| battle.skirmish_configured())
            && (side == SIDE_PLAYER || self.humans.contains_key(&side))
    }

    /// Set once after a successful canonical opening. This does not alter the world.
    pub fn set_local_human(&mut self, side: u8) -> bool {
        if !self.registered_human(side) {
            return false;
        }
        self.local_side = side;
        self.support.viewer = side;
        self.select_actor(side);
        true
    }

    /// Apply a room-attributed input. The step clock and session lifetime
    /// belong exclusively to the caller. A remote response never leaks its fog.
    pub fn dispatch_human(&mut self, side: u8, request: Request) -> BattleResponse {
        if !self.registered_human(side)
            || self.settlement.defeated(side)
            || self.battle.as_ref().is_some_and(|b| b.winner().is_some())
            || matches!(
                request,
                Request::Start(_) | Request::Step { .. } | Request::State {}
            )
        {
            return BattleResponse::error("invalid_request");
        }
        self.select_actor(side);
        let result = self.dispatch(request);
        self.select_actor(self.local_side);
        if side != self.local_side && matches!(result, BattleResponse::State { .. }) {
            self.recycle_response(result);
            return self.state();
        }
        result
    }

    /// Commit the route under the issuer's authority, retaining formation
    /// order, ownership and target visibility checks from the ordinary planner.
    pub fn commit_human_plan(&mut self, side: u8, steps: Vec<PlannedOrder>) -> bool {
        if !self.registered_human(side) || self.settlement.defeated(side) {
            return false;
        }
        self.select_actor(side);
        let ok = self.commit_plan(steps.into_iter());
        self.select_actor(self.local_side);
        ok
    }

    /// Resolve the command against the shared roster, independently of fog,
    /// renderer culling and the selection made on any one machine.
    pub fn cheer_human(&mut self, side: u8) -> bool {
        if !self.registered_human(side) || self.settlement.defeated(side) {
            return false;
        }
        self.select_actor(side);
        let ok = self.cheer_player();
        self.select_actor(self.local_side);
        ok
    }

    pub fn resign_human(&mut self, side: u8) -> bool {
        if !self.registered_human(side) {
            return false;
        }
        self.select_actor(SIDE_PLAYER);
        self.sync_side_funds();
        let ok = self.settlement.resign(
            self.battle.as_mut().unwrap(),
            self.rules.as_ref(),
            &self.unit_meta,
            side,
        );
        self.select_actor(self.local_side);
        ok
    }

    pub(super) fn external_balance<'a>(
        account: rera21_sim::battle::RepairAccount,
        mission: Option<&'a mut Mission>,
        opponents: &'a mut [opponent::Opponent],
    ) -> Option<&'a mut u32> {
        use rera21_sim::battle::RepairAccount;
        match account {
            RepairAccount::CampaignHouse(slot) => mission?.house_balance_mut(slot),
            RepairAccount::ComputerSeat(side) => opponents
                .iter_mut()
                .find(|o| o.side() == side)
                .map(|o| o.balance_mut()),
        }
    }

    /// Settle in simulation order. Check both ledgers before debiting so that
    /// several rays sharing a house cannot overdraw it or create credits.
    pub(super) fn settle_refinery_transfers(
        battle: &mut Battle,
        mut mission: Option<&mut Mission>,
        opponents: &mut [opponent::Opponent],
    ) {
        use rera21_sim::battle::EconomyAccount::{External, Human};
        for (payer, recipient, amount) in battle.take_refinery_transfers() {
            let mut balance = |owner| match owner {
                Human(side) => battle.human_credits(side),
                External(account) => {
                    Self::external_balance(account, mission.as_deref_mut(), opponents).map(|b| *b)
                }
            };
            let (Some(available), Some(held)) = (balance(payer), balance(recipient)) else {
                continue;
            };
            let paid = amount.min(available).min(u32::MAX - held);
            if paid == 0 {
                continue;
            }
            let mut external = |account, credit| {
                let bank = Self::external_balance(account, mission.as_deref_mut(), opponents)
                    .expect("validated ledger during settlement");
                if credit {
                    *bank += paid;
                } else {
                    *bank -= paid;
                }
            };
            match payer {
                Human(side) if !battle.spend_human(side, paid) => continue,
                Human(_) => (),
                External(account) => external(account, false),
            }
            match recipient {
                Human(side) => {
                    battle.grant_human(side, paid);
                }
                External(account) => external(account, true),
            }
        }
    }

    pub(super) fn local_result(&self, result: u8) -> u8 {
        if self.local_side == SIDE_PLAYER {
            return result;
        }
        self.battle.as_ref().map_or(result, |battle| {
            self.settlement.result_for(battle, self.local_side)
        })
    }
}
