//! Native battlefield selection and order issuance for rera21-desktop.
//!
//! Live play uses [`Input::release`] with a read-only [`BattleSession`] and
//! [`Terrain`]: building picks prefer `structure_size`, and select / box / orders
//! gate on playable feet. Left-click selects own units; drag past [`DRAG_PX`]
//! records a hollow marquee. The release point determines the click target.
//! A non-additive empty marquee falls through to ordinary click handling.
//! Shift adds to the selection. Right-click clears mode or
//! selection without issuing moves. Keyboard events and bottom buttons
//! share commands. A unit belongs to at most one numbered group.
//! Ground / enemy orders, MCV double-select deploy, engineer capture, garrison,
//! board, and Ctrl+Shift attack-move follow the classic desktop path.

use std::collections::HashSet;

use crate::commands::{Command, Team};
use crate::motion::Pose;
use crate::terrain::{SurfaceCell, Terrain};
use rera21_match::battle::{BattleResponse, BattleSession, Card, CargoDto, Request, UnitDto};

/// A rendered empty pixel is a definite miss. Only a pointer position not
/// covered by the last frame needs a fresh geometric pick.
#[derive(Clone, Copy)]
pub(crate) struct PaintedPick(pub Option<u32>);

/// The first integral pointer distance greater than four starts a marquee.
const DRAG_PX: i32 = 5;
/// Mobile picking uses a vertically elongated ellipse around the projected anchor.
const PICK_SCORE: u32 = 200;
/// Flat isometric cell half-extents (matches terrain / scene diamonds).
const HALF_W: i32 = 30;
const HALF_H: i32 = 15;

const KIND_INFANTRY: u8 = 0;
const KIND_VEHICLE: u8 = 1;
const KIND_BASE: u8 = 2;
const SIDE_PLAYER: u8 = 0;
const SIDE_ENEMY: u8 = 1;
const SIDE_NEUTRAL: u8 = 3;
/// Desktop skirmish seats map to sides 0, 1, 4..=9.
const SKIRMISH_SIDE_SLOTS: usize = 10;

/// Interaction mode for place / repair / sell / attack-move / support targeting.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Normal,
    Repair,
    Sell,
    Place(String),
    /// Independent support targeting; holds `SupportView.key` as-is (set once on arm).
    Support(String),
    ChronoTarget { key: String, source: [i32; 2], tick: u32 },
    AttackMove,
}

/// Once-per-match player-relative seat table (hostile / allied by raw side).
#[derive(Clone, Debug, Default)]
struct SkirmishTable {
    hostile: [bool; SKIRMISH_SIDE_SLOTS],
    allied: [bool; SKIRMISH_SIDE_SLOTS],
}

#[derive(Debug)]
struct FieldPress {
    origin: (i32, i32),
    icon: crate::cursor::Icon,
    dragging: bool,
}

impl FieldPress {
    fn is_drag(&self, x: i32, y: i32) -> bool {
        let dx = x.abs_diff(self.origin.0);
        let dy = y.abs_diff(self.origin.1);
        self.dragging || dx >= DRAG_PX as u32 || dy >= DRAG_PX as u32
            || dx * dx + dy * dy >= (DRAG_PX * DRAG_PX) as u32
    }
}

/// A single decision used for both pointer art and a normal click.
/// Batch requests are materialized only on release where possible.
pub(crate) enum TargetAction {
    Command(Request),
    Group(crate::cursor::Icon),
    Attack,
    Rescue,
    Sabotage,
    Garrison,
    Boarding,
    Select,
    Inspect,
    Blocked(crate::cursor::Icon),
    Ground,
}

