//! Campaign TeamType script missions: assign / silent delete / building cover / threat /
//! transport vacancy polls for WaitUntilFullyLoaded, facility enter, chronoshift helpers,
//! and iron-curtain invulnerability clocks.
//! Outer script layer reissues idle members on a 15-tick cadence when targets are lost.

use super::{
    Battle, KIND_BASE, KIND_INFANTRY, KIND_TANK, Order, SIDE_ALLY, SIDE_ENEMY, SIDE_NEUTRAL,
    SIDE_PLAYER, engineers::Errand, kind_stats, maneuvers::Maneuver,
};

/// A waypoint explicitly designates its occupant. Patrols and quarry
/// searches instead acquire contacts using the acting house's treaties.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptTarget {
    Contact(u32),
    Waypoint(u32),
}

impl ScriptTarget {
    pub(super) fn id(self) -> u32 {
        match self {
            Self::Contact(id) | Self::Waypoint(id) => id,
        }
    }
}

/// Current mobile missions that affect team admission.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecruitMission {
    Sleep,
    Hunt,
    Sticky,
    AreaGuard,
    Guard,
    Enter,
    Move,
    Attack,
    Unload,
    Harvest,
    /// On the way into a building: occupiers, spies and engineers.
    Capture,
}

/// Who holds a building. A house can place units on more than one side, and
/// buildings of maps without houses are told apart by their side only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Holder {
    side: u8,
    house: Option<u32>,
}

impl Holder {
    pub fn same_as(self, other: Self) -> bool {
        match (self.house, other.house) {
            (Some(a), Some(b)) => a == b,
            _ => self.side == other.side,
        }
    }
}

impl Battle {
    /// Mean field position, snapped to the centre of the containing cell.
    /// Cargo stays in the team but contributes no independent position.
    pub fn script_team_center(&self, members: &[u32]) -> Option<[i32; 2]> {
        self.team_center(members, |_| true)
    }

    /// Units waiting outside the open map can be recruited. They do not
    /// anchor a search for other members until they enter the play area.
    pub fn script_recruit_center(&self, members: &[u32]) -> Option<[i32; 2]> {
        self.team_center(members, |i| self.entered_play_area(i))
    }

    fn team_center(&self, members: &[u32], include: impl Fn(usize) -> bool) -> Option<[i32; 2]> {
        let (mut x, mut y, mut n) = (0_i64, 0_i64, 0_i64);
        for &id in members {
            let Some(i) = self.index_of(id) else { continue };
            if !self.on_recruit_roster(i) || self.is_carried(id) || !include(i) {
                continue;
            }
            let [px, py, _] = self.surface_position_at(i).0;
            x += i64::from(px);
            y += i64::from(py);
            n += 1;
        }
        if n == 0 {
            return None;
        }
        let cell = |sum: i64| ((sum / n + 128).div_euclid(256) * 256) as i32;
        Some([cell(x), cell(y)])
    }

    fn team_rally_zone(&mut self, side: u8, members: &[u32]) -> Option<(i32, i32, [i32; 3])> {
        // Prefer the formation centre. If its terrain or occupants prevent
        // entry, rally on the first field member in task order instead.
        let anchor = members.iter().find_map(|&id| {
            let i = self.index_of(id)?;
            (self.units[i].side == side && self.on_recruit_roster(i) && !self.is_carried(id))
                .then_some(i)
        })?;
        let [cx, cy] = self.team_center(members, |i| self.units[i].side == side)?;
        self.ensure_occupancy();
        let (x, y) = (cx / 256, cy / 256);
        let unit = &self.units[anchor];
        Some(if self.passable_for(x, y, unit.id) {
            (x, y, self.rally_point(x, y))
        } else {
            (unit.x, unit.y, self.object_center_256(anchor))
        })
    }

    fn within_rally_zone(pos: [i32; 3], zone: [i32; 3], limit: u64) -> bool {
        let distance = (0..3).fold(0u64, |sum, axis| {
            sum.saturating_add(u64::from(pos[axis].abs_diff(zone[axis])).pow(2))
        });
        super::range_square(distance) < limit
    }

    /// A descending member measures Stray in three dimensions. Navigation
    /// accepts the destination immediately but cannot advance until touchdown.
    pub fn script_drop_rally(&mut self, side: u8, id: u32, released: &[u32], stray: u32) {
        let Some(i) = self.index_of(id) else { return };
        if !self.campaign
            || self.winner.is_some()
            || self.units[i].side != side
            || !self.units[i].has_combat_position()
            || !self.parachuting_at(i)
            || !self.accepts_move_destination(i)
            || self.agents[i].order != Order::Idle
        {
            return;
        }
        let Some((x, y, zone)) = self.team_rally_zone(side, released) else {
            return;
        };
        let limit = (u64::from(stray) + 1).saturating_pow(2);
        if !Self::within_rally_zone(self.object_center_256(i), zone, limit) {
            self.order_ids.clear();
            self.order_ids.push(id);
            self.commit_side_move(x, y, super::MoveSource::DropRally);
        }
    }

    pub(super) fn drop_rally_at(&self, i: usize) -> bool {
        self.agents[i].outside_source == super::MoveSource::DropRally
            && matches!(self.agents[i].order, Order::Move { .. })
    }

    pub fn drop_rally_pending(&self, id: u32) -> bool {
        self.index_of(id).is_some_and(|i| self.drop_rally_at(i))
    }