impl TargetAction {
    pub(crate) fn icon(&self) -> crate::cursor::Icon {
        use crate::cursor::Icon;
        match self {
            Self::Attack | Self::Rescue => Icon::Attack,
            Self::Command(Request::PlantCharge { .. }) => Icon::Dynamite,
            Self::Command(Request::DisarmCharge { .. }) => Icon::Disarm,
            Self::Sabotage | Self::Command(Request::Demolish { .. }) => Icon::Demolish,
            Self::Command(Request::EngineerRepair { .. } | Request::RepairTarget { .. }) => Icon::EngineerRepair,
            Self::Command(Request::Unload { .. } | Request::Deploy { .. } | Request::SetPrimary { .. }) => Icon::Deploy,
            Self::Boarding | Self::Garrison | Self::Command(_) => Icon::Enter,
            Self::Group(icon) | Self::Blocked(icon) => *icon,
            Self::Select | Self::Inspect => Icon::Select,
            Self::Ground => Icon::Move,
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct PointerModifiers {
    shift: bool,
    ctrl: bool,
    alt: bool,
}

/// The same physical pointer may name an object or its underlying cell.
/// Resolve that distinction before normal selection or context orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerOverride {
    Fire(u32, crate::cursor::Icon),
    Ground(i32, i32, bool),
    Terrain(i32, i32, bool),
    Move(i32, i32),
    Approach(i32, i32),
    Gather(i32, i32),
    Advance(i32, i32),
    NoEnter,
    NoAction,
    Blocked,
}

impl PointerOverride {
    pub(crate) fn icon(self) -> crate::cursor::Icon {
        use crate::cursor::Icon;
        match self {
            Self::Fire(_, icon) => icon,
            Self::Ground(_, _, near) | Self::Terrain(_, _, near) => Icon::attack(near),
            Self::Move(..) => Icon::Move,
            Self::Advance(..) => Icon::AttackMove,
            Self::NoEnter => Icon::NoEnter,
            Self::NoAction => Icon::Arrow,
            Self::Approach(..) | Self::Blocked => Icon::Blocked,
            Self::Gather(..) => Icon::Gather,
        }
    }

    fn request(self, selected: &[u32]) -> Option<Request> {
        if matches!(self, Self::Blocked | Self::NoEnter | Self::NoAction) { return None; }
        let ids = selected.to_vec();
        Some(match self {
            Self::Fire(target, _) => Request::ForceAttack { ids, target },
            Self::Ground(x, y, _) => Request::AttackGround { ids, x, y },
            Self::Terrain(x, y, _) => Request::AttackTerrain { ids, x, y, force: true },
            Self::Advance(x, y) => Request::AttackMove { ids, x, y },
            Self::Move(x, y) | Self::Approach(x, y) => Request::Move { ids, x, y },
            Self::Gather(x, y) => Request::Gather { ids, x, y },
            Self::Blocked | Self::NoEnter | Self::NoAction => return None,
        })
    }
}

/// Pointer / selection state consumed by scene and HUD.
#[derive(Default, Debug)]
pub struct Input {
    pub selected: Vec<u32>,
    /// Previously selected actors temporarily travelling as projectiles.
    returning: Vec<u32>,
    /// Sorted uppercase type names whose new selections are prepended.
    pub(crate) front_types: Vec<String>,
    /// Foreign targets can retain selection chrome but never enter command groups.
    pub(crate) inspected: Option<u32>,
    /// Ten control-group slots (`Digit0`..`Digit9`); ids pruned on use.
    pub groups: [Vec<u32>; 10],
    /// Active marquee as two screen endpoints once drag exceeds [`DRAG_PX`].
    pub drag: Option<(i32, i32, i32, i32)>,
    pub hover: (i32, i32),
    pub mode: Mode,
    press: Option<FieldPress>,
    modifiers: PointerModifiers,
    /// Last sole-selected id for MCV double-select deploy.
    last_select: Option<u32>,
    /// Skirmish friend/foe by side; `None` keeps legacy enemy=1.
    skirmish: Option<SkirmishTable>,
}

impl Input {
    /// Record per-side friend/foe once at skirmish start from seat rows.
    ///
    /// Active seats: row 0 always, other rows with `cpu > 0`. Same non-zero
    /// team as the player is allied (not selectable / not ordered through);
    /// other combatants are hostile. Absent call keeps legacy enemy side 1.
    pub fn set_skirmish(&mut self, setup: &crate::config::Setup) {
        let mut present = [false; SKIRMISH_SIDE_SLOTS];
        let mut team = [0u8; SKIRMISH_SIDE_SLOTS];
        for (row, seat) in setup.rows.iter().enumerate() {
            if row > 0 && seat.cpu == 0 {
                continue;
            }
            let side = seat_side_for_row(row) as usize;
            if side >= SKIRMISH_SIDE_SLOTS {
                continue;
            }
            present[side] = true;
            team[side] = seat.team;
        }
        let player_team = team[SIDE_PLAYER as usize];
        let mut table = SkirmishTable::default();
        for side in 1..SKIRMISH_SIDE_SLOTS {
            if !present[side] {
                continue;
            }
            let t = team[side];
            if player_team != 0 && t == player_team {
                table.allied[side] = true;
            } else {
                table.hostile[side] = true;
            }
        }
        self.skirmish = Some(table);
    }

    #[cfg(test)]
    pub fn down(&mut self, x: i32, y: i32) {
        self.begin_press(x, y, crate::cursor::Icon::Arrow);
    }

    /// Capture the action artwork, never a pending command or a target id.
    /// A unit can cross the pointer between button down and release.
    pub(crate) fn begin_press(&mut self, x: i32, y: i32, icon: crate::cursor::Icon) {
        self.hover = (x, y);
        self.press = Some(FieldPress {
            origin: (x, y),
            icon,
            dragging: false,
        });
        self.drag = None;
    }

    pub(crate) fn held_icon(&self) -> Option<crate::cursor::Icon> {
        self.press.as_ref().filter(|p| !p.dragging).map(|p| p.icon)
    }

    pub(crate) fn abort_press(&mut self) {
        self.press = None;
        self.drag = None;
    }

    /// Pointer move: updates hover and opens the marquee after [`DRAG_PX`].
    pub fn motion(&mut self, x: i32, y: i32) {
        self.hover = (x, y);
        let Some(press) = self.press.as_mut() else {
            return;
        };
        if self.mode != Mode::Normal {
            self.drag = None;
            return;
        }
        press.dragging = press.is_drag(x, y);
        let (end_x, end_y) = crate::game::field_endpoint((x, y));
        self.drag = press.dragging.then_some((press.origin.0, press.origin.1, end_x, end_y));
    }

    /// Right-button: exit place/repair/sell/support/attack-move, else clear selection.
    /// Never issues a ground move.
    pub fn cancel(&mut self) {
        self.abort_press();
        if self.mode != Mode::Normal {
            self.mode = Mode::Normal;
            return;
        }
        self.selected.clear();
        self.returning.clear();
        self.inspected = None;
        self.last_select = None;
    }

    /// Battlefield left release with live structure footprints and playable feet.
    ///
    /// Living kind-2 hits prefer [`BattleSession::structure_size`]; unknown sizes
    /// keep the catalog / type-table path. Select, box-select, attack, and capture
    /// gate on the target's map feet via [`Terrain::in_playable`] (roof clicks on
    /// an in-playable foundation still resolve).
    #[allow(clippy::too_many_arguments)] // fixed battlefield release signature
    pub fn release(
        &mut self,
        x: i32,
        y: i32,
        shift: bool,
        ctrl: bool,
        state: &BattleResponse,
        poses: &[Pose],
        surface: Option<SurfaceCell>,
        session: &BattleSession,
        land: &Terrain,
        sprite_hit: Option<PaintedPick>,
    ) -> Option<Request> {
        self.finish(
            x,
            y,
            shift,
            ctrl,
            state,
            poses,
            surface,
            Some(session),
            Some(land),
            sprite_hit,
            #[cfg(test)]
            None,
        )
    }

    /// Test-only release without session footprints or playable gating.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)] // mirrors historical battlefield signature
    pub fn up(
        &mut self,
        x: i32,
        y: i32,
        shift: bool,
        ctrl: bool,
        state: &BattleResponse,
        poses: &[Pose],
        cell: Option<(i32, i32)>,
    ) -> Option<Request> {
        self.finish(x, y, shift, ctrl, state, poses, cell.map(|xy| SurfaceCell { xy, lift: 0 }), None, None, None, None)
    }

    /// Test helper: optional session size + explicit feet predicate (no Terrain load).
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn release_gated(
        &mut self,
        x: i32,
        y: i32,
        shift: bool,
        ctrl: bool,
        state: &BattleResponse,
        poses: &[Pose],
        cell: Option<(i32, i32)>,
        session: Option<&BattleSession>,
        feet_ok: &dyn Fn(i32, i32) -> bool,
    ) -> Option<Request> {
        self.finish(
            x,
            y,
            shift,
            ctrl,
            state,
            poses,
            cell.map(|xy| SurfaceCell { xy, lift: 0 }),
            session,
            None,
            None,
            Some(feet_ok),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &mut self,
        x: i32,
        y: i32,
        shift: bool,
        ctrl: bool,
        state: &BattleResponse,
        poses: &[Pose],
        surface: Option<SurfaceCell>,
        session: Option<&BattleSession>,
        land: Option<&Terrain>,
        sprite_hit: Option<PaintedPick>,
        #[cfg(test)] feet_gate: Option<&dyn Fn(i32, i32) -> bool>,
    ) -> Option<Request> {
        self.hover = (x, y);
        let press = self.press.take();
        self.drag = None;

        let BattleResponse::State {
            units,
            cargo,
            deployed,
            catalog,
            ..
        } = state
        else {
            return None;
        };
        let cell = surface.map(|c| c.xy);
        let world = WorldView {
            units,
            poses,
            cargo: cargo.as_deref(),
            deployed: deployed.as_deref(),
            catalog: catalog.as_slice(),
            session,
            land,
            #[cfg(test)]
            feet_gate,
        };

        // A captured band can finish over chrome. The clamped endpoint is
        // only a selection boundary, never a synthetic click on an edge cell.
        let end = crate::game::field_endpoint((x, y));
        let drag = press.filter(|p| self.mode == Mode::Normal && p.is_drag(x, y));
        if let Some(press) = &drag {
            if self.box_select(press.origin, end, shift, &world) || shift {
                if !self.selected.is_empty() {
                    self.inspected = None;
                }
                return None;
            }
        }
        if end != (x, y) {
            return None;
        }
        let pick = || world.pick(x, y, sprite_hit, surface);

        // Mode targeting consumes the click (no select / move).
        match &self.mode {
            Mode::Place(type_id) => {
                if let Some(pointer) = cell {
                    let (x, y) = crate::placement::place_spec(state, type_id).origin(pointer);
                    return Some(Request::Place {
                        x,
                        y,
                        type_id: Some(type_id.clone()),
                    });
                }
                return None;
            }
            Mode::ChronoTarget { key, source, .. } => {
                let (x, y) = cell?;
                return Some(Request::ChronoShift {
                    key: key.clone(), source: *source, target: [x, y],
                });
            }
            Mode::Support(key) => {
                // One Support request per confirming playable-cell click; key is the armed value.
                let key = key.clone();
                if let Some((cx, cy)) = cell {
                    return Some(Request::Support { key, x: cx, y: cy });
                }
                return None;
            }
            Mode::Repair => {
                if let Some(u) = pick().filter(|u| {
                    u.side == SIDE_PLAYER && u.kind == KIND_BASE
                        && session.is_none_or(|s| s.can_repair_structure(u.id))
                }) {
                    return Some(Request::Repair { id: u.id });
                }
                return None;
            }
            Mode::Sell => {
                if let Some((x, y)) = cell
                    && session.is_some_and(|s| s.can_sell_wall(x, y))
                {
                    return Some(Request::SellWall { x, y });
                }
                if let Some(u) = pick().filter(|u| u.side == SIDE_PLAYER && u.kind == KIND_BASE) {
                    return Some(Request::Sell { id: u.id });
                }
                return None;
            }
            Mode::AttackMove => {
                self.prune_selection(world.units, world.cargo);
                if self.selected.is_empty() {
                    return None;
                }
                let ids = self.selected.clone();
                let target = pick();
                if let Some(enemy) = target.filter(|u| self.is_hostile(u.side)) {
                    return Some(Request::AttackMove {
                        ids,
                        x: enemy.x,
                        y: enemy.y,
                    });
                }
                // Allied body must not fall through to ground attack-move.
                if target.is_some_and(|u| self.is_skirmish_ally(u.side)) {
                    return None;
                }
                if let Some((cx, cy)) = cell {
                    return Some(Request::AttackMove { ids, x: cx, y: cy });
                }
                return None;
            }
            Mode::Normal => {}
        }

        self.prune_selection(world.units, world.cargo);
        let target = pick();
        // The band can end on a visible hull without crossing its center.
        // A click-only vehicle consumes that release just like its anchor.
        // Building decks and empty terrain keep their normal release action.
        if drag.is_some() && target.is_some_and(|u| {
            u.kind == KIND_VEHICLE && world.marquee_candidate(u) == Some(false)
        }) {
            self.selected.clear();
            self.returning.clear();
            self.last_select = None;
            return None;
        }
        let intent = self.handle_click(target, shift, ctrl, &world, cell);
        // A miss, including painted terrain, leaves the current inspection
        // intact. Clear it only on a new selection, cancellation or loss of sight.
        if !self.selected.is_empty() {
            self.inspected = None;
        }
        if intent.is_some() {
            self.last_select = None;
        }
        intent
    }

    pub(crate) fn command(&mut self, cmd: Command, state: &BattleResponse) -> Option<Request> {
        let BattleResponse::State {units, cargo, deployed, ..} = state else {return None};
        self.prune_selection(units, cargo.as_deref());
        match cmd {
            Command::Team(op, slot) => {
                let i=usize::from(slot);
                match op {
                    Team::Create => self.assign_group(i),
                    Team::Select | Team::Center | Team::Add => {
                        self.mode=Mode::Normal;
                        self.inspected=None;
                        self.recall_group(i, op == Team::Add, units);
                    }
                }
                None
            }
            Command::StopObject if !self.selected.is_empty() => Some(Request::Stop { ids:self.selected.clone() }),
            Command::GuardObject if !self.selected.is_empty() => Some(Request::Guard { ids:self.selected.clone() }),
            Command::ScatterObject if !self.selected.is_empty() => Some(Request::Scatter { ids:self.selected.clone() }),
            Command::DeployObject => self.issue_deploy_or_unload(units, cargo.as_deref(), deployed.as_deref()),
            Command::AttackMove => {
                if self.selection_has_mobile(units) {self.mode=Mode::AttackMove;}
                None
            }
            _ => None,
        }
    }

    pub(crate) fn target_action(
        &self, t: &UnitDto, session: &BattleSession, cargo: Option<&[CargoDto]>,
    ) -> TargetAction {
        let ids = self.selected.as_slice();
        if !ids.is_empty() {
            if ids.len() > 1 && (t.kind == KIND_BASE || self.is_hostile(t.side))
                && let Some(action) = session.group_pointer(ids, t.id)
            {
                use crate::cursor::Icon;
                use rera21_match::battle::MemberAction::*;
                return TargetAction::Group(match action {
                    Fire => Icon::Attack,
                    Sabotage => Icon::Demolish,
                    NoFire | Approach => Icon::Blocked,
                    NoEnter if session.engineer_service_site(t.id) => Icon::Repair(false),
                    NoEnter => Icon::NoEnter,
                    Repair => Icon::EngineerRepair,
                    Plant => Icon::Dynamite,
                    Disarm => Icon::Disarm,
                    Demolish => Icon::Demolish,
                    Occupy | Capture | Infiltrate => Icon::Enter,
                });
            }
            if t.kind == KIND_VEHICLE && !self.is_hostile(t.side)
                && session.can_sonic_rescue(ids, t.id)
            {
                return TargetAction::Rescue;
            }
            if let Some(order) = session.contextual_order(ids, t.id) {
                return TargetAction::Command(order);
            }
            // An engineer can see the bomb attached to himself but cannot
            // issue a shot at his own body.
            if ids == [t.id] && session.is_player_engineer(t.id)
                && session.charge_ticks(t.id).is_some()
            {
                return TargetAction::Blocked(crate::cursor::Icon::Disarm);
            }
            // Newly eligible riders get a command above. Repeating an existing
            // reservation leaves its place in line and the selection intact.
            if t.kind == KIND_VEHICLE && !ids.contains(&t.id) {
                if session.boarding_approach(ids, t.id) {
                    return TargetAction::Boarding;
                }
                if session.boarding_refused(ids, t.id) {
                    return TargetAction::Blocked(crate::cursor::Icon::NoEnter);
                }
            }
            if t.kind == KIND_BASE && session.can_garrison(ids, t.id) {
                return TargetAction::Garrison;
            }
            if t.side == SIDE_NEUTRAL && t.kind == KIND_BASE {
                use rera21_match::battle::MemberAction;
                match session.group_pointer(ids, t.id) {
                    Some(MemberAction::Sabotage) => return TargetAction::Group(crate::cursor::Icon::Demolish),
                    Some(MemberAction::Fire) => return TargetAction::Group(crate::cursor::Icon::Attack),
                    Some(MemberAction::Approach) => return TargetAction::Group(crate::cursor::Icon::Blocked),
                    _ => {}
                }
            }
            if ids == [t.id] {
                if t.kind == KIND_BASE && let Some(promote) = session.primary_action(t.id) {
                    return if promote {
                        TargetAction::Command(Request::SetPrimary { id: t.id })
                    } else {
                        TargetAction::Blocked(crate::cursor::Icon::Arrow)
                    };
                }
                if t.kind == KIND_VEHICLE && session.cutting_at(t.id, t.x, t.y) {
                    return TargetAction::Blocked(crate::cursor::Icon::Blocked);
                }
                if let Some(ready) = session.miner_morph(t.id) {
                    return if ready {
                        TargetAction::Command(Request::Deploy { id: t.id })
                    } else {
                        TargetAction::Blocked(crate::cursor::Icon::NoDeploy)
                    };
                }
                if is_mcv(t) {
                    return if session.can_deploy_mcv(t.id) {
                        TargetAction::Command(Request::Deploy { id: t.id })
                    } else {
                        TargetAction::Blocked(crate::cursor::Icon::NoDeploy)
                    };
                }
                if carrier_has_cargo(cargo, t.id) {
                    return TargetAction::Command(Request::Unload { id: t.id });
                }
            }
            if self.is_hostile(t.side) && session.can_attack(ids, t.id) {
                if session.demolition_approach(ids, t.id) {
                    return TargetAction::Sabotage;
                }
                return TargetAction::Attack;
            }
            if let [id] = ids && self.is_hostile(t.side) && session.in_tank_berth(*id) {
                return TargetAction::Blocked(crate::cursor::Icon::Arrow);
            }
            if self.is_hostile(t.side) && session.repair_only_selection(ids) {
                return TargetAction::Blocked(crate::cursor::Icon::Blocked);
            }
            if let [id] = ids {
                if t.kind != KIND_BASE && self.is_hostile(t.side)
                    && session.group_pointer(ids, t.id) == Some(rera21_match::battle::MemberAction::NoFire)
                {
                    return TargetAction::Group(crate::cursor::Icon::Blocked);
                }
                if t.kind == KIND_BASE && session.is_player_engineer(*id) {
                    return TargetAction::Blocked(if session.engineer_service_site(t.id) {
                        crate::cursor::Icon::Repair(false)
                    } else {
                        crate::cursor::Icon::NoEnter
                    });
                }
            }
            if t.kind != KIND_BASE && ids.contains(&t.id) {
                // Hitting the sole selected body has no new destination.
                // Keep active orders after deploy and interaction checks.
                return if ids.len() == 1 {
                    TargetAction::Blocked(crate::cursor::Icon::Blocked)
                } else {
                    TargetAction::Ground
                };
            }
        }
        if t.player_commands() { TargetAction::Select } else { TargetAction::Inspect }
    }

    pub(crate) fn set_modifiers(&mut self, shift: bool, ctrl: bool, alt: bool) {
        self.modifiers = PointerModifiers { shift, ctrl, alt };
    }

    pub(crate) fn has_pointer_override(&self) -> bool {
        !self.selected.is_empty() && (self.modifiers.ctrl || self.modifiers.alt)
    }

    pub(crate) fn scenery_action(
        &self,
        session: &BattleSession,
        x: i32,
        y: i32,
        force: bool,
    ) -> Option<PointerOverride> {
        use rera21_match::battle::SceneryAction;
        Some(match session.scenery_action(&self.selected, x, y, force)? {
            SceneryAction::Approach => PointerOverride::Approach(x, y),
            SceneryAction::NoAction => PointerOverride::NoAction,
            SceneryAction::Attack { in_range } => PointerOverride::Ground(x, y, in_range),
        })
    }

    pub(crate) fn pointer_override(
        &self, target: Option<&UnitDto>, session: &BattleSession, units: &[UnitDto],
        cell: Option<(i32, i32)>,
    ) -> Option<PointerOverride> {
        use PointerOverride::*;
        let ids = &self.selected;
        if ids.is_empty() { return None; }
        let PointerModifiers { shift, ctrl, alt } = self.modifiers;
        if ctrl && !shift {
            if let Some(t) = target {
                if session.can_force_attack(ids, t.id) {
                    let icon = if session.demolition_approach(ids, t.id) {
                        crate::cursor::Icon::Demolish
                    } else {
                        crate::cursor::Icon::attack(session.attack_in_reach(ids, t.id))
                    };
                    return Some(Fire(t.id, icon));
                }
                // A parked gun cannot drive to close the gap. An own object
                // outside its reach still takes the ordinary selection path.
                if let [id] = ids.as_slice() && session.in_tank_berth(*id) {
                    return (!t.player_commands()).then_some(NoAction);
                }
                return Some(Blocked);
            }
            let Some((x, y)) = cell else { return Some(Blocked) };
            if session.can_attack_terrain(ids, x, y, true) {
                return Some(Terrain(x, y, session.ground_attack_reach(ids, x, y).unwrap_or(false)));
            }
            if let Some(action) = self.scenery_action(session, x, y, true) {
                return Some(action);
            }
            return Some(match session.ground_attack_reach(ids, x, y) {
                Some(near) => Ground(x, y, near),
                None if session.can_gather(ids, x, y) => Gather(x, y),
                None if matches!(ids.as_slice(), [id] if session.in_tank_berth(*id)) => NoAction,
                None => Blocked,
            });
        }
        if let [id] = ids.as_slice() && session.in_tank_berth(*id) {
            return Some(Blocked);
        }
        if alt && !ctrl {
            if !self.selection_has_mobile(units) { return Some(Blocked); }
            if let Some(t) = target {
                return Some(if session.can_move_over(ids, t.id) {
                    Move(t.x, t.y)
                } else if t.kind == KIND_VEHICLE && session.boarding_refused(ids, t.id) {
                    NoEnter
                } else {
                    Blocked
                });
            }
            return Some(cell.map_or(Blocked, |(x, y)| Move(x, y)));
        }
        if ctrl && shift && target.is_none() {
            return Some(if self.selection_has_mobile(units) {
                cell.map_or(Blocked, |(x, y)| Advance(x, y))
            } else { Blocked });
        }
        None
    }

    fn handle_click(
        &mut self,
        target: Option<&UnitDto>,
        shift: bool,
        ctrl: bool,
        world: &WorldView<'_>,
        cell: Option<(i32, i32)>,
    ) -> Option<Request> {
        self.set_modifiers(shift, ctrl, self.modifiers.alt);
        if self.has_pointer_override() && let Some(session) = world.session
            && let Some(action) = self.pointer_override(target, session, world.units, cell)
        {
            return action.request(&self.selected);
        }
        let attack_move = ctrl && shift;
        if target.is_none()
            && let (Some(session), Some((x, y))) = (world.session, cell)
            && session.can_attack_terrain(&self.selected, x, y, ctrl)
        {
            return Some(Request::AttackTerrain { ids: self.selected.clone(), x, y, force: ctrl });
        }
        if let Some(t) = target {
            if let Some(session) = world.session {
                // A direct hostile hit still names the object. Only an area
                // command should discard that identity in favor of a cell.
                let directed = attack_move && !self.selected.is_empty()
                    && (self.is_hostile(t.side) || (t.side == SIDE_PLAYER && t.kind == KIND_BASE));
                if (!shift && !ctrl) || directed {
                    match self.target_action(t, session, world.cargo) {
                        TargetAction::Command(req) => return Some(req),
                        TargetAction::Rescue => return session.sonic_rescue(&self.selected, t.id),
                        TargetAction::Group(_) => return Some(Request::GroupTarget {
                            ids: self.selected.clone(), target: t.id,
                        }),
                        TargetAction::Attack | TargetAction::Sabotage => return Some(Request::Attack {
                            ids: self.selected.clone(), target: t.id,
                        }),
                        TargetAction::Garrison => return Some(Request::Garrison {
                            ids: self.selected.clone(), target: t.id,
                        }),
                        TargetAction::Boarding | TargetAction::Blocked(_) => return None,
                        TargetAction::Inspect => {
                            self.selected.clear();
                            self.returning.clear();
                            self.last_select = None;
                            self.inspected = Some(t.id);
                            return None;
                        }
                        TargetAction::Select => return self.click_select(t, false, world.cargo, world.deployed),
                        TargetAction::Ground => return self.ground_order(cell, false, world),
                    }
                }
            }
            if t.player_commands() {
                if !shift && self.selected.contains(&t.id) {
                    if let Some(req) = self.try_double_select_special(t, world.cargo, world.deployed) {
                        return Some(req);
                    }
                    return self.ground_order(cell, attack_move, world);
                }
                return self.click_select(t, shift, world.cargo, world.deployed);
            }
            if self.is_skirmish_ally(t.side) {
                return None;
            }
            if !self.selected.is_empty() {
                if world.session.is_none() && t.kind == KIND_BASE
                    && (t.side == SIDE_NEUTRAL || self.is_hostile(t.side))
                {
                    if let Some(id) = first_selected_engineer(&self.selected, world.units) {
                        return Some(Request::Capture { id, target: t.id });
                    }
                }
                if self.is_hostile(t.side) {
                    return Some(Request::Attack { ids: self.selected.clone(), target: t.id });
                }
            }
        }
        if self.selected.is_empty() {
            self.click_select_empty(shift);
            return None;
        }
        if target.is_none()
            && !attack_move
            && let (Some(session), Some((x, y))) = (world.session, cell)
            && let Some(action) = self.scenery_action(session, x, y, false)
        {
            let mut order = action.request(&self.selected)?;
            // One terrain weapon must not turn a mixed selection into forced fire.
            if let Request::AttackGround { ids, .. } = &mut order
                && ids.len() > 1
            {
                ids.retain(|id| {
                    matches!(
                        session.scenery_action(std::slice::from_ref(id), x, y, false),
                        Some(rera21_match::battle::SceneryAction::Attack { .. })
                    )
                });
            }
            return Some(order);
        }
        self.ground_order(cell, attack_move, world)
    }

    /// Sole double-select deploy / unload when the same id is clicked again.
    fn try_double_select_special(
        &mut self,
        unit: &UnitDto,
        cargo: Option<&[CargoDto]>,
        deployed: Option<&[u32]>,
    ) -> Option<Request> {
        if self.selected.len() != 1
            || self.selected[0] != unit.id
            || self.last_select != Some(unit.id)
        {
            return None;
        }
        if carrier_has_cargo(cargo, unit.id) {
            self.last_select = None;
            return Some(Request::Unload { id: unit.id });
        }
        if is_mcv(unit) || is_brace_capable(unit, deployed) {
            self.last_select = None;
            return Some(Request::Deploy { id: unit.id });
        }
        None
    }

    fn click_select(
        &mut self,
        unit: &UnitDto,
        shift: bool,
        cargo: Option<&[CargoDto]>,
        deployed: Option<&[u32]>,
    ) -> Option<Request> {
        if unit_is_passenger(cargo, unit.id) || unit.sortie || unit.hp <= 0 {
            return None;
        }
        // Double-select sole MCV / deployable → deploy or unload.
        if !shift {
            if let Some(req) = self.try_double_select_special(unit, cargo, deployed) {
                return Some(req);
            }
        }

        if !shift {
            self.selected.clear();
            self.returning.clear();
        }
        if shift && self.selected.contains(&unit.id) {
            self.selected.retain(|id| *id != unit.id);
            self.last_select = None;
        } else if !self.selected.contains(&unit.id) {
            if self.prepends(unit) {
                self.selected.insert(0, unit.id);
            } else {
                self.selected.push(unit.id);
            }
            self.last_select = Some(unit.id);
        } else {
            self.last_select = Some(unit.id);
        }
        None
    }

    fn click_select_empty(&mut self, shift: bool) {
        if !shift {
            self.selected.clear();
            self.returning.clear();
            self.last_select = None;
        }
    }

    /// An object under the band can consume it even when it cannot join the group.
    /// Only inspect visible poses, never query hidden units to classify an empty band.
    fn box_select(
        &mut self,
        (x0, y0): (i32, i32),
        (x1, y1): (i32, i32),
        additive: bool,
        world: &WorldView<'_>,
    ) -> bool {
        let xs = x0.min(x1)..=x0.max(x1);
        let ys = y0.min(y1)..=y0.max(y1);
        let passengers = passenger_id_set(world.cargo);
        let mut caught = false;
        let start = if additive { self.selected.len() } else { 0 };
        let mut prior = None;
        // The two snapshots are in id order. Walk them once even for a full-screen band.
        let mut poses = world.poses.iter().peekable();
        for unit in world.units {
            if unit.hp <= 0 || unit.sortie || !feet_playable(unit, world)
                || passengers.as_ref().is_some_and(|p| p.contains(&unit.id)) {
                continue;
            }
            while poses.peek().is_some_and(|p| p.id < unit.id) {
                poses.next();
            }
            let Some(pose) = poses.peek().filter(|p| p.id == unit.id) else { continue };
            let building = unit.kind == KIND_BASE;
            let (x, y) = if building {
                let (w, h) = foundation_size(unit, world.catalog, world.session);
                building_art_center(pose, w, h)
            } else {
                (pose.x, pose.y)
            };
            if !xs.contains(&x) || !ys.contains(&y) {
                continue;
            }
            let Some(selectable) = world.marquee_candidate(unit) else { continue };
            if !caught {
                caught = true;
                self.last_select = None;
                if additive {
                    prior = Some(self.selected.iter().copied().collect::<HashSet<_>>());
                } else {
                    self.selected.clear();
                    self.returning.clear();
                }
            }
            if selectable && unit.player_commands()
                && !prior.as_ref().is_some_and(|s| s.contains(&unit.id)) {
                self.selected.push(unit.id);
            }
        }
        if caught && world.session.is_some() {
            self.selected[start..].sort_by_cached_key(|id| {
                unit_by_sorted_id(world.units, *id)
                    .map(|u| (u.air_height > 0, i64::from(u.x) + i64::from(u.y)))
            });
            self.order_additions(world.units, start);
        }
        caught
    }

    /// Establish the leader and the next/previous-object traversal anchor
    /// without repeated front insertion or reordering the simulation roster.
    pub(crate) fn order_selection(&mut self,units:&[UnitDto]) {
        self.order_additions(units, 0);
    }

    fn prepends(&self, unit: &UnitDto) -> bool {
        let Some(name) = unit.type_id.as_deref() else { return false };
        self.front_types.binary_search_by(|key| {
            key.bytes().cmp(name.bytes().map(|b| b.to_ascii_uppercase()))
        }).is_ok()
    }

    // Replay head and tail insertions in one pass. Shift keeps all previous
    // members in their relative order between the two batches.
    pub(crate) fn order_additions(&mut self, units: &[UnitDto], start: usize) {
        if self.selected.len() < 2 || start >= self.selected.len() {
            return;
        }
        let mut front = Vec::new();
        let mut write = start;
        for read in start..self.selected.len() {
            let id = self.selected[read];
            if unit_by_sorted_id(units, id).is_some_and(|u| self.prepends(u)) {
                front.push(id);
            } else {
                self.selected[write] = id;
                write += 1;
            }
        }
        let count = front.len();
        if count > 0 {
            self.selected.truncate(write);
            self.selected.extend(front.into_iter().rev());
            self.selected.rotate_right(count);
        }
    }

    fn ground_order(
        &self, cell: Option<(i32, i32)>, attack_move: bool, world: &WorldView<'_>,
    ) -> Option<Request> {
        let (x, y) = cell?;
        if let Some(session) = world.session && let [id] = self.selected.as_slice()
            && session.in_tank_berth(*id)
        {
            return None;
        }
        if let Some(session) = world.session && !self.selection_has_mobile(world.units) {
            let [id] = self.selected.as_slice() else { return None };
            if attack_move { return None; }
            session.building_ground(*id)?;
            return Some(Request::Move { ids: vec![*id], x, y });
        }
        let ids = self.selected.clone();
        Some(if attack_move {
            Request::AttackMove { ids, x, y }
        } else if world.session.is_some_and(|s| s.can_gather(&ids, x, y)) {
            Request::Gather { ids, x, y }
        } else {
            Request::Move { ids, x, y }
        })
    }

    /// Legacy: only side 1. Skirmish: O(1) seat table.
    pub(crate) fn is_hostile(&self, side: u8) -> bool {
        match &self.skirmish {
            Some(table) => {
                let i = side as usize;
                i < SKIRMISH_SIDE_SLOTS && table.hostile[i]
            }
            None => side == SIDE_ENEMY,
        }
    }

    /// Configured skirmish teammate (other owner). Legacy never blocks.
    fn is_skirmish_ally(&self, side: u8) -> bool {
        match &self.skirmish {
            Some(table) => {
                let i = side as usize;
                i < SKIRMISH_SIDE_SLOTS && table.allied[i]
            }
            None => false,
        }
    }

    pub(crate) fn park_vehicle(&mut self, vehicle: u32) {
        self.deselect_actor(vehicle);
        for group in &mut self.groups {
            group.retain(|&id| id != vehicle);
        }
    }

    pub(crate) fn deselect_actor(&mut self, actor: u32) {
        self.selected.retain(|&id| id != actor);
        if self.last_select == Some(actor) {
            self.last_select = None;
        }
    }

    fn issue_deploy_or_unload(
        &mut self,
        units: &[UnitDto],
        cargo: Option<&[CargoDto]>,
        deployed: Option<&[u32]>,
    ) -> Option<Request> {
        if self.selected.is_empty() {
            return None;
        }
        // Prefer unload when the sole selection is a loaded carrier.
        if self.selected.len() == 1 {
            let id = self.selected[0];
            if carrier_has_cargo(cargo, id) {
                return Some(Request::Unload { id });
            }
            if let Some(unit) = units.iter().find(|u| u.id == id) {
                if is_mcv(unit) || is_brace_capable(unit, deployed) {
                    return Some(Request::Deploy { id });
                }
            }
            return Some(Request::Deploy { id });
        }
        // Multi-select: one DeploySelected; match filters by live orderable state.
        // Do not guess unit names here — keep stable selection order as-is.
        Some(Request::DeploySelected {
            ids: self.selected.clone(),
        })
    }

    /// After a successful State: drop dead / missing / boarded / uncontrollable
    /// ids from the live selection only. Control groups stay untouched.
    ///
    /// No-op when nothing is selected (no retain / no extra allocation). Only
    /// clears [`Self::last_select`] when the retained set actually changes.
    pub fn sync_live_selection(&mut self, units: &[UnitDto], cargo: Option<&[CargoDto]>) {
        self.filter_selection(units, cargo, |_| false);
    }

    pub(crate) fn sync_launch_selection(
        &mut self, units: &[UnitDto], cargo: Option<&[CargoDto]>, launched: impl Fn(u32) -> bool,
    ) {
        if !self.returning.is_empty() {
            let start = self.selected.len();
            self.returning.retain(|&id| {
                if !unit_is_controllable(units, cargo, id) {
                    return launched(id);
                }
                self.selected.push(id);
                false
            });
            self.order_additions(units, start);
        }
        self.filter_selection(units, cargo, launched);
    }

    fn filter_selection(
        &mut self, units: &[UnitDto], cargo: Option<&[CargoDto]>, launched: impl Fn(u32) -> bool,
    ) {
        self.inspected = self.inspected.filter(|&id| {
            self.selected.is_empty() && unit_by_sorted_id(units, id)
                .is_some_and(|u| !u.player_commands() && u.hp > 0 && !unit_is_passenger(cargo, id))
        });
        if self.selected.is_empty() {
            return;
        }
        let mut changed = false;
        self.selected.retain(|&id| {
            let keep = unit_is_controllable(units, cargo, id);
            if !keep {
                if launched(id) {
                    self.returning.push(id);
                }
                changed = true;
            }
            keep
        });
        if !changed {
            return;
        }
        if self
            .last_select
            .is_some_and(|id| !self.selected.contains(&id))
        {
            self.last_select = None;
        }
    }

    fn prune_selection(&mut self, units: &[UnitDto], cargo: Option<&[CargoDto]>) {
        self.selected
            .retain(|id| unit_is_controllable(units, cargo, *id));
        for group in &mut self.groups {
            group.retain(|id| unit_is_controllable(units, cargo, *id));
        }
    }

    pub(crate) fn extend_by_type(&mut self,units:&[UnitDto],eligible:&[u32]){
        let mut names=HashSet::new();
        for &id in &self.selected{
            if let Some(name)=unit_by_sorted_id(units,id).and_then(|u|u.type_id.as_deref()){
                names.insert(name.trim());
            }
        }
        if names.is_empty(){return;}
        let mut seen:HashSet<_>=self.selected.iter().copied().collect();
        for &id in eligible{
            if seen.contains(&id){continue;}
            if let Some(name)=unit_by_sorted_id(units,id).and_then(|u|u.type_id.as_deref())
                && (names.contains(name)||names.iter().any(|s|s.eq_ignore_ascii_case(name))){
                seen.insert(id);
                self.selected.push(id);
            }
        }
    }

    pub(crate) fn group_button(&mut self,slot:u8,state:&BattleResponse)->Team{
        if let BattleResponse::State{units,cargo,..}=state{
            self.prune_selection(units,cargo.as_deref());
        }
        let group=&self.groups[slot as usize];
        if group.is_empty(){return Team::Create;}
        let selected:HashSet<_>=self.selected.iter().copied().collect();
        if group.iter().all(|id|selected.contains(id)){Team::Center}else{Team::Select}
    }

    fn assign_group(&mut self, slot: usize) {
        if slot >= self.groups.len() {return;}
        let taking: HashSet<_> = self.selected.iter().copied().collect();
        for (index, group) in self.groups.iter_mut().enumerate(){
            if index==slot { group.clone_from(&self.selected); }
            else {group.retain(|id|!taking.contains(id));}
        }
    }

    fn recall_group(&mut self, slot: usize, append: bool, units: &[UnitDto]) {
        let Some(group) = self.groups.get(slot).filter(|group| !group.is_empty()) else {
            return;
        };
        if !append {
            self.selected.clear();
            self.returning.clear();
        }
        let start = self.selected.len();
        if start == 0 {
            self.selected.extend_from_slice(group);
        } else {
            let seen: HashSet<_> = self.selected.iter().copied().collect();
            self.selected.extend(group.iter().filter(|id| !seen.contains(id)).copied());
        }
        self.selected[start..].sort_unstable();
        self.order_additions(units, start);
        self.last_select = self.selected.last().copied();
    }

    pub(crate) fn replace_selection(&mut self, ids:impl IntoIterator<Item=u32>){
        self.mode=Mode::Normal;
        self.inspected=None;
        self.selected.clear();
        self.returning.clear();
        self.selected.extend(ids);
        self.last_select=self.selected.last().copied();
    }

    /// True when selection includes at least one living own infantry / vehicle.
    fn selection_has_mobile(&self, units: &[UnitDto]) -> bool {
        self.selected.iter().any(|&id| {
            unit_by_sorted_id(units,id).is_some_and(|u| {
                u.player_commands()
                    && u.hp > 0
                    && (u.kind == KIND_INFANTRY || u.kind == KIND_VEHICLE)
            })
        })
    }
}

/// Units are id-ascending; binary search, not a linear scan per selected id.
pub(crate) fn unit_by_sorted_id(units: &[UnitDto], id: u32) -> Option<&UnitDto> {
    let i = units.binary_search_by_key(&id, |u| u.id).ok()?;
    Some(&units[i])
}

fn unit_is_controllable(units: &[UnitDto], cargo: Option<&[CargoDto]>, id: u32) -> bool {
    let Some(u) = unit_by_sorted_id(units, id) else {
        return false;
    };
    u.player_commands() && u.hp > 0 && !u.sortie && !unit_is_passenger(cargo, id)
}

/// One-shot passenger id set when cargo is non-empty; `None` skips membership tests.
pub(crate) fn passenger_id_set(cargo: Option<&[CargoDto]>) -> Option<HashSet<u32>> {
    let entries = cargo?;
    if entries.is_empty() {
        return None;
    }
    let mut set = HashSet::new();
    for entry in entries {
        set.extend(entry.passengers.iter().copied());
    }
    if set.is_empty() { None } else { Some(set) }
}

/// Battle slices shared by selection and order helpers.
struct WorldView<'a> {
    units: &'a [UnitDto],
    poses: &'a [Pose],
    cargo: Option<&'a [CargoDto]>,
    deployed: Option<&'a [u32]>,
    catalog: &'a [Card],
    session: Option<&'a BattleSession>,
    land: Option<&'a Terrain>,
    /// Test-only feet gate; when set, overrides [`Terrain::in_playable`].
    #[cfg(test)]
    feet_gate: Option<&'a dyn Fn(i32, i32) -> bool>,
}

impl<'a> WorldView<'a> {
    fn marquee_candidate(&self, unit: &UnitDto) -> Option<bool> {
        match self.session {
            Some(session) => session.marquee_candidate(unit.id),
            None => Some(unit.kind != KIND_BASE),
        }
    }

    fn pick(&self, x: i32, y: i32, rendered: Option<PaintedPick>, surface: Option<SurfaceCell>) -> Option<&'a UnitDto> {
        match rendered {
            Some(PaintedPick(id)) => id
                .and_then(|id| unit_by_sorted_id(self.units, id))
                .filter(|u| {
                    u.hp > 0 && !u.sortie && feet_playable(u, self)
                        && !unit_is_passenger(self.cargo, u.id)
                }),
            None => hit_unit(x, y, self, surface),
        }
    }
}

/// Resolve button down against the last presented geometry. The same
/// eligibility and empty-pixel rules apply again at button up.
pub(crate) fn press_target(
    point: (i32, i32),
    state: &BattleResponse,
    poses: &[Pose],
    session: &BattleSession,
    land: &Terrain,
    rendered: Option<PaintedPick>,
    camera: (i32, i32),
) -> Option<u32> {
    let BattleResponse::State { units, cargo, deployed, catalog, .. } = state else {
        return None;
    };
    let world = WorldView {
        units,
        poses,
        cargo: cargo.as_deref(),
        deployed: deployed.as_deref(),
        catalog,
        session: Some(session),
        land: Some(land),
        #[cfg(test)]
        feet_gate: None,
    };
    let surface = if rendered.is_none() {
        let (wx, wy) = crate::game::screen_to_world(camera, point.0, point.1);
        land.pointer_cell(wx, wy, session)
    } else {
        None
    };
    world.pick(point.0, point.1, rendered, surface).map(|u| u.id)
}

/// Select / box / hostile pick: require map feet inside playable when land is bound.
fn feet_playable(unit: &UnitDto, world: &WorldView<'_>) -> bool {
    #[cfg(test)]
    if let Some(gate) = world.feet_gate {
        return gate(unit.x, unit.y);
    }
    match world.land {
        Some(land) => land.in_playable(unit.x, unit.y),
        None => true,
    }
}

/// Lookup in id-ascending [`Motion::poses`] (dead ids omitted; sparse ok).
pub(crate) fn pose_by_id(poses: &[Pose], id: u32) -> Option<&Pose> {
    let i = poses.binary_search_by_key(&id, |p| p.id).ok()?;
    Some(&poses[i])
}

/// Setup row → raw owner side (0, 1, then 4..=9). Matches desktop seat contract.
fn seat_side_for_row(row: usize) -> u8 {
    match row {
        0 => 0,
        1 => 1,
        2..=7 => (row as u8).saturating_add(2),
        _ => 0,
    }
}

/// Test a half-open rectangle in map space. Poses and input already use
/// the same camera origin. Shared edges belong to just one cell.
fn footprint_hit(pose: &Pose, x: i32, y: i32, w: i32, h: i32) -> bool {
    let dx = i64::from(x) - i64::from(pose.x) - i64::from(pose.cell_offset.0);
    let dy = i64::from(y) - i64::from(pose.y) - i64::from(pose.cell_offset.1);
    let row = 2 * dy + i64::from(HALF_W);
    let span = i64::from(2 * HALF_W);
    (0..span * i64::from(w.max(1))).contains(&(row + dx))
        && (0..span * i64::from(h.max(1))).contains(&(row - dx))
}

fn anchor_score((x, y): (i32, i32), px: i32, py: i32) -> Option<u32> {
    let dx = x.abs_diff(px);
    let dy = y.abs_diff(py);
    if dx > HALF_W as u32 || dy > 20 {
        return None;
    }
    Some(dx * dx + dy * dy / 2)
}

/// A hull sharing a foundation only owns its projected body. Its underlying
/// cell belongs to the structure even if the hull was created first.
pub(crate) fn body_hit(anchor: (i32, i32), px: i32, py: i32) -> Option<u32> {
    anchor_score(anchor, px, py).filter(|&score| score < PICK_SCORE)
}

/// All body hits outrank all ground hits. The foot can be a long way
/// from the opposite edge of its occupied cell, especially during a walk.
#[cfg(test)]
pub(crate) fn ground_hit(
    pose: &Pose,
    px: i32,
    py: i32,
    (w, h): (i32, i32),
) -> Option<u32> {
    ground_hit_from(pose, (pose.x, pose.y), px, py, (w, h), None)
}

/// The last body drawn and the cell occupied when the pointer is sampled
/// can straddle a cell boundary. Only the distance test uses the old anchor.
pub(crate) fn ground_hit_from(
    pose: &Pose,
    anchor: (i32, i32),
    px: i32,
    py: i32,
    (w, h): (i32, i32),
    surface: Option<SurfaceCell>,
) -> Option<u32> {
    if let Some(score) = body_hit(anchor, px, py) {
        return Some(score);
    }
    if let (Some(origin), Some(point)) = (pose.surface, surface) {
        return (point.lift == origin.lift
            && (0..w.max(1)).contains(&(point.xy.0 - origin.xy.0))
            && (0..h.max(1)).contains(&(point.xy.1 - origin.xy.1)))
            .then_some(PICK_SCORE);
    }
    footprint_hit(pose, px, py, w, h).then_some(PICK_SCORE)
}

/// Click between presentations. Rank the same displayed geometry as hover.
fn hit_unit<'a>(px: i32, py: i32, world: &WorldView<'a>, surface: Option<SurfaceCell>) -> Option<&'a UnitDto> {
    let mut best = None;
    for (idx, unit) in world.units.iter().enumerate() {
        if unit.hp <= 0 || unit.sortie || !feet_playable(unit, world) {
            continue;
        }
        let Some(pose) = pose_by_id(world.poses, unit.id) else { continue };
        let size = match unit.kind {
            KIND_INFANTRY | KIND_VEHICLE => (1, 1),
            KIND_BASE => foundation_size(unit, world.catalog, world.session),
            _ => continue,
        };
        let Some(score) = ground_hit_from(pose, (pose.x, pose.y), px, py, size, surface) else {
            continue;
        };
        if score == PICK_SCORE && unit.kind == KIND_VEHICLE
            && world.session.is_some_and(|s| s.vehicle_between_walls(unit.id))
        {
            continue;
        }
        let candidate = (score, unit.id, idx);
        if best.is_none_or(|prior| candidate < prior) && !unit_is_passenger(world.cargo, unit.id) {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, idx)| &world.units[idx])
}