    /// A timed guard keeps gathering after the first landing. Released
    /// passengers contribute to the centre, but only the sorted ground
    /// roster can receive orders. Active routes outside Stray stay intact.
    pub fn maintain_drop_guard(&mut self, side: u8, released: &[u32], landed: &[u32], stray: u32) {
        if !self.campaign || self.winner.is_some() || released.len() < 2 {
            return;
        }
        // A temporary change of control only affects this visit. The
        // assignment itself survives until the member leaves the group.
        let mut active = core::mem::take(&mut self.order_ids);
        active.clear();
        active.extend(released.iter().copied().filter(|&id| {
            self.index_of(id).is_some_and(|i| {
                self.units[i].side == side
                    && self.units[i].has_combat_position()
                    && !self.is_controlled(id)
                    && (landed.binary_search(&id).is_ok()
                        || (self.parachuting_at(i) && self.drop_rally_at(i)))
            })
        }));
        if active.len() >= 2
            && let Some((x, y, zone)) = self.team_rally_zone(side, &active)
        {
            let limit = (u64::from(stray) + 1).saturating_pow(2);
            active.retain(|&id| {
                let Some(i) = self.index_of(id) else {
                    return false;
                };
                let a = &self.agents[i];
                if self.parachuting_at(i)
                    || self.is_carried(id)
                    || a.sleeping
                    || a.hunting
                    || a.maneuver != Maneuver::None
                    || self.is_area_watch(i)
                    || !self.accepts_move_destination(i)
                {
                    return false;
                }
                if Self::within_rally_zone(self.object_center_256(i), zone, limit) {
                    // Drop the navigation goal, keeping the current stride,
                    // its reserved spot and the guard's weapon clocks.
                    if matches!(a.order, Order::Move { .. })
                        && matches!(
                            a.outside_source,
                            super::MoveSource::Script | super::MoveSource::DropRally
                        )
                    {
                        self.agents[i].order = Order::Idle;
                        self.agents[i].path_outside = false;
                    }
                    return false;
                }
                a.move_cooldown == 0
                    && a.order == Order::Idle
                    && (self.units[i].x, self.units[i].y) != (x, y)
            });
            self.order_ids = active;
            self.commit_side_move(x, y, super::MoveSource::Script);
        } else {
            active.clear();
            self.order_ids = active;
        }
    }

    /// A timed guard reasserts its post after local scatter. Keep the
    /// member's weapon and scan clocks, and leave independent patrols alone.
    pub fn maintain_script_guard(&mut self, side: u8, members: &[u32], stray: u32) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        let mut rally = None;
        let limit = (u64::from(stray) + 1).saturating_pow(2);
        for &id in members {
            let Some(i) = self.index_of(id) else { continue };
            let a = &self.agents[i];
            // The altitude of a hovering member counts towards Stray.
            // Only a temporary reply yields to the team here; unrelated
            // attack orders have already released the contact.
            if let super::jumpjet::FlightContact::Reply(target) = a.scan.flight
                && a.order == (Order::Attack { target })
                && self.units[i].side == side
                && self.hover_reply_valid(i, target)
            {
                let Some((_, _, zone)) =
                    *rally.get_or_insert_with(|| self.team_rally_zone(side, members))
                else {
                    return;
                };
                if Self::within_rally_zone(self.object_center_256(i), zone, limit) {
                    self.renew_hover_post(i, target);
                }
                continue;
            }
            // An active building approach owns its own GuardMove.
            if a.maneuver != Maneuver::GuardMove
                || a.engineer_target.is_some()
                || !matches!(a.order, Order::Move { .. })
                || !self.units[i].has_combat_position()
                || self.units[i].side != side
                || self.is_area_watch(i)
                || self.is_carried(id)
            {
                continue;
            }
            let Some((_, _, zone)) =
                *rally.get_or_insert_with(|| self.team_rally_zone(side, members))
            else {
                return;
            };
            if Self::within_rally_zone(self.object_center_256(i), zone, limit) {
                self.agents[i].order = Order::Idle;
                self.clear_maneuver(i);
            }
        }
    }

    pub fn script_regroup(&mut self, side: u8, members: &[u32], stray: u32) -> bool {
        if members.len() < 2 {
            return true;
        }
        let Some((x, y, zone)) = self.team_rally_zone(side, members) else {
            return false;
        };
        let limit = (u64::from(stray) + 1).saturating_pow(2);
        let mut together = true;
        for &id in members {
            let Some(i) = self.index_of(id) else { continue };
            if !self.units[i].has_combat_position()
                || self.units[i].side != side
                || self.is_carried(id)
            {
                continue;
            }
            let pos = self.object_center_256(i);
            let moving = matches!(self.agents[i].order, Order::Move { .. });
            let watching = self.is_area_watch(i);
            if Self::within_rally_zone(pos, zone, limit)
                || (watching && matches!(self.agents[i].order, Order::Guard { .. }))
            {
                if !watching && moving {
                    self.script_stop(side, &[id]);
                }
                continue;
            }
            // Only a new destination request holds the group in this phase.
            // Keep live routes. A fresh order packs up a stationary infantry
            // stance through the same path as the next scripted waypoint.
            if !moving {
                together = false;
                if !self.deployment_blocks_move(i) {
                    let goal = if self.passable_for(x, y, id) {
                        (x, y)
                    } else {
                        // A mobile assembly target can occupy its own cell.
                        // Pick its reachable edge on this member's approach.
                        (y - 1..=y + 1)
                            .flat_map(|cy| (x - 1..=x + 1).map(move |cx| (cx, cy)))
                            .filter(|&(cx, cy)| self.passable_for(cx, cy, id))
                            .min_by_key(|&(cx, cy)| {
                                let dx = i64::from(cx) * 256 - i64::from(pos[0]);
                                let dy = i64::from(cy) * 256 - i64::from(pos[1]);
                                dx * dx + dy * dy
                            })
                            .unwrap_or((x, y))
                    };
                    self.script_move(side, &[id], goal.0, goal.1);
                }
            }
        }
        together
    }

    fn on_recruit_roster(&self, i: usize) -> bool {
        self.units[i].has_combat_position()
    }

    /// Only used while filling a team slot. Read live orders so a wake, cancel
    /// or new command can restore eligibility without a second mission clock.
    pub fn recruit_mission(&self, id: u32, exclude_engaged: bool) -> Option<RecruitMission> {
        let i = self.index_of(id)?;
        let a = &self.agents[i];
        if !self.on_recruit_roster(i) {
            return None;
        }
        let entering = self.entry_pending_unit(id);
        if exclude_engaged
            && (entering
                || self.bunker_vehicle_link(i).is_some()
                || self.is_draining(id)
                || self.is_magnet_lifted(id))
        {
            return None;
        }
        if self.aircraft_ammo(id).is_some_and(|(left, _)| left == 0)
            && a.spec.is_some_and(|s| s.damage != 0)
        {
            return None;
        }
        Some(self.mobile_mission(i, entering))
    }

    /// The production census asks about current orders only. A temporary
    /// inability to join a particular group does not create a new vacancy.
    pub fn inventory_mission(&self, id: u32) -> Option<RecruitMission> {
        let i = self.index_of(id)?;
        self.on_recruit_roster(i)
            .then(|| self.mobile_mission(i, self.entry_pending_unit(id)))
    }

    fn mobile_mission(&self, i: usize, entering: bool) -> RecruitMission {
        let a = &self.agents[i];
        let id = self.units[i].id;
        if a.sleeping {
            RecruitMission::Sleep
        } else if entering || self.scenario_pending(id) {
            RecruitMission::Enter
        } else if self.entering_structure(i) {
            RecruitMission::Capture
        } else if self.landed_unload_active(i) {
            RecruitMission::Unload
        } else if a.hunting {
            RecruitMission::Hunt
        } else {
            match a.order {
                Order::AreaUnload => RecruitMission::Unload,
                Order::Attack { .. } | Order::AttackGround { .. } => RecruitMission::Attack,
                Order::Move { .. } if self.walking_to_post(i) => RecruitMission::AreaGuard,
                Order::Move { .. } | Order::Repair { .. } => RecruitMission::Move,
                _ => self.stationary_mission(i),
            }
        }
    }

    /// Neither a standing order nor a guard's temporary evasive step tells
    /// us which mission owns the unit. Keep this independent of navigation.
    pub(super) fn stationary_mission(&self, i: usize) -> RecruitMission {
        let a = &self.agents[i];
        if a.waiting_harvest || (a.worker && a.ground_guard.is_none()) {
            RecruitMission::Harvest
        } else if self.is_sticky_watch(i) {
            RecruitMission::Sticky
        } else if self.is_area_watch(i) {
            RecruitMission::AreaGuard
        } else {
            RecruitMission::Guard
        }
    }

    /// A placed Harvest task may have no matching economy driver. Preserve
    /// it until another order instead of silently putting the unit on Guard.
    pub fn wait_for_harvest(&mut self, id: u32) {
        if let Some(i) = self.index_of(id)
            && self.units[i].kind == super::KIND_TANK
            && self.agents[i].order == Order::Idle
        {
            self.agents[i].waiting_harvest = true;
        }
    }
}

/// ScenarioMissionType::Sleep
const MISSION_SLEEP: i32 = 0;
/// ScenarioMissionType::Attack
const MISSION_ATTACK: i32 = 1;
/// ScenarioMissionType::Guard — in-range only, never chase.
const MISSION_GUARD: i32 = 5;
const MISSION_STICKY: i32 = 6;
/// ScenarioMissionType::AreaGuard — weapon-range watch; Attack may chase briefly.
const MISSION_AREA_GUARD: i32 = 11;
/// ScenarioMissionType::Stop
const MISSION_STOP: i32 = 13;
/// ScenarioMissionType::Ambush
const MISSION_AMBUSH: i32 = 14;
/// ScenarioMissionType::Hunt — map-wide seek.
const MISSION_HUNT: i32 = 15;
/// ScenarioMissionType::Wait
const MISSION_WAIT: i32 = 28;
/// ScenarioMissionType::AttackMove
const MISSION_ATTACK_MOVE: i32 = 29;

/// EnterGrinder (60).
pub const FACILITY_GRINDER: u8 = 60;
/// EnterTankBunker (61).
pub const FACILITY_TANK_BUNKER: u8 = 61;
/// EnterBioReactor (62).
pub const FACILITY_BIO_REACTOR: u8 = 62;
/// EnterBattleBunker (63).
pub const FACILITY_BATTLE_BUNKER: u8 = 63;

impl Battle {
    /// Campaign script mission for living idle units of `side`.
    /// Side 0/1 only engage the opposing combatant; side 2 stays passive; neutrals ignored.
    pub fn script_assign(&mut self, side: u8, ids: &[u32], mission: i32) {
        if !self.campaign || self.winner.is_some() || side == SIDE_NEUTRAL {
            return;
        }
        self.issue_mission(side, ids, mission, Self::script_foe_side(side));
    }

    pub fn ai_team_assign(&mut self, side: u8, ids: &[u32], mission: i32, enemy: Option<u8>) {
        if self.ai_team_active(side) {
            let foe = enemy.filter(|&owner| self.is_combatant(owner) && !self.allied(side, owner));
            self.issue_mission(side, ids, mission, foe);
        }
    }

    pub fn ai_area_guard(&mut self, side: u8, id: u32) {
        self.ai_team_assign(side, &[id], MISSION_AREA_GUARD, None);
    }