/// Live [`BattleSession::structure_size`] when present; else catalog / type table.
fn foundation_size(
    unit: &UnitDto,
    catalog: &[Card],
    session: Option<&BattleSession>,
) -> (i32, i32) {
    if let Some(session) = session {
        if let Some((w, h)) = session.structure_size(unit.id) {
            return (w.max(1), h.max(1));
        }
    }
    let tid = unit
        .type_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    if !tid.is_empty() {
        if let Some(card) = catalog.iter().find(|c| c.type_id.eq_ignore_ascii_case(tid)) {
            return (card.w.max(1), card.h.max(1));
        }
        return known_building_foundation(tid);
    }
    (1, 1)
}

fn known_building_foundation(type_id: &str) -> (i32, i32) {
    match type_id.trim().to_ascii_uppercase().as_str() {
        "GACNST" | "NACNST" | "YACNST" => (4, 4),
        "GAPOWR" | "YAPOWR" => (2, 2),
        "NAPOWR" => (3, 2),
        "GAPILE" => (3, 2),
        "NAHAND" => (2, 2),
        "YABRCK" => (2, 3),
        "GAREFN" | "NAREFN" => (4, 3),
        "YAREFN" => (2, 2),
        "GAWEAP" | "NAWEAP" | "YAWEAP" => (5, 3),
        "GAYARD" | "NAYARD" | "YAYARD" => (4, 4),
        "GAAIRC" | "AMRADR" => (3, 2),
        "NARADR" => (2, 2),
        "GATECH" | "YATECH" => (3, 2),
        "NATECH" => (3, 3),
        "GADEPT" | "NADEPT" | "YADEPT" => (3, 3),
        "YAPSYT" => (3, 3),
        "NANRCT" => (4, 4),
        "YAGRND" => (3, 3),
        _ => (1, 1),
    }
}