    fn issue_mission(&mut self, side: u8, ids: &[u32], mission: i32, foe: Option<u8>) {
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            // A boarding unit stays on the team. Only a later refresh after
            // reentry may replace its mission or use it as a search origin.
            if u.side != side || !u.has_combat_position() {
                continue;
            }
            if !matches!(self.agents[i].order, Order::Idle) {
                continue;
            }
            // A script may replace an uncommitted search, but not an
            // existing target or route. Reissuing Hunt retains its timer.
            if self.agents[i].hunting {
                match mission {
                    MISSION_HUNT => continue,
                    MISSION_SLEEP | MISSION_WAIT | MISSION_STOP | MISSION_AREA_GUARD
                    | MISSION_STICKY | MISSION_GUARD | MISSION_ATTACK | MISSION_AMBUSH
                    | MISSION_ATTACK_MOVE => self.agents[i].hunting = false,
                    _ => continue,
                }
                self.agents[i].landing_search = false;
            }
            self.assign_mission_at(i, mission, foe);
        }
    }

    /// Retire the previous shared contact when a patrol changes destination.
    /// An individual member may already have chosen a different target.
    pub fn script_release_patrol_contact(&mut self, side: u8, members: &[u32], previous: u32) {
        if !self.campaign || self.winner.is_some() {
            return;
        }
        for &id in members {
            let Some(i) = self.index_of(id) else { continue };
            if self.units[i].side == side
                && matches!(self.weapon_order(i), Order::Guard { target } | Order::Attack { target } if target == previous)
            {
                self.release_weapon_contact(i);
            }
        }
    }

    /// A team reads the contact already acquired by the weapon. Checking a
    /// waypoint must not run a second search or consume another random draw.
    /// A new destination cancels the old route, even when this member is
    /// exempt from the new move because it has a target.
    pub fn script_waypoint_contact(&mut self, side: u8, id: u32, dispatch: bool) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if !self.campaign
            || self.winner.is_some()
            || self.units[i].side != side
            || !self.units[i].has_combat_position()
            || self.grip_blocks_action(i)
            || self.is_carried(id)
            || self.agents[i].sleeping
        {
            return false;
        }
        let (Order::Guard { target } | Order::Attack { target }) = self.weapon_order(i) else {
            return false;
        };
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        if !self.units[ti].has_combat_position()
            || !self.hostile_contact(i, ti)
            || !self.tracked_target_visible(i, ti)
            || !self.can_engage_target(i, ti)
        {
            return false;
        }
        if matches!(self.agents[i].maneuver, Maneuver::WaypointReply { .. })
            && !self.maneuver_target_valid(i, target)
        {
            return false;
        }
        if dispatch && matches!(self.agents[i].order, Order::Move { .. }) {
            self.script_stop(side, &[id]);
            self.agents[i].order = Order::Guard { target };
        }
        true
    }

    /// Only the wounded mover interrupts its own scripted route. Use the
    /// normal response checks, including concealment and NoRetaliation.
    pub fn script_answer_fire(
        &mut self,
        side: u8,
        id: u32,
        source: u32,
        owner: u8,
        engage: bool,
    ) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let a = &self.agents[i];
        let Order::Move { x, y } = a.order else {
            return false;
        };
        if !self.campaign
            || self.winner.is_some()
            || self.units[i].side != side
            || a.worker
            || a.outside_source != super::MoveSource::Script
            || a.maneuver != Maneuver::None
            || self.grip_blocks_action(i)
            || !self.has_weapon(i)
            || self
                .retaliation_source(i, source, owner)
                .is_none_or(|si| !self.can_engage_target(i, si))
        {
            return false;
        }
        if self.air_target(i) {
            // The team retains its waypoint. The gun can track a reply
            // during this leg, without switching to ground pathfinding.
            if !self.scripted_hover_move(i) || !self.jet_profile(i).hover_attack {
                return false;
            }
            self.queue_hover_reply(i, source);
            return true;
        }
        self.stop_ground_track(i);
        self.agents[i].firing_goal = None;
        self.begin_counterattack(i, source);
        self.agents[i].maneuver = Maneuver::WaypointReply {
            x,
            y,
            engage: engage && !self.player_controls_at(i),
        };
        true
    }

    /// Only an in-range reply can take precedence over a patrol's shared target.
    pub fn script_patrol_reply(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.keeps_patrol_reply(i))
    }

    /// A temporary loss of control can clear a move without reaching its goal.
    pub fn script_move_suspended(&self, id: u32) -> bool {
        self.index_of(id)
            .is_some_and(|i| self.units[i].hp > 0 && self.grip_blocks_action(i))
    }

    /// A blocked sea lane is not an arrival or a failed script action.
    /// A map expansion can reopen the channel under the current order.
    pub fn script_waiting_for_channel(&mut self, id: u32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 || !self.naval_waypoint_inside(i) {
            return false;
        }
        let super::Order::Move { x, y } = self.agents[i].order else {
            return false;
        };
        self.with_path_playable_gate(true, |b| b.waterway_closed(i, x, y))
    }

    /// An outbound waypoint retires units as they cross the playable edge.
    /// The cell reserved for the next stride is not an arrival. Track each
    /// member separately so incoming reinforcements can start outside.
    pub fn script_departures(
        &mut self,
        side: u8,
        ids: &[u32],
        waypoint: (i32, i32),
        departed: &mut alloc::vec::Vec<u32>,
    ) {
        departed.clear();
        let (x, y) = waypoint;
        if !self.campaign
            || self.winner.is_some()
            || side == SIDE_NEUTRAL
            || self.cell_playable(x, y)
            || self.cell_index(x, y).is_none()
        {
            return;
        }
        for &id in ids {
            let Some(i) = self.index_of(id) else { continue };
            let unit = &self.units[i];
            if unit.side != side || !unit.has_combat_position() || unit.kind == KIND_BASE {
                continue;
            }
            let Some([cx, cy, _]) = self.sight_origin(i) else {
                continue;
            };
            if self.cell_playable(cx, cy) {
                self.agents[i].entered_playfield = true;
            } else if self.agents[i].entered_playfield {
                departed.push(id);
            }
        }
        if !departed.is_empty() {
            self.script_delete(side, departed);
        }
    }

    /// Silently remove living non-building members of `side`. Clears occupancy, cargo, and
    /// mind-control links; other units are left alone (victims of a deleted controller restore).
    pub fn script_delete(&mut self, side: u8, ids: &[u32]) {
        if !self.campaign || self.winner.is_some() || side == SIDE_NEUTRAL || ids.is_empty() {
            return;
        }
        self.order_ids.clear();
        for &id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            let u = self.units[i];
            if u.side == side && u.hp > 0 && u.kind != KIND_BASE {
                self.order_ids.push(id);
            }
        }
        self.order_ids.sort_unstable();
        self.order_ids.dedup();
        if self.order_ids.is_empty() {
            return;
        }
        let doomed = core::mem::take(&mut self.order_ids);
        self.cancel_boarding(&doomed);
        self.cancel_capture(&doomed);
        self.cancel_garrison(&doomed);
        for &id in &doomed {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            self.agents[i].order = Order::Idle;
            self.agents[i].retaliate = false;
            self.agents[i].maneuver = Maneuver::None;
            self.agents[i].garrison_target = None;
            self.agents[i].engineer_target = None;
            self.occ_clear_unit_cells(i);
            self.units[i].hp = 0;
            // A departure also takes its attached charge off the map.
            self.take_charge(id);
            self.record_campaign_event(super::CampaignEvent::Deleted { id });
        }
        self.release_lost_control();
        self.cull_passengers_without_escape(&doomed);
        self.order_ids = doomed;
        self.cull_dead();
    }

    /// Resolve the occupied layer once, when the team starts attacking a waypoint.
    /// The same index records each foundation cell and keeps bridge traffic separate.
    pub fn script_waypoint_target(
        &mut self,
        side: u8,
        members: &[u32],
        x: i32,
        y: i32,
    ) -> Option<u32> {
        let target = self.script_waypoint_occupant(x, y)?;
        self.script_can_attack_target(side, members, ScriptTarget::Waypoint(target))
            .then_some(target)
    }

    /// An occupied but ineligible cell is not a ground-fire instruction.
    pub fn script_waypoint_occupant(&mut self, x: i32, y: i32) -> Option<u32> {
        let cell = self.cell_index(x, y)?;
        self.ensure_occupancy();
        let mark = self.deck_mark(cell, self.high_deck_at(cell));
        Some(self.units.get(mark.checked_sub(1)? as usize)?.id)
    }

    /// Team membership does not make a tactical side a diplomatic identity.
    pub fn script_can_attack(&self, side: u8, members: &[u32], target: u32) -> bool {
        self.script_can_attack_target(side, members, ScriptTarget::Contact(target))
    }

    pub fn script_can_attack_target(
        &self,
        side: u8,
        members: &[u32],
        target: ScriptTarget,
    ) -> bool {
        if !self.campaign || self.winner.is_some() {
            return false;
        }
        let Some(ti) = self.index_of(target.id()) else {
            return false;
        };
        self.units[ti].has_combat_position()
            && members.iter().any(|&id| {
                self.index_of(id).is_some_and(|i| {
                    let u = self.units[i];
                    u.side == side
                        && u.has_combat_position()
                        && self.script_weapon_target(i, ti, target)
                })
            })
    }

    pub(super) fn script_hostile_fire(&self, i: usize, ti: usize, target: ScriptTarget) -> bool {
        self.hostile_contact(i, ti)
            && !(matches!(target, ScriptTarget::Waypoint(_)) && self.mends(i))
    }

    pub(super) fn script_weapon_target(&self, i: usize, ti: usize, target: ScriptTarget) -> bool {
        if self.script_hostile_fire(i, ti, target) {
            if self.is_draining(self.units[i].id) || self.drain_station_busy(i, ti) {
                return false;
            }
            self.can_engage_target(i, ti) || self.c4_pair(i, ti)
        } else if matches!(target, ScriptTarget::Waypoint(_)) && self.mends(i) {
            // An explicit waypoint can direct a restorative weapon at an
            // opposing unit, but cannot grant offensive fire at an ally.
            self.repair_armament(i, ti).is_some()
        } else {
            self.repair_weapon(i, ti).is_some()
        }
    }

    /// Whether a script line that names a building type may send `member`'s team
    /// to `target`. Declared allies are left out, except passive owners: that is
    /// how a map sends its own civilians indoors.
    pub fn script_structure_open(&self, member: u32, target: u32) -> bool {
        let (Some(i), Some(ti)) = (self.index_of(member), self.index_of(target)) else {
            return false;
        };
        self.units[ti].hp > 0
            && self.units[ti].kind == KIND_BASE
            && (self.passive_owner(ti) || !self.declared_ally(i, ti))
    }

    /// The current holder of a living building.
    pub fn structure_holder(&self, id: u32) -> Option<Holder> {
        let i = self.index_of(id).filter(|&i| self.units[i].hp > 0)?;
        Some(Holder {
            side: self.units[i].side,
            house: self.controlling_house(i),
        })
    }

    /// Whether anyone is left to work on a building line. Members inside a
    /// transport or a building do not count, nor does an aircraft that has
    /// spent its ammunition. A boarding attacker still counts here even
    /// while it cannot take a new order or lead a spatial search.
    pub fn script_team_ready(&self, ids: &[u32]) -> bool {
        ids.iter().any(|&id| {
            self.index_of(id).is_some_and(|i| self.units[i].hp > 0)
                && self.aircraft_ammo(id).is_none_or(|(left, _)| left > 0)
        })
    }

    /// The building of a team's line has a new owner. Attackers stop there, and
    /// members on their way inside walk on.
    pub fn script_leave_structure(&mut self, side: u8, ids: &[u32], target: u32) {
        let attackers: alloc::vec::Vec<u32> = ids
            .iter()
            .copied()
            .filter(|&id| {
                self.index_of(id)
                    .is_some_and(|i| self.agents[i].order == Order::Attack { target })
            })
            .collect();
        self.script_stop(side, &attackers);
    }

    /// Walking into a building, whichever line sent the member there.
    pub(super) fn entering_structure(&self, i: usize) -> bool {
        let a = &self.agents[i];
        a.garrison_target.is_some()
            || (a.engineer_target.is_some() && a.scan.errand != Errand::Guard)
    }

    /// An engineer that found nothing to do in the building is walking out again.
    fn stepping_off(&self, i: usize, ti: usize) -> bool {
        self.agents[i].special.engineer
            && matches!(self.agents[i].order, Order::Move { .. })
            && self.on_shelter_footprint(i, ti)
    }

    /// Send a team at one building. Occupiers take a free seat, spies slip in,
    /// engineers claim or repair it, and the others attack it unless their
    /// house is allied to the owner. Members of a house under human control do
    /// not go inside, they only attack. Members already under way keep their
    /// orders, so this can run every step.
    /// Returns whether everyone on the field has something to do.
    pub fn script_engage_structure(&mut self, side: u8, ids: &[u32], target: u32) -> bool {
        if !self.campaign || self.winner.is_some() {
            return false;
        }
        let mut all = true;
        for &id in ids {
            let Some(ti) = self.index_of(target).filter(|&ti| self.units[ti].hp > 0) else {
                return false;
            };
            let Some(i) = self.index_of(id) else { continue };
            let u = self.units[i];
            if u.side != side || !u.has_combat_position() {
                continue;
            }
            if matches!(self.agents[i].order, Order::Attack { .. })
                || self.entering_structure(i)
                || self.stepping_off(i, ti)
            {
                continue;
            }
            all &= (!self.player_controls_at(i) && self.enter_objective(i, ti))
                || self.attack_objective(i, ti);
        }
        all
    }

    fn enter_objective(&mut self, i: usize, ti: usize) -> bool {
        self.script_enter_shelter(self.units[i].id, self.units[ti].id)
            || self.begin_spy_visit(i, ti)
            || self.begin_script_errand(i, ti)
    }

    fn attack_objective(&mut self, i: usize, ti: usize) -> bool {
        if self.declared_ally(i, ti) || !(self.can_engage_target(i, ti) || self.c4_pair(i, ti)) {
            return false;
        }
        self.order_ids.clear();
        self.order_ids.push(self.units[i].id);
        self.cancel_boarding_for_orders();
        super::turret::cancel_body_turning(&mut self.agents[i].body);
        self.assign_explicit_attack(i, self.units[ti].id);
        if !self.hostile_contact(i, ti) {
            self.agents[i].explicit_fire = Some(super::ExplicitFire::Objective);
        }
        true
    }

    /// Whether cell `(x, y)` lies on the reserved footprint of living building `id`.
    /// Without a reserved footprint, only the anchor cell counts.
    pub fn building_covers(&self, id: u32, x: i32, y: i32) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        let u = self.units[i];
        if u.hp <= 0 || u.kind != KIND_BASE {
            return false;
        }
        match self.footprint(id) {
            Some(fp) => {
                x >= u.x && y >= u.y && x < u.x.saturating_add(fp.w) && y < u.y.saturating_add(fp.h)
            }
            None => u.x == x && u.y == y,
        }
    }

    /// Deterministic integer threat from the bound primary (or kind default) weapon damage.
    /// Not equivalent to the full skirmish / path threat system.
    pub fn script_threat(&self, id: u32) -> u32 {
        let Some(i) = self.index_of(id) else {
            return 0;
        };
        if self.units[i].hp <= 0 {
            return 0;
        }
        let damage = match self.agents[i].spec.as_ref() {
            Some(spec) => spec.damage,
            None => kind_stats(self.units[i].kind).damage,
        };
        damage.max(0) as u32
    }

    /// Free transport seats on living carrier `id` for WaitUntilFullyLoaded (43).
    ///
    /// Uses lift capacity minus boarded passenger headcount (limbo cargo only —
    /// pending approach seats do not reduce vacancies, matching native
    /// `Passengers − transportTrait.units.length`). Capacity 0 → 0 vacancies
    /// (non-carriers never block the wait).
    ///
    /// TODO(compat): native vacancy is pure headcount against Rules `Passengers`;
    /// when passenger `Size` > 1 this size-capacity binding can diverge until a
    /// dedicated seat-count field is bound beside lift size capacity.
    pub fn script_transport_vacancies(&self, id: u32) -> u32 {
        let Some(i) = self.index_of(id) else {
            return 0;
        };
        if self.units[i].hp <= 0 {
            return 0;
        }
        let capacity = u32::from(self.agents[i].lift[0]);
        if capacity == 0 {
            return 0;
        }
        capacity.saturating_sub(self.passenger_count(id))
    }

    /// True when any listed living member still has transport vacancies.
    /// Script opcode 43 keeps the line while this is true.
    pub fn script_any_transport_vacancies(&self, ids: &[u32]) -> bool {
        ids.iter()
            .any(|&id| self.script_transport_vacancies(id) > 0)
    }

    /// Structural admission for script facility enter (60–63).
    ///
    /// `marks` packs AbilityProfile gates: bit0 grinding, bit1 bunker, bit2 infantry
    /// absorb, bit3 unit absorb, bit4 battle bunker. Zero marks reject 60–62 so an
    /// unmarked own building is never treated as a grinder / dock / absorb pad.
    pub fn script_facility_ok(&self, unit: u32, building: u32, kind: u8, marks: u8) -> bool {
        let Some(ui) = self.index_of(unit) else {
            return false;
        };
        let Some(bi) = self.index_of(building) else {
            return false;
        };
        let u = self.units[ui];
        let b = self.units[bi];
        if !u.has_combat_position() || b.hp <= 0 || b.kind != KIND_BASE || u.kind == KIND_BASE {
            return false;
        }
        if self.is_carried(unit) {
            return false;
        }
        let grinding = marks & 1 != 0;
        let bunker = marks & 2 != 0;
        let infantry_absorb = marks & 4 != 0;
        let unit_absorb = marks & 8 != 0;
        let battle_bunker = marks & 16 != 0;
        match kind {
            FACILITY_GRINDER => {
                if !grinding {
                    return false;
                }
                if !(u.kind == KIND_INFANTRY || u.kind == KIND_TANK) {
                    return false;
                }
                b.side == u.side
            }
            FACILITY_TANK_BUNKER => {
                let berth = super::BuildingUse::TankBunker;
                bunker
                    && b.side == u.side
                    && self.facility_structure_ok(bi, berth)
                    && self.team_facility_accepts(ui, bi, berth)
            }
            FACILITY_BIO_REACTOR => {
                if b.side != u.side {
                    return false;
                }
                let absorb_ok = (u.kind == KIND_INFANTRY && infantry_absorb)
                    || (u.kind == KIND_TANK && unit_absorb);
                if !absorb_ok || !self.same_owner(ui, bi) {
                    return false;
                }
                if self.is_walking_infantry(ui) {
                    let use_kind = super::BuildingUse::BioReactor;
                    return self.facility_structure_ok(bi, use_kind)
                        && self.team_facility_accepts(ui, bi, use_kind);
                }
                let cap = self.agents[bi].lift[0];
                if cap == 0 {
                    return false;
                }
                let limit = self.agents[bi].lift[1];
                let size = self.agents[ui].lift[2].max(1);
                if size > limit && limit > 0 {
                    return false;
                }
                self.script_transport_vacancies(building) > 0
            }
            FACILITY_BATTLE_BUNKER => {
                if marks != 0 && !battle_bunker {
                    return false;
                }
                // Own-side faction bunker only (not TechLevel=-1 map shelters).
                if b.side != u.side {
                    return false;
                }
                let Some(q) = self.agents[bi].quarters.as_ref() else {
                    return false;
                };
                if q.map_garrison {
                    return false;
                }
                self.script_garrison_ok(unit, building)
            }
            _ => false,
        }
    }

    /// Issue a campaign facility enter for one living member.
    ///
    /// - Grinder: approach footprint edge; caller polls [`Self::script_facility_adjacent`]
    ///   then [`Self::script_grind_consume`].
    /// - TankBunker: reserve the pad, drive in and raise the walls.
    /// - BioReactor: walkers reserve a seat until they reach the foundation.
    /// - BattleBunker: [`Self::script_garrison`].
    pub fn script_facility_enter(
        &mut self,
        side: u8,
        unit: u32,
        building: u32,
        kind: u8,
        marks: u8,
    ) -> bool {
        if !self.campaign || self.winner.is_some() {
            return false;
        }
        if !matches!(side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY) {
            return false;
        }
        if !self.script_facility_ok(unit, building, kind, marks) {
            return false;
        }
        let Some(ui) = self.index_of(unit) else {
            return false;
        };
        if self.units[ui].side != side {
            return false;
        }
        match kind {
            FACILITY_GRINDER if self.agents[ui].motion.scale != 0 => {
                self.script_enter(side, unit, building, super::BuildingUse::Grinder)
            }
            FACILITY_GRINDER => self.script_facility_approach(side, unit, building),
            FACILITY_TANK_BUNKER => self.commit_enter_batch(
                &[unit],
                building,
                super::BuildingUse::TankBunker,
                side,
                false,
            ),
            FACILITY_BIO_REACTOR if self.is_walking_infantry(ui) => self.commit_enter_batch(
                &[unit],
                building,
                super::BuildingUse::BioReactor,
                side,
                false,
            ),
            FACILITY_BIO_REACTOR => self.script_facility_board(side, unit, building),
            FACILITY_BATTLE_BUNKER => self.script_garrison(unit, building),
            _ => false,
        }
    }

    /// Chebyshev ≤ 1 to the living building footprint (grinder completion gate).
    pub fn script_facility_adjacent(&self, unit: u32, building: u32) -> bool {
        let Some(ui) = self.index_of(unit) else {
            return false;
        };
        let Some(bi) = self.index_of(building) else {
            return false;
        };
        if !self.units[ui].has_combat_position() || !self.units[bi].has_combat_position() {
            return false;
        }
        self.adjacent_to_capture_target(ui, bi)
    }

    /// Consume a living grinder entrant that is already footprint-adjacent.
    /// Records [`super::CampaignEvent::Consumed`] (not combat Destroyed).
    pub fn script_grind_consume(&mut self, side: u8, unit: u32, building: u32) -> bool {
        if !self.campaign || self.winner.is_some() {
            return false;
        }
        if !matches!(side, SIDE_PLAYER | SIDE_ENEMY | SIDE_ALLY) {
            return false;
        }
        let Some(ui) = self.index_of(unit) else {
            return false;
        };
        let Some(bi) = self.index_of(building) else {
            return false;
        };
        let u = self.units[ui];
        let b = self.units[bi];
        if u.side != side
            || !u.has_combat_position()
            || b.hp <= 0
            || b.kind != KIND_BASE
            || b.side != side
        {
            return false;
        }
        if !(u.kind == KIND_INFANTRY || u.kind == KIND_TANK) {
            return false;
        }
        if !self.adjacent_to_capture_target(ui, bi) {
            return false;
        }
        if !self.recycle_entrant(ui, bi, true) {
            return false;
        }
        self.cull_dead();
        true
    }

    /// Team chronoshift is owned by match `Support` (real ChronoSphere charge + effect).
    /// This sim helper refuses the old single-batch teleport substitute.
    pub fn script_chronoshift(&mut self, _ids: &[u32], _x: i32, _y: i32) -> alloc::vec::Vec<u32> {
        alloc::vec::Vec::new()
    }

    /// Arm iron-curtain invulnerability until absolute tick `until` (exclusive).
    /// Does not restore HP — that was the deleted heal substitute for script 55.
    pub fn script_iron_pulse(&mut self, ids: &[u32], until: u32) {
        if !self.campaign || self.winner.is_some() || ids.is_empty() {
            return;
        }
        for &id in ids {
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            if self.units[ui].hp <= 0 || self.units[ui].kind == KIND_BASE {
                continue;
            }
            let _ = self.status_set_invulnerable(id, until);
        }
    }

    /// IdleAnimation (13): settle living mobiles onto Idle (presentation anim owns FX).
    pub fn script_idle_anim(&mut self, side: u8, ids: &[u32]) {
        self.script_stop(side, ids);
    }

    /// MoveToShroud (22) escape cell: nearest reachable map-boundary tile.
    /// Vision shroud is match-owned; sim falls back to the deterministic edge path.
    pub fn script_shroud_escape(&self, unit: u32) -> Option<(i32, i32)> {
        let ui = self.index_of(unit)?;
        let u = self.units[ui];
        if !u.has_combat_position() || u.kind == KIND_BASE || self.is_carried(unit) {
            return None;
        }
        let w = self.width;
        let h = self.height;
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut best: Option<(i32, i32, u32)> = None;
        let push = |best: &mut Option<(i32, i32, u32)>, x: i32, y: i32| {
            if !self.in_bounds(x, y) {
                return;
            }
            let dist = (x - u.x)
                .unsigned_abs()
                .saturating_add((y - u.y).unsigned_abs());
            let take = match *best {
                None => true,
                Some((bx, by, bd)) => dist < bd || (dist == bd && (x, y) < (bx, by)),
            };
            if take {
                *best = Some((x, y, dist));
            }
        };
        for x in 0..w {
            push(&mut best, x, 0);
            push(&mut best, x, h - 1);
        }
        for y in 1..h.saturating_sub(1) {
            push(&mut best, 0, y);
            push(&mut best, w - 1, y);
        }
        best.map(|(x, y, _)| (x, y))
    }

    /// Destination cell for chronoshift: building foundation center, else unit cell.
    pub fn script_chrono_destination(&self, target: u32) -> Option<(i32, i32)> {
        let i = self.index_of(target)?;
        let u = self.units[i];
        if !u.has_combat_position() {
            return None;
        }
        if u.kind == KIND_BASE {
            let (w, h) = self.structure_size(u.id).unwrap_or((1, 1));
            Some((
                u.x.saturating_add(w.saturating_sub(1) / 2),
                u.y.saturating_add(h.saturating_sub(1) / 2),
            ))
        } else {
            Some((u.x, u.y))
        }
    }

    fn script_facility_approach(&mut self, side: u8, unit: u32, building: u32) -> bool {
        let Some(ui) = self.index_of(unit) else {
            return false;
        };
        let Some(bi) = self.index_of(building) else {
            return false;
        };
        if self.units[ui].side != side {
            return false;
        }
        if self.adjacent_to_capture_target(ui, bi) {
            self.agents[ui].order = Order::Idle;
            self.agents[ui].retaliate = false;
            return true;
        }
        self.ensure_occupancy();
        let Some((x, y)) = self.capture_approach_cell(ui, bi) else {
            return false;
        };
        self.cancel_boarding(&[unit]);
        self.cancel_garrison(&[unit]);
        self.cancel_capture(&[unit]);
        let Some(ui) = self.index_of(unit) else {
            return false;
        };
        self.clear_maneuver(ui);
        self.leave_stance(ui);
        self.agents[ui].order = Order::Move { x, y };
        self.agents[ui].retaliate = false;
        true
    }

    /// Board one passenger into a living same-side KIND_BASE lift carrier.
    fn script_facility_board(&mut self, side: u8, unit: u32, building: u32) -> bool {
        let Some(bi) = self.index_of(building) else {
            return false;
        };
        let b = self.units[bi];
        if b.side != side || b.hp <= 0 || b.kind != KIND_BASE {
            return false;
        }
        let capacity = self.agents[bi].lift[0];
        let limit = self.agents[bi].lift[1];
        if capacity == 0 {
            return false;
        }
        let Some(ui) = self.index_of(unit) else {
            return false;
        };
        let size = self.agents[ui].lift[2].max(1);
        // Temporarily treat the building as a scenario carrier by boarding through
        // embark when already adjacent; otherwise issue a footprint approach then
        // re-board next tick from the script seek loop.
        if self.adjacent_to_capture_target(ui, bi) {
            let occupied = self.transport_occupied_size(building);
            if occupied.saturating_add(u32::from(size)) > u32::from(capacity) {
                return false;
            }
            if size > limit && limit > 0 {
                return false;
            }
            self.cancel_capture(&[unit]);
            self.cancel_garrison(&[unit]);
            let Some(ui) = self.index_of(unit) else {
                return false;
            };
            self.embark_at(ui, size, building, true);
            return true;
        }
        self.script_facility_approach(side, unit, building)
    }

    fn assign_mission_at(&mut self, ui: usize, mission: i32, foe: Option<u8>) {
        // An engineer can have an idle navigation order while finishing
        // the last stride. A recurring script line must not restart entry.
        let engineer = self.agents[ui].special.engineer && self.computer_controlled(ui);
        if engineer && self.entering_structure(ui) {
            return;
        }
        if matches!(
            mission,
            MISSION_STICKY
                | MISSION_AREA_GUARD
                | MISSION_GUARD
                | MISSION_SLEEP
                | MISSION_WAIT
                | MISSION_STOP
                | MISSION_ATTACK
                | MISSION_HUNT
                | MISSION_AMBUSH
                | MISSION_ATTACK_MOVE
        ) {
            self.agents[ui].waiting_harvest = false;
            self.agents[ui].scan.hover_move = false;
        }
        match mission {
            // Campaign Hunt stays active across contact loss and changes
            // of ownership. Skirmish teams have an explicit opponent instead.
            MISSION_HUNT if engineer || (self.campaign && foe.is_some()) => self.begin_hunt(ui),
            MISSION_SLEEP | MISSION_WAIT | MISSION_STOP => {
                self.agents[ui].order = Order::Idle;
                self.agents[ui].retaliate = false;
                self.agents[ui].maneuver = Maneuver::None;
            }
            MISSION_AREA_GUARD | MISSION_STICKY | MISSION_GUARD
                if self.foot_deployment(ui).is_some()
                    || self.abilities.rows[ui].guard_area
                    || (engineer && mission != MISSION_STICKY) =>
            {
                let id = self.units[ui].id;
                match mission {
                    MISSION_AREA_GUARD => self.scenario_area_guard(id),
                    MISSION_STICKY => self.scenario_sticky(id),
                    _ => {
                        if let Some(rate) = self.infantry_guard_ticks {
                            self.scenario_ground_guard(id, rate);
                        }
                    }
                }
                self.agents[ui].maneuver = Maneuver::None;
                self.agents[ui].retaliate = false;
                self.agents[ui].order = self
                    .script_local_foe(ui, foe)
                    .map_or(Order::Idle, |target| Order::Guard { target });
            }
            MISSION_STICKY => {
                // A posted sentry can answer a wound, but assigning the post
                // does not start a Guard search for nearby enemies.
                self.scenario_sticky(self.units[ui].id);
                self.agents[ui].maneuver = Maneuver::None;
                self.agents[ui].retaliate = false;
            }
            MISSION_GUARD => {
                self.leave_sentry_post(ui);
                self.agents[ui].maneuver = Maneuver::None;
                self.agents[ui].retaliate = false;
                if let Some(target) = self.script_local_foe(ui, foe) {
                    self.agents[ui].order = Order::Guard { target };
                } else {
                    self.agents[ui].order = Order::Idle;
                }
            }
            MISSION_AREA_GUARD => {
                if !self.is_area_watch(ui) && (!self.has_weapon(ui) || self.is_sticky_watch(ui)) {
                    self.scenario_area_guard(self.units[ui].id);
                }
                self.agents[ui].maneuver = Maneuver::None;
                self.agents[ui].retaliate = false;
                // In-range acquire as Attack so brief chase is allowed; outer layer reassigns.
                if let Some(target) = self.script_local_foe(ui, foe) {
                    self.agents[ui].order = Order::Attack { target };
                } else {
                    self.agents[ui].order = Order::Idle;
                }
            }
            MISSION_ATTACK | MISSION_HUNT | MISSION_AMBUSH | MISSION_ATTACK_MOVE => {
                self.agents[ui].maneuver = Maneuver::None;
                self.agents[ui].retaliate = false;
                if let Some(target) = self.script_hunt_foe(ui, foe) {
                    self.agents[ui].order = Order::Attack { target };
                } else {
                    self.agents[ui].order = Order::Idle;
                }
            }
            _ => {}
        }
    }

    /// Opposing combatant side for scripted aggression (ally / neutral → none).
    fn script_foe_side(side: u8) -> Option<u8> {
        match side {
            SIDE_PLAYER => Some(SIDE_ENEMY),
            SIDE_ENEMY => Some(SIDE_PLAYER),
            SIDE_ALLY | SIDE_NEUTRAL => None,
            _ => None,
        }
    }

    /// Nearest engageable foe already inside weapon range (uses targeting when available).
    fn script_local_foe(&mut self, ui: usize, foe: Option<u8>) -> Option<u32> {
        if !self.has_weapon(ui) {
            return None;
        }
        let foe = foe?;
        self.prepare_team_search();
        let target = self.nearest_living_in_weapon_range(ui, foe)?;
        let ti = self.index_of(target)?;
        if !self.can_engage_target(ui, ti) {
            return None;
        }
        Some(target)
    }

    /// Nearest engageable foe anywhere on the map (Hunt / Attack).
    fn script_hunt_foe(&mut self, ui: usize, foe: Option<u8>) -> Option<u32> {
        if !self.has_weapon(ui) {
            return None;
        }
        let foe = foe?;
        let ux = self.units[ui].x;
        let uy = self.units[ui].y;
        self.prepare_team_search();
        // Prefer an in-range quarry via the spatial index before a full nearest scan.
        if let Some(target) = self.nearest_living_in_weapon_range(ui, foe)
            && let Some(ti) = self.index_of(target)
            && self.can_engage_target(ui, ti)
        {
            return Some(target);
        }
        let target = self.nearest_living(ui, foe, ux, uy)?;
        let ti = self.index_of(target)?;
        if !self.can_engage_target(ui, ti) {
            return None;
        }
        Some(target)
    }
}

#[cfg(test)]
mod tests;