/// Screen offset from top-left cell footpoint to foundation art centre.
pub(crate) fn building_art_center(pose: &Pose, fw: i32, fh: i32) -> (i32, i32) {
    let dx = fw.saturating_sub(1);
    let dy = fh.saturating_sub(1);
    let ox = (dx - dy) * HALF_W / 2;
    let oy = (dx + dy) * HALF_H / 2;
    (pose.x + ox, pose.y + oy)
}

fn unit_is_passenger(cargo: Option<&[CargoDto]>, id: u32) -> bool {
    let Some(cargo) = cargo else {
        return false;
    };
    cargo.iter().any(|c| c.passengers.contains(&id))
}

fn carrier_has_cargo(cargo: Option<&[CargoDto]>, id: u32) -> bool {
    cargo.is_some_and(|entries| {
        entries
            .iter()
            .any(|c| c.carrier == id && !c.passengers.is_empty())
    })
}

fn first_selected_engineer(ids: &[u32], units: &[UnitDto]) -> Option<u32> {
    for &id in ids {
        if let Some(unit) = units.iter().find(|u| u.id == id) {
            if unit.side == SIDE_PLAYER && unit.hp > 0 && is_engineer(unit) {
                return Some(id);
            }
        }
    }
    None
}

fn is_engineer(unit: &UnitDto) -> bool {
    let tid = unit
        .type_id
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    tid == "ENG" || tid == "ENGINEER" || tid == "SENGINEER" || tid.contains("ENGINEER")
}

pub(crate) fn is_mcv(unit: &UnitDto) -> bool {
    let tid = unit
        .type_id
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    matches!(tid.as_str(), "MCV" | "AMCV" | "SMCV" | "PCV")
}

fn is_brace_capable(unit: &UnitDto, deployed: Option<&[u32]>) -> bool {
    // DeployFire infantry appear in `deployed` when braced; also allow undeployed
    // GI-style when already listed historically. Without rules, treat infantry that
    // are in / were deployable via type hints lightly: only when already in deployed
    // snapshot or type looks like GI / CONS.
    if unit.kind != KIND_INFANTRY {
        return false;
    }
    if deployed.is_some_and(|d| d.contains(&unit.id)) {
        return true;
    }
    let tid = unit
        .type_id
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    matches!(tid.as_str(), "GI" | "CONSCR" | "CONS" | "GGI" | "INIT")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rera21_match::battle::Power;

    fn unit(id: u32, side: u8, kind: u8, x: i32, y: i32) -> UnitDto {
        UnitDto {
            id,
            side,
            kind,
            x,
            y,
            hp: if kind == KIND_BASE {
                800
            } else if kind == KIND_VEHICLE {
                240
            } else {
                100
            },
            type_id: None,
            max_hp: None,
            sight: None,
            sortie: false,
            stride: 0,
            stride_age: 0,
            air_height: 0,
            shared_control: false,
            flash_until: 0,
        }
    }

    fn with_type(mut u: UnitDto, tid: &str) -> UnitDto {
        u.type_id = Some(tid.into());
        u
    }

    fn state(units: Vec<UnitDto>) -> BattleResponse {
        state_with_catalog(units, Vec::new())
    }

    fn state_with_catalog(units: Vec<UnitDto>, catalog: Vec<Card>) -> BattleResponse {
        state_with_catalog_cargo(units, catalog, None)
    }

    fn state_with_catalog_cargo(
        units: Vec<UnitDto>,
        catalog: Vec<Card>,
        cargo: Option<Vec<CargoDto>>,
    ) -> BattleResponse {
        BattleResponse::State {
            tick: 0,
            winner: None,
            units: Box::new(units),
            credits: 0,
            queue: Box::new(Vec::new()),
            remaining: 0,
            stock: false,
            shots: Box::new(Vec::new()),
            impacts: None,
            catalog: Box::new(catalog),
            current: None,
            queues: None,
            power: Power::default(),
            depleted: Box::new(Vec::new()),
            vision: None,
            mission: None,
            cargo: cargo.map(Vec::into_boxed_slice),
            controls: None,
            deployed: None,
            support: None,
            descents: None,
        }
    }

    fn card(type_id: &str, w: i32, h: i32) -> Card {
        Card {
            type_id: type_id.into(),
            kind: KIND_BASE,
            tab: 0,
            cost: 0,
            ticks: 1,
            w,
            h,
            unlocked: true,
            enabled: true,
            water_bound: false,
            adjacent: 1,
        }
    }

    fn pose(id: u32, x: i32, y: i32) -> Pose {
        Pose {
            id,
            x,
            y,
            facing: 0,
            frame: 0,
            flash_q8: 0,
            cell_offset: (0, 0),
            surface: None,
            shadow_drop: 0,
            idle_ticks: 0,
            occupied: false,
        }
    }

    #[test]
    fn body_score_uses_the_registered_anchor_but_cell_pick_follows_the_new_foot() {
        let mut p = pose(1, 585, 434);
        p.cell_offset = (-20, 0);
        assert_eq!(ground_hit(&p, 605, 430, (1, 1)), None);
        assert_eq!(ground_hit_from(&p, (592, 434), 605, 430, (1, 1), None), Some(177));
        assert_eq!(ground_hit_from(&p, (592, 434), 565, 434, (1, 1), None), Some(PICK_SCORE));
        assert_eq!(ground_hit_from(&p, (565, 434), 605, 430, (1, 1), None), None);
    }

    #[test]
    fn captured_band_clips_to_the_field_and_cannot_fire_at_a_control() {
        let mut input = Input::default();
        let st = state((1..=4).map(|id| unit(id, SIDE_PLAYER, KIND_VEHICLE, 2, 2)).collect());
        let poses = [pose(1, 530, 440), pose(2, 1111, 927), pose(3, 1112, 600), pose(4, 510, 928)];
        input.down(400, 350);
        input.motion(1221, 950);
        assert_eq!(input.drag, Some((400, 350, 1111, 927)));
        assert_eq!(input.hover, (1221, 950));
        assert!(input.up(1221, 950, false, false, &st, &poses, Some((4, 4))).is_none());
        assert_eq!(input.selected, [1, 2]);
        input.down(404, 490);
        input.motion(1200, 512);
        assert!(input.up(1200, 512, false, false, &st, &poses, Some((5, 5))).is_none());
        assert_eq!(input.selected, [1, 2]);
        assert!(input.drag.is_none() && input.press.is_none());
    }

    #[test]
    fn captured_band_reenters_and_mode_cannot_open_a_marquee() {
        let mut input = Input::default();
        let st = state(vec![unit(1, SIDE_PLAYER, KIND_VEHICLE, 2, 2)]);
        let poses = [pose(1, 530, 440)];
        input.down(400, 350);
        input.motion(1220, 685);
        input.motion(638, 492);
        assert_eq!(input.drag, Some((400, 350, 638, 492)));
        assert!(input.up(638, 492, false, false, &st, &poses, None).is_none());
        assert_eq!(input.selected, [1]);
        input.mode = Mode::Place("B".to_string());
        input.down(400, 350);
        input.motion(1220, 685);
        assert!(input.drag.is_none());
        assert!(input.up(1220, 685, false, false, &st, &poses, Some((1, 1))).is_none());
        assert_eq!(input.mode, Mode::Place("B".to_string()));
    }

    #[test]
    fn empty_drag_preserves_group_and_subsequent_box_replaces_it() {
        let mut input = Input {
            selected: vec![1],
            ..Default::default()
        };
        let st = state(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
        ]);
        let poses = [pose(1, 100, 100), pose(2, 200, 100)];
        // Releasing off the playable surface preserves the group without issuing a move.
        for end in [310, 450] {
            input.down(300, 280);
            input.motion(end, 290);
            assert!(input.up(end, 290, false, false, &st, &poses, None).is_none());
            assert_eq!(input.selected, [1]);
        }
        input.down(186, 80);
        input.motion(216, 104);
        input.up(216, 104, false, false, &st, &poses, None);
        assert_eq!(input.selected, [2]);
    }

    #[test]
    fn empty_bands_dispatch_at_release_even_after_long_flicks() {
        let mut input = Input { selected: vec![1, 2], ..Default::default() };
        let st = state(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
                            unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0)]);
        let poses = [pose(1, 100, 100), pose(2, 200, 100)];
        for (dx, dy) in [(-101,-4),(-57,8),(-133,4),(-120,-6),(0,16),(31,0),(25,10),(0,0)] {
            input.down(800, 500);
            input.motion(620, 500);
            input.motion(800 + dx, 500 + dy);
            assert!(input.drag.is_some());
            let req = input.up(800 + dx, 500 + dy, false, false, &st, &poses, Some((5, 6)));
            assert!(matches!(req, Some(Request::Move { ids, x: 5, y: 6 }) if ids == [1, 2]));
            assert!(input.drag.is_none());
        }
        input.down(800, 500);
        assert!(input.up(640, 500, true, false, &st, &poses, Some((5, 6))).is_none());
        assert_eq!(input.selected, [1, 2]);
    }

    #[test]
    fn band_latches_at_five_and_only_empty_bands_fall_through() {
        let mut input = Input { selected: vec![1, 2], ..Default::default() };
        let st = state(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
                            unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
                            unit(3, SIDE_ENEMY, KIND_VEHICLE, 2, 0)]);
        let poses = [pose(1, 100, 100), pose(2, 200, 100), pose(3, 300, 100)];
        input.down(96, 100);
        input.motion(99, 104);
        assert!(input.drag.is_some());
        input.motion(100, 100);
        assert!(input.drag.is_some());
        assert!(input.up(100, 100, false, false, &st, &poses, Some((7, 5))).is_none());
        assert_eq!(input.selected, [1]);
        input.down(320, 120);
        assert!(input.up(300, 100, false, false, &st, &poses, Some((7, 5))).is_none());
        assert!(input.selected.is_empty());
    }

    #[test]
    fn painted_miss_cannot_select_through_a_covering_surface() {
        let st = state(vec![unit(1, SIDE_PLAYER, KIND_BASE, 0, 0)]);
        let poses = [pose(1, 100, 100)];
        for mode in [Mode::Normal, Mode::Repair, Mode::Sell] {
            let mut input = Input { mode, ..Default::default() };
            input.down(100, 100);
            let req = input.finish(
                100, 100, false, false, &st, &poses, Some(SurfaceCell { xy: (0, 0), lift: 0 }), None, None,
                Some(PaintedPick(None)), None,
            );
            assert!(req.is_none() && input.selected.is_empty());
        }
    }

    #[test]
    fn disarm_and_repair_have_distinct_cursors() {
        let action = TargetAction::Command(Request::DisarmCharge { ids: vec![3], target: 5 });
        assert_eq!(action.icon(), crate::cursor::Icon::Disarm);
    }

    #[test]
    fn restorative_order_uses_the_field_repair_cursor() {
        let action = TargetAction::Command(Request::RepairTarget { ids: vec![3], target: 5 });
        assert_eq!(action.icon(), crate::cursor::Icon::EngineerRepair);
    }

    #[test]
    fn mobile_selection_uses_the_anchor_then_the_visible_cell_even_between_frames() {
        let session = BattleSession::new();
        let land = crate::terrain::test_terrain_with_map(
            50, 50, [0, 0, 50, 50],
            (35..=45)
                .flat_map(|x| (35..=45).map(move |y| (x, y, 2, 0)))
                .collect(),
        );
        let candidate = with_type(unit(1, SIDE_PLAYER, KIND_VEHICLE, 40, 40), "AMCV");
        let state = state(vec![candidate]);
        let camera = land.world(40, 40);
        let mut p = pose(1, 556, 480);
        p.surface = Some(SurfaceCell { xy: (40, 40), lift: 0 });
        for facing in [0, 3, 5, 7] {
            p.facing = facing;
            for (dx, dy, hit) in [
                (20, -11, false), (23, -9, false), (26, -6, false),
                (27, 1, true), (28, 1, false), (0, -19, true), (0, -20, false),
                (29, 0, true), (30, 0, false),
            ] {
                let point = (p.x + dx, p.y + dy);
                let (wx, wy) = crate::game::screen_to_world(camera, point.0, point.1);
                let surface = land.pointer_cell(wx, wy, &session);
                let hover = ground_hit_from(&p, (p.x, p.y), point.0, point.1, (1, 1), surface);
                assert_eq!(hover.is_some(), hit, "hover at {point:?}");
                for sampled in [None, Some(PaintedPick(hover.map(|_| p.id)))] {
                    let target = press_target(point, &state, &[p], &session, &land, sampled, camera);
                    assert_eq!(target, hit.then_some(1), "press at {point:?}");
                    let mut input = Input::default();
                    input.down(point.0, point.1);
                    input.release(
                        point.0, point.1, false, false, &state, &[p], surface,
                        &session, &land, sampled,
                    );
                    assert_eq!(input.selected.as_slice() == [1], hit, "release at {point:?}");
                }
            }
        }
    }

    #[test]
    fn pointer_region_combines_cell_and_origin_without_a_sprite_rectangle() {
        let p = pose(1, 100, 99);
        for (dx, dy, inside) in [
            (27, 0, true), (28, 0, false), (0, -20, true), (0, -21, false),
            (0, 18, true), (0, 19, false), (11, 11, true), (12, 10, false),
            (12, -10, true), (20, 4, false), (20, -5, true),
        ] {
            assert_eq!(ground_hit(&p, 100 + dx, 100 + dy, (1, 1)).is_some(), inside, "{dx},{dy}");
        }
        for (dx, dy, inside) in [
            (57, 0, true), (58, 0, false), (0, -35, true), (0, -36, false),
            (0, 28, true), (0, 29, false), (30, -16, true), (30, -17, false),
            (10, -30, true), (10, -31, false),
        ] {
            assert_eq!(ground_hit(&p, 100 + dx, 115 + dy, (2, 2)).is_some(), inside, "{dx},{dy}");
        }
        assert!(ground_hit(&p, 190, 145, (4, 1)).is_some());
        assert!(ground_hit(&p, 10, 145, (4, 1)).is_none());
    }

    #[test]
    fn off_center_infantry_do_not_drag_a_whole_tile_over_the_adjacent_foundation() {
        let mut foot = pose(1, 451, 389);
        foot.cell_offset = (15, 0);
        let building = pose(2, 376, 374);
        for x in 428..=440 {
            let person = ground_hit(&foot, x, 390, (1, 1));
            let site = ground_hit(&building, x, 390, (2, 2));
            assert_eq!(person.is_some(), x >= 437, "person at {x}");
            assert_eq!(site.is_some(), x <= 433, "site at {x}");
        }
        // The far edge of the occupied cell also remains selectable.
        assert_eq!(ground_hit(&foot, 493, 390, (1, 1)), Some(PICK_SCORE));
        assert_eq!(ground_hit(&foot, 494, 390, (1, 1)), None);
    }

    #[test]
    fn click_score_and_special_action_are_decided_at_release() {
        let st = state(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
                            unit(2, SIDE_ENEMY, KIND_VEHICLE, 1, 0)]);
        let poses = [pose(1, 100, 100), pose(2, 200, 99)];
        for (x, y, attack) in [(173,100,true),(172,100,false),(200,118,true),(200,119,false)] {
            let mut input = Input { selected: vec![1], ..Default::default() };
            input.down(if x < 200 { 345 - x } else { x }, y);
            let req = input.up(x, y, false, false, &st, &poses, Some((5, 6)));
            assert_eq!(matches!(req, Some(Request::Attack{target: 2, ..})), attack);
        }
    }

    #[test]
    fn held_action_is_visual_only_and_release_picks_the_current_body() {
        use crate::cursor::Icon;
        let mut input = Input { selected: vec![1], ..Default::default() };
        let st = state(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_ENEMY, KIND_VEHICLE, 3, 2),
        ]);
        input.begin_press(40, 40, Icon::NoEnter);
        input.motion(44, 42);
        assert_eq!(input.held_icon(), Some(Icon::NoEnter));
        let away = [pose(1, 100, 100), pose(2, 200, 200)];
        let req = input.up(44, 42, false, false, &st, &away, Some((5, 6)));
        assert!(matches!(req, Some(Request::Move { x: 5, y: 6, .. })));
        assert_eq!(input.held_icon(), None);

        input.begin_press(40, 40, Icon::Move);
        let arrived = [pose(1, 100, 100), pose(2, 40, 40)];
        let req = input.up(40, 40, false, false, &st, &arrived, Some((5, 6)));
        assert!(matches!(req, Some(Request::Attack { target: 2, .. })));
        assert_eq!(input.held_icon(), None);
    }

    #[test]
    fn marquee_and_interruption_release_the_icon_without_losing_inspection() {
        use crate::cursor::Icon;
        let mut input = Input { inspected: Some(7), ..Default::default() };
        input.begin_press(40, 40, Icon::Enter);
        input.motion(43, 44);
        input.motion(40, 40);
        assert!(input.drag.is_some());
        assert_eq!(input.held_icon(), None);
        input.abort_press();
        assert!(input.drag.is_none());
        assert_eq!(input.inspected, Some(7));
        input.begin_press(40, 40, Icon::Attack);
        input.abort_press();
        assert_eq!(input.held_icon(), None);
        assert_eq!(input.inspected, Some(7));
        input.begin_press(40, 40, Icon::Enter);
        input.cancel();
        assert_eq!(input.held_icon(), None);
        assert_eq!(input.inspected, None);
    }

    #[test]
    fn click_jitter_under_drag_threshold_still_issues_move() {
        let mut input = Input {
            selected: vec![1],
            ..Default::default()
        };
        let st = state(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
        let poses = [pose(1, 100, 100)];
        // Rapid re-order with a few px of pointer noise must stay a click.
        input.down(40, 40);
        input.motion(44, 42); // 4px < DRAG_PX
        assert!(input.drag.is_none());
        let r = input.up(44, 42, false, false, &st, &poses, Some((5, 6)));
        assert!(matches!(
            r,
            Some(Request::Move {
                ids,
                x: 5,
                y: 6
            }) if ids == vec![1]
        ));
        assert_eq!(input.selected, vec![1]);

        // Second quick destination change still issues Move.
        input.down(80, 80);
        input.motion(83, 81);
        let r = input.up(83, 81, false, false, &st, &poses, Some((9, 2)));
        assert!(matches!(
            r,
            Some(Request::Move {
                ids,
                x: 9,
                y: 2
            }) if ids == vec![1]
        ));
    }

    #[test]
    fn near_body_click_on_selected_issues_move_not_reselect() {
        let mut input = Input {
            selected: vec![1, 3],
            last_select: Some(1),
            ..Default::default()
        };
        let st = state(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            unit(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
        ]);
        // Click near an already-selected foot → Move, keep multi-select.
        let poses = [pose(1, 200, 200), pose(2, 400, 200), pose(3, 500, 200)];
        input.down(210, 205);
        let r = input.up(210, 205, false, false, &st, &poses, Some((7, 8)));
        assert!(matches!(
            r,
            Some(Request::Move {
                ids,
                x: 7,
                y: 8
            }) if ids == vec![1, 3]
        ));
        assert_eq!(input.selected, vec![1, 3], "near-body must not collapse multi-select");

        // Off-map / no cell on selected body: keep selection, no request.
        input.down(210, 205);
        let r = input.up(210, 205, false, false, &st, &poses, None);
        assert!(r.is_none());
        assert_eq!(input.selected, vec![1, 3]);

        // Unselected own body still replaces selection (no move).
        input.down(400, 200);
        let r = input.up(400, 200, false, false, &st, &poses, Some((3, 3)));
        assert!(r.is_none());
        assert_eq!(input.selected, vec![2]);
    }

    #[test]
    fn delegated_commands_are_independent_of_team_color_and_expire_on_transfer() {
        let mut input = Input::default();
        let mut units = vec![
            unit(1, 2, KIND_INFANTRY, 0, 0),
            unit(2, 2, KIND_INFANTRY, 1, 0),
        ];
        units[1].shared_control = true;
        let poses = vec![pose(1, 100, 100), pose(2, 120, 100)];
        input.down(90, 90);
        input.motion(150, 120);
        input.up(150, 120, false, false, &state(units.clone()), &poses, None);
        assert_eq!(input.selected, vec![2]);
        input.sync_live_selection(&units, None);
        assert_eq!(input.selected, vec![2]);
        units[1].shared_control = false;
        input.sync_live_selection(&units, None);
        assert!(input.selected.is_empty());
    }

    #[test]
    fn box_select_own_mobile_excludes_building_and_enemy() {
        let mut input = Input::default();
        let units = vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
            unit(3, SIDE_PLAYER, KIND_BASE, 2, 0),
            unit(4, SIDE_ENEMY, KIND_INFANTRY, 3, 0),
        ];
        let poses = vec![
            pose(1, 100, 100),
            pose(2, 120, 100),
            pose(3, 140, 100),
            pose(4, 160, 100),
        ];
        let st = state(units);
        input.down(90, 90);
        input.motion(170, 120); // past DRAG_PX
        assert!(input.drag.is_some());
        let req = input.up(170, 120, false, false, &st, &poses, None);
        assert!(req.is_none());
        assert!(input.selected.contains(&1));
        assert!(input.selected.contains(&2));
        assert!(!input.selected.contains(&3), "building excluded");
        assert!(!input.selected.contains(&4), "enemy excluded");
    }

    #[test]
    fn shift_box_appends_union_and_drag_needs_drag_threshold() {
        let mut input = Input {
            selected: vec![1],
            ..Default::default()
        };
        let units = vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
        ];
        let poses = vec![pose(1, 50, 50), pose(2, 80, 50)];
        let st = state(units);

        input.down(40, 40);
        input.motion(44, 40); // 4px — still under DRAG_PX
        assert!(input.drag.is_none());
        input.motion(47, 40); // 7px ≥ DRAG_PX
        assert_eq!(input.drag, Some((40, 40, 47, 40)));

        // Expand box to cover both; Shift appends as union (keeps 1, adds 2).
        input.motion(100, 70);
        let _ = input.up(100, 70, true, false, &st, &poses, None);
        assert!(input.selected.contains(&1), "shift box must not toggle off");
        assert!(input.selected.contains(&2), "shift box appends new hit");
        assert_eq!(input.selected, vec![1, 2]);
    }

    #[test]
    fn box_select_excludes_passengers_and_shift_keeps_stable_order() {
        // Units list order 1,2,3,4; 2 is boarded. Marquee covers all feet.
        let units = vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
            unit(3, SIDE_PLAYER, KIND_INFANTRY, 2, 0),
            unit(4, SIDE_PLAYER, KIND_VEHICLE, 3, 0),
        ];
        let poses = vec![
            pose(1, 100, 100),
            pose(2, 120, 100),
            pose(3, 140, 100),
            pose(4, 160, 100),
        ];
        let st = state_with_catalog_cargo(
            units,
            Vec::new(),
            Some(vec![CargoDto {
                carrier: 4,
                passengers: vec![2],
                used: 1,
            }]),
        );

        let mut input = Input::default();
        input.down(90, 90);
        input.motion(180, 120);
        let req = input.up(180, 120, false, false, &st, &poses, None);
        assert!(req.is_none());
        assert_eq!(
            input.selected,
            vec![1, 3, 4],
            "hit order follows units; passenger excluded"
        );
        assert!(
            !input.selected.contains(&2),
            "boarded rider must not enter marquee selection"
        );

        // Prior order [4, 1]; Shift appends new hits in units order without shuffle.
        input.selected = vec![4, 1];
        input.down(90, 90);
        input.motion(180, 120);
        let _ = input.up(180, 120, true, false, &st, &poses, None);
        assert_eq!(
            input.selected,
            vec![4, 1, 3],
            "shift keeps prior order and appends remaining hits stably"
        );
    }

    #[test]
    fn marquee_ending_on_parked_hull_does_not_deploy_it() {
        let mut session = BattleSession::new();
        let start = serde_json::json!({
            "op":"start", "profileId":"ra2", "width":12, "height":10, "blocked":[],
            "rules":{
                "BuildingTypes":[["0","PAD"]], "VehicleTypes":[["0","CAR"]],
                "PAD":[["Strength","800"],["Bunker","yes"],["NumberImpassableRows","0"]],
                "CAR":[["Strength","300"],["Speed","6"],["Sight","6"],["Turret","yes"],["Primary","105mm"]]
            },
            "types":{"1":"CAR","2":"PAD","3":"CAR"}, "foundations":{"2":[2,2]},
            "units":[
                {"id":1,"side":0,"kind":1,"x":2,"y":3,"hp":240},
                {"id":2,"side":0,"kind":2,"x":3,"y":3,"hp":800},
                {"id":3,"side":1,"kind":1,"x":10,"y":8,"hp":240}
            ]
        });
        let mut st = session.handle(&serde_json::to_vec(&start).unwrap());
        let enter = session.contextual_order(&[1], 2).unwrap();
        session.dispatch(enter);
        for _ in 0..160 {
            st = session.dispatch(Request::Step { ticks: 1, selected: vec![] });
            if session.in_tank_berth(1) { break; }
        }
        assert!(session.in_tank_berth(1));
        let mut input = Input { selected: vec![1], ..Default::default() };
        let poses = [pose(1, 400, 400), pose(2, 400, 385)];
        let release = |i: &mut Input, y| i.release_gated(
            400, y, false, false, &st, &poses, Some((3, 3)), Some(&session), &|_, _| true,
        );
        input.down(354, 358);
        input.motion(400, 396);
        assert!(release(&mut input, 396).is_none());
        assert!(input.selected.is_empty());
        input.down(400, 381);
        assert!(release(&mut input, 381).is_none());
        assert_eq!(input.selected, [2]);
        input.down(400, 396);
        assert!(release(&mut input, 396).is_none());
        assert_eq!(input.selected, [1]);
        input.down(400, 396);
        assert!(matches!(release(&mut input, 396), Some(Request::Deploy { id: 1 })));
    }

    #[test]
    fn ordinary_building_consumes_band_without_joining_group() {
        // Ordinary buildings use click selection.
        let sole_units = vec![with_type(unit(3, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST")];
        let sole_poses = vec![pose(3, 400, 400)];
        let sole_st = state(sole_units);
        let mut input = Input::default();
        input.down(300, 300);
        input.motion(500, 500);
        let req = input.up(500, 500, false, false, &sole_st, &sole_poses, None);
        assert!(req.is_none());
        assert!(input.selected.is_empty());

        // Building + mobile under one marquee → drop base building.
        let mixed = vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
            with_type(unit(3, SIDE_PLAYER, KIND_BASE, 2, 0), "GACNST"),
        ];
        let mixed_poses = vec![pose(1, 100, 100), pose(2, 120, 100), pose(3, 140, 100)];
        let mixed_st = state(mixed);
        input.selected.clear();
        input.down(90, 90);
        input.motion(170, 120);
        let _ = input.up(170, 120, false, false, &mixed_st, &mixed_poses, None);
        assert!(input.selected.contains(&1));
        assert!(input.selected.contains(&2));
        assert!(
            !input.selected.contains(&3),
            "multi-hit must drop base building"
        );

        // Shift preserves prior selection over ordinary buildings.
        input.selected = vec![1];
        input.down(300, 300);
        input.motion(500, 500);
        let _ = input.up(500, 500, true, false, &sole_st, &sole_poses, None);
        assert_eq!(input.selected, [1]);
    }

    #[test]
    fn click_select_and_move_attack_and_cancel() {
        let mut input = Input::default();
        let units = vec![
            with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "E1"),
            unit(9, SIDE_ENEMY, KIND_INFANTRY, 5, 5),
        ];
        let poses = vec![pose(1, 200, 200), pose(9, 400, 400)];
        let st = state(units);

        input.down(200, 200);
        let r = input.up(200, 200, false, false, &st, &poses, None);
        assert!(r.is_none());
        assert_eq!(input.selected, vec![1]);

        input.down(400, 400);
        let r = input.up(400, 400, false, false, &st, &poses, None);
        assert!(matches!(
            r,
            Some(Request::Attack {
                ids,
                target: 9
            }) if ids == vec![1]
        ));

        input.down(10, 10);
        let r = input.up(10, 10, false, false, &st, &poses, Some((3, 4)));
        assert!(matches!(
            r,
            Some(Request::Move {
                ids,
                x: 3,
                y: 4
            }) if ids == vec![1]
        ));

        // Ctrl+Shift attack-move to ground.
        input.down(10, 10);
        let r = input.up(10, 10, true, true, &st, &poses, Some((7, 8)));
        assert!(matches!(
            r,
            Some(Request::AttackMove {
                ids,
                x: 7,
                y: 8
            }) if ids == vec![1]
        ));

        input.cancel();
        assert!(input.selected.is_empty());
    }

    #[test]
    fn engineer_capture_and_mcv_double_select_deploy() {
        let mut input = Input::default();
        let units = vec![
            with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "ENGINEER"),
            with_type(unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0), "AMCV"),
            unit(3, SIDE_ENEMY, KIND_BASE, 4, 4),
        ];
        let poses = vec![pose(1, 100, 100), pose(2, 300, 300), pose(3, 500, 500)];
        let st = state(units);

        input.down(100, 100);
        let _ = input.up(100, 100, false, false, &st, &poses, None);
        assert_eq!(input.selected, vec![1]);
        input.down(500, 500);
        let r = input.up(500, 500, false, false, &st, &poses, None);
        assert!(matches!(r, Some(Request::Capture { id: 1, target: 3 })));

        input.selected.clear();
        input.down(300, 300);
        let _ = input.up(300, 300, false, false, &st, &poses, None);
        assert_eq!(input.selected, vec![2]);
        // Second click on same sole MCV → deploy.
        input.down(300, 300);
        let r = input.up(300, 300, false, false, &st, &poses, None);
        assert!(matches!(r, Some(Request::Deploy { id: 2 })));
    }

    #[test]
    fn hotkeys_stop_guard_scatter_and_place_mode() {
        let mut input = Input {
            selected: vec![1, 2],
            ..Default::default()
        };
        let st = state(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
        ]);
        assert!(matches!(
            input.command(Command::StopObject, &st),
            Some(Request::Stop { ids }) if ids == vec![1, 2]
        ));
        assert!(matches!(
            input.command(Command::GuardObject, &st),
            Some(Request::Guard { ids }) if ids == vec![1, 2]
        ));
        assert!(matches!(
            input.command(Command::ScatterObject, &st),
            Some(Request::Scatter { ids }) if ids == vec![1, 2]
        ));

        // The card is no longer in the catalog. A ready footprint still
        // supplies the size to both the pointer preview and place request.
        let mut st = st;
        if let BattleResponse::State { current, .. } = &mut st {
            *current = Some(Box::new(rera21_match::battle::Current {
                type_id: "GAPILE".into(),
                remaining: 0,
                total: 12,
                ready: true,
                w: 4,
                h: 2,
                water_bound: false,
                adjacent: 0,
            }));
        }
        input.mode = Mode::Place("GAPILE".into());
        let poses: Vec<Pose> = Vec::new();
        input.down(0, 0);
        let r = input.up(0, 0, false, false, &st, &poses, Some((2, 3)));
        assert!(matches!(
            r,
            Some(Request::Place {
                x: 1,
                y: 3,
                type_id: Some(ref t)
            }) if t == "GAPILE"
        ));
        input.cancel();
        assert_eq!(input.mode, Mode::Normal);
    }

    #[test]
    fn key_d_multi_deploy_selected_single_unload_and_deploy() {
        // Multi-select: one DeploySelected with stable selection order (no name filter).
        let mut input = Input {
            selected: vec![3, 1, 2],
            ..Default::default()
        };
        let st = state(vec![
            with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "GI"),
            with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0), "E1"),
            with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "AMCV"),
        ]);
        assert!(matches!(
            input.command(Command::DeployObject, &st),
            Some(Request::DeploySelected { ids }) if ids == vec![3, 1, 2]
        ));

        // Single MCV / brace → Deploy; loaded carrier → Unload.
        input.selected = vec![3];
        assert!(matches!(
            input.command(Command::DeployObject, &st),
            Some(Request::Deploy { id: 3 })
        ));
        input.selected = vec![1];
        assert!(matches!(
            input.command(Command::DeployObject, &st),
            Some(Request::Deploy { id: 1 })
        ));

        let st_cargo = state_with_catalog_cargo(
            vec![
                with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "GI"),
                with_type(unit(4, SIDE_PLAYER, KIND_VEHICLE, 1, 0), "APC"),
            ],
            Vec::new(),
            Some(vec![CargoDto {
                carrier: 4,
                passengers: vec![1],
                used: 1,
            }]),
        );
        input.selected = vec![4];
        assert!(matches!(
            input.command(Command::DeployObject, &st_cargo),
            Some(Request::Unload { id: 4 })
        ));
        // Multi still uses DeploySelected even when one id is a carrier.
        input.selected = vec![4, 3];
        // Prune drops boarded passenger 1 if present; keep carrier+MCV.
        let st_multi = state_with_catalog_cargo(
            vec![
                with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "AMCV"),
                with_type(unit(4, SIDE_PLAYER, KIND_VEHICLE, 1, 0), "APC"),
            ],
            Vec::new(),
            Some(vec![CargoDto {
                carrier: 4,
                passengers: vec![9],
                used: 1,
            }]),
        );
        assert!(matches!(
            input.command(Command::DeployObject, &st_multi),
            Some(Request::DeploySelected { ids }) if ids == vec![4, 3]
        ));
    }

    #[test]
    fn support_mode_map_click_emits_once_cancel_clears_without_move() {
        let mut input = Input {
            selected: vec![1],
            mode: Mode::Support("ParaDrop".into()),
            ..Default::default()
        };
        let st = state(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
        let poses: Vec<Pose> = Vec::new();

        // Off-map / non-playable cell: no request, mode stays armed.
        input.down(10, 10);
        assert!(input.up(10, 10, false, false, &st, &poses, None).is_none());
        assert_eq!(input.mode, Mode::Support("ParaDrop".into()));

        // Playable cell: exactly one Support request with the armed key.
        input.down(20, 20);
        let r = input.up(20, 20, false, false, &st, &poses, Some((7, 8)));
        assert!(matches!(
            r,
            Some(Request::Support {
                ref key,
                x: 7,
                y: 8
            }) if key == "ParaDrop"
        ));
        // Mode exit is the caller's receipt handler; release itself does not clear.
        assert_eq!(input.mode, Mode::Support("ParaDrop".into()));
        assert_eq!(input.selected, vec![1], "support click must not reselect");

        // Right-click cancel: no move request, selection kept, mode cleared.
        input.cancel();
        assert_eq!(input.mode, Mode::Normal);
        assert_eq!(input.selected, vec![1]);

        // Esc clears support targeting the same way.
        input.mode = Mode::Support("AmerParaDrop".into());
        input.cancel();
        assert_eq!(input.mode, Mode::Normal);
        assert_eq!(input.selected, vec![1]);
    }

    #[test]
    fn attack_move_mode_ground_cancel_and_ctrl_shift() {
        let mut input = Input::default();
        let units = vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(3, SIDE_PLAYER, KIND_BASE, 2, 0),
        ];
        let poses = vec![pose(1, 100, 100), pose(3, 200, 200)];
        let st = state(units);

        // Building-only selection: AttackMove must not enter attack-move.
        input.selected = vec![3];
        assert!(input.command(Command::AttackMove, &st).is_none());
        assert_eq!(input.mode, Mode::Normal);

        // Own mobile selected → AttackMove enters Mode::AttackMove.
        input.selected = vec![1];
        assert!(input.command(Command::AttackMove, &st).is_none());
        assert_eq!(input.mode, Mode::AttackMove);

        // Ground left-click issues AttackMove.
        input.down(10, 10);
        let r = input.up(10, 10, false, false, &st, &poses, Some((4, 5)));
        assert!(matches!(
            r,
            Some(Request::AttackMove {
                ids,
                x: 4,
                y: 5
            }) if ids == vec![1]
        ));

        // Right-click cancels mode (selection kept).
        input.cancel();
        assert_eq!(input.mode, Mode::Normal);
        assert_eq!(input.selected, vec![1]);

        // Classic Ctrl+Shift left-click still attack-moves without KeyA mode.
        input.down(10, 10);
        let r = input.up(10, 10, true, true, &st, &poses, Some((6, 7)));
        assert!(matches!(
            r,
            Some(Request::AttackMove {
                ids,
                x: 6,
                y: 7
            }) if ids == vec![1]
        ));
        assert_eq!(input.mode, Mode::Normal);
    }

    #[test]
    fn xmp29u2_conyard_iso_pick_roof_sides_and_miss_outside() {
        // XMP29U2 construction yard: footpoint (390,480), ~x286..493 y449..584.
        let mut input = Input::default();
        let yard = with_type(unit(1, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST");
        let poses = vec![pose(1, 390, 480)];
        let st = state_with_catalog(vec![yard], vec![card("GAPOWR", 2, 2)]);

        // Roof / deck and left tower — outside r=28, must still select.
        input.down(441, 505);
        let _ = input.up(441, 505, false, false, &st, &poses, None);
        assert_eq!(input.selected, vec![1], "deck (441,505) selects yard");

        input.selected.clear();
        input.down(334, 516);
        let _ = input.up(334, 516, false, false, &st, &poses, None);
        assert_eq!(input.selected, vec![1], "left tower (334,516) selects yard");

        // Corner-outside empty ground must not hit the r=28-era false positive either.
        input.selected.clear();
        input.down(286, 449);
        let _ = input.up(286, 449, false, false, &st, &poses, None);
        assert!(
            input.selected.is_empty(),
            "outside corner empty ground must miss"
        );
        input.down(200, 480);
        let _ = input.up(200, 480, false, false, &st, &poses, None);
        assert!(input.selected.is_empty(), "far side empty ground must miss");
    }

    #[test]
    fn repair_and_sell_hit_conyard_iso_not_radius() {
        let yard = with_type(unit(1, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST");
        let poses = vec![pose(1, 390, 480)];
        let st = state(vec![yard]);

        let mut input = Input {
            mode: Mode::Repair,
            ..Default::default()
        };
        input.down(441, 505);
        let r = input.up(441, 505, false, false, &st, &poses, None);
        assert!(matches!(r, Some(Request::Repair { id: 1 })));

        input.mode = Mode::Sell;
        input.down(334, 516);
        let r = input.up(334, 516, false, false, &st, &poses, None);
        assert!(matches!(r, Some(Request::Sell { id: 1 })));

        input.mode = Mode::Repair;
        input.down(286, 449);
        let r = input.up(286, 449, false, false, &st, &poses, None);
        assert!(r.is_none(), "repair must miss outside corner");
    }

    #[test]
    fn mobile_beats_background_building_and_enemy_yard_iso() {
        let mut input = Input::default();
        let units = vec![
            with_type(unit(1, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST"),
            with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 11, 10), "E1"),
            with_type(unit(9, SIDE_ENEMY, KIND_BASE, 20, 20), "NACNST"),
        ];
        // Infantry stands on the yard deck; circle pick must win over the building.
        let poses = vec![pose(1, 390, 480), pose(2, 441, 505), pose(9, 700, 500)];
        let st = state(units);

        input.down(441, 505);
        let _ = input.up(441, 505, false, false, &st, &poses, None);
        assert_eq!(input.selected, vec![2], "mobile preferred over yard");

        // Enemy conyard left tower via type foundation (not in player catalog).
        input.selected = vec![2];
        input.down(644, 536);
        let r = input.up(644, 536, false, false, &st, &poses, None);
        assert!(matches!(
            r,
            Some(Request::Attack {
                ids,
                target: 9
            }) if ids == vec![2]
        ));
    }

    #[test]
    fn catalog_card_size_overrides_type_table_for_pick() {
        let mut input = Input::default();
        // Type table would be 4×4; catalog shrinks to 1×1 so deck click misses.
        let yard = with_type(unit(1, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST");
        let poses = vec![pose(1, 390, 480)];
        let st = state_with_catalog(vec![yard], vec![card("GACNST", 1, 1)]);

        input.down(441, 505);
        let _ = input.up(441, 505, false, false, &st, &poses, None);
        assert!(
            input.selected.is_empty(),
            "catalog 1×1 must not cover distant deck"
        );

        input.down(390, 480);
        let _ = input.up(390, 480, false, false, &st, &poses, None);
        assert_eq!(input.selected, vec![1], "footpoint still selectable");
    }

    #[test]
    fn launch_selection_restores_only_owned_returnees_unless_replaced() {
        let mut input = Input { selected: vec![1, 2, 3], ..Default::default() };
        let mut units = [
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 2),
            unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
            unit(3, SIDE_PLAYER, KIND_INFANTRY, 3, 2),
            unit(4, SIDE_PLAYER, KIND_VEHICLE, 4, 2),
        ];
        input.sync_launch_selection(&units[3..], None, |id| id == 1 || id == 2);
        assert!(input.selected.is_empty());
        assert_eq!(input.returning, [1, 2]);
        units[1].side = SIDE_ENEMY;
        input.sync_launch_selection(&units, None, |_| false);
        assert_eq!(input.selected, [1]);
        assert!(input.returning.is_empty());
        input.sync_launch_selection(&units[1..], None, |id| id == 1);
        input.replace_selection([4]);
        input.sync_launch_selection(&units, None, |_| false);
        assert_eq!(input.selected, [4]);
        input.replace_selection([1]);
        input.sync_launch_selection(&units[1..], None, |id| id == 1);
        input.cancel();
        input.sync_launch_selection(&units, None, |_| false);
        assert!(input.selected.is_empty());
    }

    #[test]
    fn sync_live_selection_drops_dead_keeps_groups_and_skips_empty() {
        let mut input = Input {
            selected: vec![1, 2, 3],
            ..Default::default()
        };
        input.groups[2] = vec![1, 2, 3];
        input.last_select = Some(2);

        let mut units = vec![
            unit(1, SIDE_PLAYER, KIND_VEHICLE, 0, 0),
            unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
            unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0),
        ];
        // Mid-fight: one tank destroyed — leave groups alone.
        units[1].hp = 0;
        input.sync_live_selection(&units, None);
        assert_eq!(input.selected, vec![1, 3]);
        assert_eq!(input.groups[2], vec![1, 2, 3], "groups unchanged");
        assert_eq!(input.last_select, None, "stale sole-select cleared");

        // Same selection after cell move — no churn.
        units[0].x = 5;
        units[2].y = 7;
        input.last_select = Some(3);
        input.sync_live_selection(&units, None);
        assert_eq!(input.selected, vec![1, 3]);
        assert_eq!(input.last_select, Some(3));

        // Missing / boarded / flipped / sortie ids leave the selection.
        let mut boarded = unit(4, SIDE_PLAYER, KIND_INFANTRY, 3, 0);
        boarded.hp = 100;
        let mut sortie = unit(5, SIDE_PLAYER, KIND_VEHICLE, 4, 0);
        sortie.sortie = true;
        let live = vec![
            unit(1, SIDE_PLAYER, KIND_VEHICLE, 0, 0),
            unit(3, SIDE_ENEMY, KIND_VEHICLE, 2, 0),
            boarded,
            sortie,
        ];
        input.selected = vec![1, 3, 4, 5, 99];
        input.groups[2] = vec![1, 99];
        input.sync_live_selection(
            &live,
            Some(&[CargoDto {
                carrier: 1,
                passengers: vec![4],
                used: 1,
            }]),
        );
        assert_eq!(
            input.selected,
            vec![1],
            "lost / enemy / cargo / sortie dropped"
        );
        assert_eq!(input.groups[2], vec![1, 99], "groups still untouched");

        // Empty selection: early return, capacity untouched.
        input.selected.clear();
        let cap = input.selected.capacity();
        input.sync_live_selection(&live, None);
        assert!(input.selected.is_empty());
        assert_eq!(input.selected.capacity(), cap);
    }

    #[test]
    fn selection_priority_is_per_type_for_even_odd_and_appended_groups() {
        let units = [
            with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "Scout"),
            with_type(unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0), "tank"),
            with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "Tank"),
            with_type(unit(4, SIDE_PLAYER, KIND_VEHICLE, 3, 0), "Tank"),
            with_type(unit(5, SIDE_PLAYER, KIND_VEHICLE, 4, 0), "Tank"),
        ];
        let mut input = Input::default();
        for count in 2..=4 {
            input.selected = (2..2 + count).collect();
            input.order_selection(&units);
            assert!(input.selected.is_sorted());
        }
        input.front_types = vec!["TANK".into()];
        for count in 2..=4 {
            input.selected = (2..2 + count).collect();
            input.order_selection(&units);
            assert_eq!(input.selected, (2..2 + count).rev().collect::<Vec<_>>());
        }
        input.selected = vec![2, 3, 1, 4, 5];
        input.order_additions(&units, 2);
        assert_eq!(input.selected, [5, 4, 2, 3, 1]);
        input.selected = vec![1, 2];
        let _ = input.click_select(&units[2], true, None, None);
        assert_eq!(input.selected, [3, 1, 2]);
    }

    #[test]
    fn control_groups_assign_recall_append_and_prune() {
        let mut input = Input {
            selected: vec![1, 2],
            front_types: vec!["E1".into()],
            ..Default::default()
        };
        let alive = vec![
            with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "E1"),
            with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0), "E1"),
            with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "HTNK"),
            with_type(unit(4, SIDE_PLAYER, KIND_INFANTRY, 3, 0), "E1"),
        ];
        let st = state(alive.clone());

        assert!(input.command(Command::Team(Team::Create, 1), &st).is_none());
        assert_eq!(input.groups[1], vec![1, 2]);

        input.selected = vec![3];
        assert!(input.command(Command::Team(Team::Select, 1), &st).is_none());
        assert_eq!(input.selected, vec![2, 1]);

        assert!(input.command(Command::Team(Team::Add, 1), &st).is_none());
        assert_eq!(input.selected, vec![2, 1], "append dedupes existing ids");

        input.selected = vec![3];
        assert!(input.command(Command::Team(Team::Add, 1), &st).is_none());
        assert_eq!(input.selected, vec![2, 1, 3]);

        assert_eq!(input.groups[1], [1, 2]);
        input.selected = vec![1];
        input.command(Command::Team(Team::Create, 2), &st);
        assert_eq!(input.groups[1], [2]);
        assert_eq!(input.groups[2], [1]);
        input.command(Command::Team(Team::Select, 3), &st);
        assert_eq!(input.selected, [1]);
        input.command(Command::Team(Team::Select, 1), &st);
        input.command(Command::Team(Team::Add, 2), &st);
        assert_eq!(input.selected, [1, 2]);

        // Dead / flipped / passenger dropped from selection and stored groups.
        let mut dead = alive;
        dead[0].hp = 0;
        dead[1].side = SIDE_ENEMY;
        let st = state_with_catalog_cargo(
            dead,
            Vec::new(),
            Some(vec![CargoDto {
                carrier: 3,
                passengers: vec![4],
                used: 1,
            }]),
        );
        input.selected = vec![1, 2, 3, 4];
        input.groups[1] = vec![1, 2, 3, 4];
        assert!(input.command(Command::Team(Team::Select, 1), &st).is_none());
        assert_eq!(input.selected, vec![3]);
        assert_eq!(input.groups[1], vec![3]);
        assert!(input.command(Command::StopObject, &st).is_some(), "prior hotkeys still work");
    }

    #[test]
    fn key_t_selects_controllable_same_type() {
        let mut input = Input {
            selected: vec![1],
            ..Default::default()
        };
        let mut sortie = with_type(unit(5, SIDE_PLAYER, KIND_INFANTRY, 4, 0), "E1");
        sortie.sortie = true;
        let st = state_with_catalog_cargo(
            vec![
                with_type(unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0), "e1"),
                with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 1, 0), "E1"),
                with_type(unit(3, SIDE_PLAYER, KIND_VEHICLE, 2, 0), "HTNK"),
                with_type(unit(4, SIDE_ENEMY, KIND_INFANTRY, 3, 0), "E1"),
                sortie,
                with_type(unit(6, SIDE_PLAYER, KIND_INFANTRY, 5, 0), "E1"),
            ],
            Vec::new(),
            Some(vec![CargoDto {
                carrier: 3,
                passengers: vec![6],
                used: 1,
            }]),
        );
        let BattleResponse::State{units,cargo,..}=&st else{unreachable!()};
        let eligible=crate::game::selection::eligible(units,cargo.as_deref()).map(|u|u.id).collect::<Vec<_>>();
        assert_eq!(eligible,[1,2,3]);
        input.extend_by_type(units,&eligible);
        assert_eq!(input.selected,[1,2]);
        input.selected.clear();
        input.extend_by_type(units,&eligible);
        assert!(input.selected.is_empty());
    }

    #[test]
    fn marquee_uses_inclusive_anchors_in_both_directions() {
        let mut input = Input::default();
        let st = state(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
                            unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0)]);
        let poses = [pose(1, 390, 345), pose(2, 390, 355)];
        for (a,b) in [(345,355), (355,345)] {
            input.down(390, a);
            input.up(390, b, false, false, &st, &poses, None);
            assert_eq!(input.selected, [1,2]);
        }
        input.down(380, 320);
        input.up(390, 345, false, false, &st, &poses, None);
        assert_eq!(input.selected, [1]);
    }

    #[test]
    fn sparse_far_and_large_map_click_uses_sorted_poses() {
        // Dead id omitted from poses; living ids sparse and ascending.
        let mut far = unit(9000, SIDE_PLAYER, KIND_INFANTRY, 0, 0);
        far.hp = 0;
        let mut units = Vec::new();
        for id in 1u32..=64 {
            units.push(unit(id, SIDE_PLAYER, KIND_INFANTRY, 0, 0));
        }
        units.push(far);
        units.push(unit(9001, SIDE_PLAYER, KIND_INFANTRY, 0, 0));
        units.push(unit(9002, SIDE_PLAYER, KIND_BASE, 0, 0));

        let mut poses = Vec::new();
        for id in 1u32..=64 {
            // Spread across a huge map; only #37 sits under the cursor.
            let x = if id == 37 {
                100
            } else {
                50_000 + id as i32 * 40
            };
            let y = if id == 37 {
                200
            } else {
                50_000 + id as i32 * 40
            };
            poses.push(pose(id, x, y));
        }
        poses.push(pose(9001, 60_000, 60_000));
        poses.push(pose(9002, 390, 480));

        let st = state_with_catalog(units, vec![card("GACNST", 4, 4)]);
        let mut input = Input::default();
        input.down(100, 200);
        let _ = input.up(100, 200, false, false, &st, &poses, None);
        assert_eq!(
            input.selected,
            vec![37],
            "binary pose lookup still picks the near GI among sparse far units"
        );

        // Far click must miss without overflowing i32 on dx*dx.
        input.selected.clear();
        input.down(0, 0);
        let _ = input.up(0, 0, false, false, &st, &poses, None);
        assert!(
            input.selected.is_empty(),
            "far feet cannot overflow the pick score"
        );

        // Pan to the sparse far GI. The selection band uses viewport
        // coordinates and is clipped to the battlefield during capture.
        input.selected.clear();
        for pose in &mut poses {
            pose.x -= 60_000 - 556;
            pose.y -= 60_000 - 480;
        }
        input.down(546, 450);
        input.motion(566, 485);
        let _ = input.up(566, 485, false, false, &st, &poses, None);
        assert_eq!(input.selected, vec![9001], "sparse far infantry box-select");
    }

    fn skirmish_setup_with_side4(ally_seat1: bool) -> crate::config::Setup {
        let mut setup = crate::config::Setup::default();
        // Row 2 → side 4 independent hostile.
        setup.rows[2].cpu = 1;
        setup.rows[2].team = 0;
        if ally_seat1 {
            setup.rows[0].team = 1;
            setup.rows[1].team = 1;
        }
        setup
    }

    #[test]
    fn skirmish_side4_hostile_ally_blocks_and_legacy_unchanged() {
        let units = vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
            unit(4, 4, KIND_INFANTRY, 2, 0),
        ];
        let poses = vec![pose(1, 100, 100), pose(2, 200, 200), pose(4, 300, 300)];
        let st = state(units);

        // Legacy (no set_skirmish): side 1 attackable, side 4 is not.
        let mut legacy = Input {
            selected: vec![1],
            ..Default::default()
        };
        legacy.down(200, 200);
        let r = legacy.up(200, 200, false, false, &st, &poses, None);
        assert!(matches!(
            r,
            Some(Request::Attack {
                ids,
                target: 2
            }) if ids == vec![1]
        ));
        legacy.selected = vec![1];
        legacy.down(300, 300);
        let r = legacy.up(300, 300, false, false, &st, &poses, Some((9, 9)));
        assert!(
            matches!(
                r,
                Some(Request::Move {
                    ids,
                    x: 9,
                    y: 9
                }) if ids == vec![1]
            ),
            "legacy must not treat side 4 as hostile"
        );

        // Configured: side 4 is a legal attack target.
        let mut input = Input::default();
        input.set_skirmish(&skirmish_setup_with_side4(false));
        input.selected = vec![1];
        input.down(300, 300);
        let r = input.up(300, 300, false, false, &st, &poses, None);
        assert!(matches!(
            r,
            Some(Request::Attack {
                ids,
                target: 4
            }) if ids == vec![1]
        ));

        // Same-team seat 1 is not selectable and does not issue attack/move.
        let mut allied = Input::default();
        allied.set_skirmish(&skirmish_setup_with_side4(true));
        allied.down(200, 200);
        let r = allied.up(200, 200, false, false, &st, &poses, None);
        assert!(r.is_none());
        assert!(
            allied.selected.is_empty(),
            "allied seat must not be commanded/selected"
        );
        allied.selected = vec![1];
        allied.down(200, 200);
        let r = allied.up(200, 200, false, false, &st, &poses, Some((5, 5)));
        assert!(r.is_none(), "ally body must not penetrate to move/attack");
        assert_eq!(allied.selected, vec![1]);
        // Hostile side 4 still works while seat 1 is allied.
        allied.down(300, 300);
        let r = allied.up(300, 300, false, false, &st, &poses, None);
        assert!(matches!(
            r,
            Some(Request::Attack {
                ids,
                target: 4
            }) if ids == vec![1]
        ));
    }

    /// Start a skirmish with an explicit multi-cell foundation (not in type table).
    fn session_with_custom_pad(w: i32, h: i32) -> (BattleSession, BattleResponse) {
        let body = serde_json::json!({
            "op": "start",
            "profileId": "ra2",
            "width": 12,
            "height": 10,
            "blocked": [],
            "rules": {
                "BuildingTypes": [["0", "CUSTPAD"]],
                "VehicleTypes": [["0", "HTK"]],
                "CUSTPAD": [
                    ["Strength", "800"],
                    ["Sight", "4"],
                    ["Foundation", "1x1"]
                ],
                "HTK": [
                    ["Strength", "300"],
                    ["Speed", "6"],
                    ["Sight", "6"]
                ]
            },
            "types": { "1": "CUSTPAD", "2": "HTK" },
            "foundations": { "1": [w, h] },
            "units": [
                {"id": 1, "side": 0, "kind": 2, "x": 3, "y": 3, "hp": 800},
                {"id": 2, "side": 1, "kind": 1, "x": 10, "y": 8, "hp": 240}
            ]
        });
        let mut session = BattleSession::new();
        let started = session.handle(&serde_json::to_vec(&body).unwrap());
        assert!(
            matches!(started, BattleResponse::State { .. }),
            "expected state, got {started:?}"
        );
        assert_eq!(session.structure_size(1), Some((w, h)));
        (session, started)
    }

    #[test]
    fn structure_size_beats_catalog_one_by_one_for_pick_and_box() {
        // Unknown type → catalog/type table would be 1×1; session pad is 3×2.
        let (session, st) = session_with_custom_pad(3, 2);
        let BattleResponse::State { units, .. } = &st else {
            panic!("state");
        };
        let mut dto = units.iter().find(|u| u.id == 1).expect("pad").clone();
        dto.type_id = Some("CUSTPAD".into());
        let st = state_with_catalog(vec![dto.clone()], vec![card("CUSTPAD", 1, 1)]);
        // Foot at (390,480); deck offset needs >1×1 coverage (same as conyard cases).
        let poses = vec![pose(1, 390, 480)];
        let mut input = Input::default();

        // Catalog alone (legacy up): 1×1 misses the deck.
        input.down(441, 505);
        let _ = input.up(441, 505, false, false, &st, &poses, None);
        assert!(
            input.selected.is_empty(),
            "catalog 1×1 must miss deck without session size"
        );

        // Session structure_size(3×2) covers the deck without hardcoding the type name.
        input.selected.clear();
        input.down(441, 505);
        let _ = input.release_gated(
            441,
            505,
            false,
            false,
            &st,
            &poses,
            None,
            Some(&session),
            &|_, _| true,
        );
        assert_eq!(
            input.selected,
            vec![1],
            "session footprint must win over catalog 1×1"
        );

        // The band grazes the deck but ends beyond the last occupied cell.
        input.selected.clear();
        input.down(430, 490);
        input.motion(450, 530);
        let _ = input.up(450, 530, false, false, &st, &poses, None);
        assert!(
            input.selected.is_empty(),
            "1×1 catalog box must miss deck-only marquee"
        );
        input.down(430, 490);
        input.motion(450, 530);
        let _ = input.release_gated(
            450,
            530,
            false,
            false,
            &st,
            &poses,
            None,
            Some(&session),
            &|_, _| true,
        );
        assert!(input.selected.is_empty(), "roof overlap alone is not a band hit");

        // An empty band ending on the deck falls through to the release click.
        input.down(430, 490);
        input.motion(450, 520);
        let _ = input.release_gated(
            450, 520, false, false, &st, &poses, None, Some(&session), &|_, _| true,
        );
        assert_eq!(input.selected, [1]);
    }

    #[test]
    fn playable_feet_gate_select_box_keeps_roof_and_orders() {
        let yard = with_type(unit(1, SIDE_PLAYER, KIND_BASE, 10, 10), "GACNST");
        let poses = vec![pose(1, 390, 480)];
        let st = state(vec![yard]);
        let allow = |x: i32, y: i32| (x, y) == (10, 10);
        let deny = |_: i32, _: i32| false;

        // Out-of-playable feet: click on roof must not select.
        let mut input = Input::default();
        input.down(441, 505);
        let _ = input.release_gated(441, 505, false, false, &st, &poses, None, None, &deny);
        assert!(
            input.selected.is_empty(),
            "unplayable feet block select even on roof"
        );

        // In-playable feet: roof still selectable (gate is feet, not click cell).
        input.down(441, 505);
        let _ = input.release_gated(441, 505, false, false, &st, &poses, None, None, &allow);
        assert_eq!(
            input.selected,
            vec![1],
            "playable foundation keeps roof pick"
        );

        // Box-select skips unplayable feet.
        input.selected.clear();
        input.down(350, 450);
        input.motion(500, 550);
        let _ = input.release_gated(500, 550, false, false, &st, &poses, None, None, &deny);
        assert!(
            input.selected.is_empty(),
            "box must not take unplayable building"
        );

        // Capture of an in-playable neutral site stays legal.
        let cap_st = state(vec![
            with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 5, 5), "ENGINEER"),
            with_type(unit(8, SIDE_NEUTRAL, KIND_BASE, 15, 15), "CUSTSITE"),
        ]);
        let cap_poses = vec![pose(2, 100, 100), pose(8, 500, 500)];
        let cap_ok = |x: i32, y: i32| matches!((x, y), (5, 5) | (15, 15));
        let mut cap = Input {
            selected: vec![2],
            ..Default::default()
        };
        cap.down(500, 500);
        let r = cap.release_gated(
            500, 500, false, false, &cap_st, &cap_poses, None, None, &cap_ok,
        );
        assert!(matches!(r, Some(Request::Capture { id: 2, target: 8 })));

        // Attack of an in-playable enemy building stays legal.
        let atk_st = state(vec![
            with_type(unit(2, SIDE_PLAYER, KIND_INFANTRY, 5, 5), "E1"),
            with_type(unit(9, SIDE_ENEMY, KIND_BASE, 20, 20), "NACNST"),
        ]);
        let atk_poses = vec![pose(2, 100, 100), pose(9, 500, 500)];
        let atk_ok = |x: i32, y: i32| matches!((x, y), (5, 5) | (20, 20));
        let mut atk = Input {
            selected: vec![2],
            ..Default::default()
        };
        atk.down(500, 500);
        let r = atk.release_gated(
            500, 500, false, false, &atk_st, &atk_poses, None, None, &atk_ok,
        );
        assert!(matches!(
            r,
            Some(Request::Attack {
                ids,
                target: 9
            }) if ids == vec![2]
        ));
    }

    fn session_with_neutral_shelter() -> (BattleSession, BattleResponse) {
        neutral_shelter_with_health(400)
    }

    fn neutral_shelter_with_health(hp: i32) -> (BattleSession, BattleResponse) {
        let body = serde_json::json!({
            "op": "start",
            "profileId": "ra2",
            "width": 16,
            "height": 12,
            "blocked": [],
            "credits": 10000,
            "rules": {
                "InfantryTypes": [["0", "GI"], ["1", "ENG"]],
                "VehicleTypes": [["0", "HTK"]],
                "BuildingTypes": [["0", "CIVH"], ["1", "GACNST"]],
                "GI": [
                    ["Strength", "125"],
                    ["Speed", "4"],
                    ["Sight", "5"],
                    ["Occupier", "yes"],
                    ["Primary", "M1Carbine"]
                ],
                "ENG": [
                    ["Strength", "100"],
                    ["Speed", "4"],
                    ["Sight", "5"],
                    ["Engineer", "yes"],
                    ["Primary", "none"]
                ],
                "HTK": [
                    ["Strength", "300"],
                    ["Speed", "6"],
                    ["Sight", "6"],
                    ["Primary", "105mm"]
                ],
                "CIVH": [
                    ["Strength", "400"],
                    ["Sight", "4"],
                    ["CanBeOccupied", "yes"],
                    ["MaxNumberOccupants", "5"],
                    ["TechLevel", "-1"]
                ],
                "GACNST": [
                    ["Strength", "1000"],
                    ["Sight", "4"],
                    ["Primary", "none"]
                ],
                "M1Carbine": [
                    ["Damage", "25"],
                    ["Range", "5"],
                    ["ROF", "20"],
                    ["Warhead", "SA"]
                ],
                "105mm": [
                    ["Damage", "40"],
                    ["Range", "4"],
                    ["ROF", "40"],
                    ["Warhead", "AP"]
                ],
                "SA": [["Verses", "100%,100%,100%,50%,25%,100%,100%,100%,100%,100%,100%"]],
                "AP": [["Verses", "20%,20%,20%,80%,100%,100%,10%,100%,50%,100%,100%"]]
            },
            "types": { "1": "GI", "2": "HTK", "3": "CIVH", "4": "ENG", "9": "GACNST" },
            "foundations": { "3": [1, 1] },
            "units": [
                {"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100},
                {"id": 2, "side": 1, "kind": 1, "x": 10, "y": 8, "hp": 240},
                {"id": 3, "side": 3, "kind": 2, "x": 4, "y": 2, "hp": hp},
                {"id": 4, "side": 0, "kind": 0, "x": 1, "y": 1, "hp": 100},
                {"id": 9, "side": 1, "kind": 2, "x": 12, "y": 7, "hp": 1000}
            ]
        });
        let mut session = BattleSession::new();
        let started = session.handle(&serde_json::to_vec(&body).unwrap());
        assert!(
            matches!(started, BattleResponse::State { .. }),
            "expected state, got {started:?}"
        );
        (session, started)
    }

    #[test]
    fn group_click_does_not_require_every_member_to_occupy() {
        let (mut session, state) = neutral_shelter_with_health(rera21_match::battle::default_map_hp(KIND_BASE, 256));
        let BattleResponse::State { units, .. } = &state else { unreachable!() };
        let shelter = units.iter().find(|u| u.id == 3).unwrap();
        let mut input = Input { selected: vec![4], ..Input::default() };
        assert_eq!(shelter.max_hp, Some(shelter.hp));
        assert_eq!(input.target_action(shelter, &session, None).icon(), crate::cursor::Icon::Repair(false));
        input.selected.push(1);
        assert_eq!(input.target_action(shelter, &session, None).icon(), crate::cursor::Icon::Enter);
        assert!(matches!(
            session.dispatch(Request::GroupTarget { ids: vec![4, 1], target: 3 }),
            BattleResponse::State { .. }
        ));
        assert!(matches!(session.player_order_target(1), Some(rera21_match::battle::OrderTarget::Approach { target: 3 })));
        assert_eq!(session.player_order_target(4), None);
        assert!(session.group_pointer(&[1, 2], 3).is_none(), "reject foreign members");
        assert!(session.group_pointer(&[1, 2], 0).is_none());
    }

    #[test]
    fn damaged_shelter_gets_both_the_repair_and_occupy_orders() {
        use rera21_match::battle::{MemberAction, OrderTarget};
        let (mut session, _) = session_with_neutral_shelter();
        assert_eq!(session.group_pointer(&[4], 3), Some(MemberAction::Repair));
        assert_eq!(session.group_pointer(&[1], 3), Some(MemberAction::Occupy));
        assert!(matches!(
            session.dispatch(Request::GroupTarget { ids: vec![1, 4], target: 3 }),
            BattleResponse::State { .. }
        ));
        for id in [1, 4] {
            assert_eq!(session.player_order_target(id), Some(OrderTarget::Approach { target: 3 }));
        }
    }

    #[test]
    fn inspection_is_visible_only_and_never_commandable() {
        let (session, _) = session_with_neutral_shelter();
        for side in [SIDE_PLAYER, SIDE_ENEMY, SIDE_NEUTRAL] {
            for kind in [KIND_INFANTRY, KIND_VEHICLE, KIND_BASE] {
                let mut input = Input::default();
                let t = unit(3, side, kind, 4, 2);
                let st = state(vec![t.clone()]);
                let pos = [pose(3, 100, 100)];
                assert_eq!(input.target_action(&t, &session, None).icon(), crate::cursor::Icon::Select);
                input.down(100, 100);
                assert!(input.release_gated(100, 100, false, false, &st, &pos, None,
                    Some(&session), &|_, _| true).is_none());
                if side == SIDE_PLAYER {
                    assert_eq!(input.selected, [3]);
                    assert_eq!(input.inspected, None);
                } else {
                    assert!(input.selected.is_empty());
                    assert_eq!(input.inspected, Some(3));
                    for key in [Command::StopObject, Command::GuardObject, Command::DeployObject, Command::Team(Team::Create,1)] {
                        assert!(input.command(key, &st).is_none());
                    }
                    assert!(input.groups.iter().all(Vec::is_empty));
                    input.sync_live_selection(&[], None);
                    assert_eq!(input.inspected, None);
                }
                input.cancel();
                assert!(input.selected.is_empty() && input.inspected.is_none());
            }
        }
    }

    #[test]
    fn mirage_or_empty_ground_preserves_inspection_until_a_new_selection() {
        let (session, _) = session_with_neutral_shelter();
        let mut input = Input { inspected: Some(3), ..Default::default() };
        let st = state(vec![
            unit(1, SIDE_PLAYER, KIND_VEHICLE, 1, 2),
            unit(3, SIDE_ENEMY, KIND_VEHICLE, 4, 2),
        ]);
        let pos = [pose(1, 100, 100), pose(3, 300, 100)];
        for (x, y, expected) in [(200, 100, Some(3)), (100, 100, None)] {
            input.down(x, y);
            assert!(input.release_gated(
                x, y, false, false, &st, &pos, Some((2, 2)),
                Some(&session), &|_, _| true,
            ).is_none());
            assert_eq!(input.inspected, expected);
        }
        assert_eq!(input.selected, [1]);
    }

    #[test]
    fn mixed_move_near_selected_vehicle_does_not_attempt_boarding() {
        let mut input = Input {
            selected: vec![1, 2],
            ..Default::default()
        };
        let st = state(vec![
            unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
            unit(2, SIDE_PLAYER, KIND_VEHICLE, 1, 0),
        ]);
        let poses = [pose(1, 220, 200), pose(2, 300, 200)];
        input.down(300, 200);
        let order = input.up(300, 200, false, false, &st, &poses, Some((1, 0)));
        assert!(matches!(order, Some(Request::Move { ids, x: 1, y: 0 }) if ids == [1, 2]));
        assert_eq!(input.selected, [1, 2]);
    }

    #[test]
    fn boarding_click_uses_live_capacity_and_pending_seats() {
        let start = serde_json::json!({
            "op":"start", "profileId":"ra2", "width":16, "height":12, "blocked":[],
            "credits":10000,
            "rules":{
                "InfantryTypes":[["0","GI"]],
                "VehicleTypes":[["0","TRUCK"],["1","TANK"]],
                "GI":[["Strength","125"],["Speed","4"],["Size","1"]],
                "TRUCK":[["Strength","300"],["Speed","6"],["Passengers","1"]],
                "TANK":[["Strength","300"],["Speed","6"]]
            },
            "types":{"1":"GI","2":"TRUCK","3":"TANK","4":"GI","5":"TANK"},
            "units":[
                {"id":1,"side":0,"kind":0,"x":2,"y":2,"hp":100},
                {"id":2,"side":0,"kind":1,"x":6,"y":2,"hp":200},
                {"id":3,"side":0,"kind":1,"x":4,"y":1,"hp":200},
                {"id":4,"side":0,"kind":0,"x":1,"y":1,"hp":100},
                {"id":5,"side":1,"kind":1,"x":12,"y":8,"hp":200}
            ]
        });
        let mut session = BattleSession::new();
        let st = session.handle(&serde_json::to_vec(&start).unwrap());
        assert!(matches!(st, BattleResponse::State { .. }), "{st:?}");
        assert!(session.contextual_order(&[1], 3).is_none());
        assert!(session.contextual_order(&[1, 2], 2).is_none());
        let mut input = Input {
            selected: vec![1, 4],
            ..Default::default()
        };
        let poses = [pose(1, 200, 200), pose(2, 450, 200), pose(3, 350, 100),
                     pose(4, 100, 100), pose(5, 750, 500)];
        input.down(450, 200);
        let order = input.release_gated(
            450, 200, false, false, &st, &poses, Some((6, 2)), Some(&session), &|_, _| true,
        ).unwrap();
        assert!(matches!(&order, Request::Board { ids, target: 2 } if ids == &[1]));
        assert!(matches!(session.dispatch(order), BattleResponse::State { .. }));
        assert!(session.contextual_order(&[4], 2).is_none());
        let BattleResponse::State { units, .. } = &st else { panic!("state") };
        let host = units.iter().find(|u| u.id == 2).unwrap();
        assert!(session.contextual_order(&[1, 4], 2).is_none());
        assert!(session.boarding_approach(&[1], 2));
        assert!(!session.boarding_approach(&[4], 2));
        assert!(!session.boarding_approach(&[1], 3));
        assert_eq!(input.target_action(host, &session, None).icon(), crate::cursor::Icon::Enter);
        input.down(450, 200);
        assert!(input.release_gated(
            450, 200, false, false, &st, &poses, Some((6, 2)), Some(&session), &|_, _| true,
        ).is_none());
        assert_eq!(input.selected, [1, 4]);
        assert_eq!(session.player_order_target(1),
            Some(rera21_match::battle::OrderTarget::Approach { target: 2 }));
        input.selected = vec![4];
        assert_eq!(input.target_action(host, &session, None).icon(), crate::cursor::Icon::NoEnter);
        input.down(450, 200);
        assert!(input.release_gated(
            450, 200, false, false, &st, &poses, Some((6, 2)), Some(&session), &|_, _| true,
        ).is_none());
        assert_eq!(input.selected, [4]);
        session.dispatch(Request::Stop { ids: vec![1] });
        assert!(!session.boarding_approach(&[1], 2));
        assert_eq!(session.player_order_target(1), None);
        assert_eq!(input.target_action(host, &session, None).icon(), crate::cursor::Icon::Enter);

        let mut allied = start;
        allied["campaign"] = serde_json::json!(true);
        allied["units"][1]["side"] = serde_json::json!(2);
        let mut session = BattleSession::new();
        let state = session.handle(&serde_json::to_vec(&allied).unwrap());
        input.down(450, 200);
        let command = input.release_gated(
            450, 200, false, false, &state, &poses, Some((6, 2)), Some(&session), &|_, _| true,
        ).unwrap();
        assert!(matches!(&command, Request::Board { ids, target: 2 } if ids == &[4]));
        assert!(matches!(session.dispatch(command), BattleResponse::State { .. }));
        assert!(session.boarding_approach(&[4], 2));
    }

    #[test]
    fn occupied_cell_keeps_approach_and_harvesting_keeps_its_own_command() {
        use crate::cursor::Icon;
        let approach = PointerOverride::Approach(2, 3);
        assert_eq!(approach.icon(), Icon::Blocked);
        assert!(
            matches!(approach.request(&[9]), Some(Request::Move { ids, x: 2, y: 3 }) if ids == [9])
        );
        assert!(PointerOverride::Blocked.request(&[9]).is_none());
        let gather = PointerOverride::Gather(4, 5);
        assert_eq!(gather.icon(), Icon::Gather);
        assert!(
            matches!(gather.request(&[7]), Some(Request::Gather { ids, x: 4, y: 5 }) if ids == [7])
        );
    }

    #[test]
    fn demolition_feedback_keeps_the_forced_object_command() {
        let click = PointerOverride::Fire(7, crate::cursor::Icon::Demolish);
        assert_eq!(click.icon(), crate::cursor::Icon::Demolish);
        assert!(matches!(click.request(&[2]), Some(Request::ForceAttack { ids, target: 7 }) if ids == [2]));
    }

    #[test]
    fn modifier_feedback_and_release_share_the_live_target() {
        let (mut session, state) = session_with_neutral_shelter();
        let BattleResponse::State { units, .. } = &state else { panic!("state") };
        let mut input = Input { selected: vec![1], ..Default::default() };
        let poses = [pose(1, 100, 100), pose(4, 200, 200)];
        let friend = units.iter().find(|u| u.id == 4).unwrap();
        input.set_modifiers(false, true, false);
        let fire = input.pointer_override(Some(friend), &session, units, Some((1,1))).unwrap();
        assert_eq!(fire.icon(), crate::cursor::Icon::AttackInRange);
        input.down(200, 200);
        let order = input.release_gated(
            200, 200, false, true, &state, &poses, Some((1,1)), Some(&session), &|_, _| true,
        ).unwrap();
        assert!(matches!(&order, Request::ForceAttack { ids, target:4 } if ids == &[1]));
        assert!(matches!(session.dispatch(order), BattleResponse::State { .. }));
        assert_eq!(session.player_order_target(1), Some(rera21_match::battle::OrderTarget::Attack { target: 4 }));
        input.down(30, 30);
        let order = input.release_gated(
            30, 30, false, true, &state, &poses, Some((3,2)), Some(&session), &|_, _| true,
        ).unwrap();
        assert!(matches!(&order, Request::AttackGround { ids, x:3, y:2 } if ids == &[1]));
        assert!(matches!(session.dispatch(order), BattleResponse::State { .. }));
        assert_eq!(session.player_order_target(1), Some(rera21_match::battle::OrderTarget::AttackGround { x:3, y:2 }));
        input.set_modifiers(false, false, true);
        assert_eq!(input.pointer_override(Some(friend), &session, units, Some((1,1))), Some(PointerOverride::Blocked));
        assert_eq!(input.pointer_override(None, &session, units, Some((3,2))), Some(PointerOverride::Move(3,2)));
        input.down(200, 200);
        assert!(input.release_gated(
            200, 200, false, false, &state, &poses, Some((1,1)), Some(&session), &|_, _| true,
        ).is_none());
        assert_eq!(input.selected, [1]);
    }

    #[test]
    fn ctrl_shift_tracks_hostiles_and_keeps_area_orders_for_terrain() {
        let (session, state) = session_with_neutral_shelter();
        let BattleResponse::State { units, .. } = &state else { panic!("state") };
        let mut input = Input { selected: vec![1], ..Default::default() };
        let poses = [pose(1, 100, 100), pose(2, 400, 400), pose(9, 700, 500)];
        for (id, x, y) in [(2, 400, 400), (9, 700, 500)] {
            let target = units.iter().find(|u| u.id == id).unwrap();
            assert_eq!(input.target_action(target, &session, None).icon(), crate::cursor::Icon::Attack);
            input.down(x, y);
            let order = input.release_gated(
                x, y, true, true, &state, &poses, Some((5, 6)), Some(&session), &|_, _| true,
            );
            assert!(matches!(order, Some(Request::Attack { ids, target }) if ids == [1] && target == id));
        }
        input.down(10, 10);
        let order = input.release_gated(
            10, 10, true, true, &state, &poses, Some((5, 6)), Some(&session), &|_, _| true,
        );
        assert!(matches!(order, Some(Request::AttackMove { ids, x: 5, y: 6 }) if ids == [1]));
        assert_eq!(input.selected, [1]);
    }

    #[test]
    fn garrison_issues_after_board_before_engineer_keeps_attack() {
        let (session, st) = session_with_neutral_shelter();
        let BattleResponse::State { units, .. } = &st else {
            panic!("state");
        };
        // Map DTO poses: GI at (100,100), shelter at (500,500), eng at (150,150), enemy yard far.
        let mut gi = units.iter().find(|u| u.id == 1).expect("gi").clone();
        gi.type_id = Some("GI".into());
        let mut shelter = units.iter().find(|u| u.id == 3).expect("civh").clone();
        shelter.type_id = Some("CIVH".into());
        let mut eng = units.iter().find(|u| u.id == 4).expect("eng").clone();
        eng.type_id = Some("ENG".into());
        let enemy = units.iter().find(|u| u.id == 9).unwrap().clone();
        let dto = vec![gi, shelter.clone(), eng, enemy];
        let poses = vec![
            pose(1, 100, 100),
            pose(3, 500, 500),
            pose(4, 150, 150),
            pose(9, 700, 500),
        ];
        let st = state(dto);
        let feet = |_: i32, _: i32| true;

        assert!(session.can_garrison(&[1], 3));

        // Occupier + neutral shelter → Garrison (session admission).
        let mut input = Input {
            selected: vec![1],
            ..Default::default()
        };
        input.down(500, 500);
        let r = input.release_gated(
            500,
            500,
            false,
            false,
            &st,
            &poses,
            None,
            Some(&session),
            &feet,
        );
        assert!(matches!(
            r,
            Some(Request::Garrison {
                ids,
                target: 3
            }) if ids == vec![1]
        ));

        // Without session, same click must not invent Garrison.
        let mut bare = Input {
            selected: vec![1],
            ..Default::default()
        };
        bare.down(500, 500);
        let r = bare.release_gated(
            500,
            500,
            false,
            false,
            &st,
            &poses,
            Some((6, 6)),
            None,
            &feet,
        );
        assert!(
            !matches!(r, Some(Request::Garrison { .. })),
            "no session → no Garrison, got {r:?}"
        );

        // GI + hostile building keeps Attack ahead of any garrison path.
        let mut atk = Input {
            selected: vec![1],
            ..Default::default()
        };
        atk.down(700, 500);
        let r = atk.release_gated(
            700,
            500,
            false,
            false,
            &st,
            &poses,
            None,
            Some(&session),
            &feet,
        );
        assert!(matches!(
            r,
            Some(Request::Attack {
                ids,
                target: 9
            }) if ids == vec![1]
        ));
    }
}
