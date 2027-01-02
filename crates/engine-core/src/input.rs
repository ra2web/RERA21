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
use rera21_match::battle::{
    BattleResponse, BattleSession, Card, CargoDto, FixedFire, Request, UnitDto,
};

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
/// Raw owner tables include the reserved campaign and neutral sides.
use rera21_profiles::seats::SIDE_SLOTS as SKIRMISH_SIDE_SLOTS;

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
    ChronoTarget {
        key: String,
        source: [i32; 2],
        tick: u32,
    },
    AttackMove,
}

/// Once-per-match player-relative seat table (hostile / allied by raw side).
#[derive(Clone, Debug)]
struct SkirmishTable {
    hostile: [bool; SKIRMISH_SIDE_SLOTS],
    allied: [bool; SKIRMISH_SIDE_SLOTS],
}

#[derive(Clone, Debug)]
struct FieldPress {
    origin: (i32, i32),
    icon: crate::cursor::Icon,
    dragging: bool,
    selection_only: bool,
}

impl FieldPress {
    fn is_drag(&self, x: i32, y: i32, field: crate::game::Field) -> bool {
        let (dx, dy) = field.distance(self.origin, (x, y));
        self.dragging
            || dx >= DRAG_PX as u32
            || dy >= DRAG_PX as u32
            || dx * dx + dy * dy >= (DRAG_PX * DRAG_PX) as u32
    }
}

/// A single decision used for both pointer art and a normal click.
/// Batch requests are materialized only on release where possible.
pub(crate) enum TargetAction {
    Command(Request),
    Group(crate::cursor::Icon),
    Attack(crate::cursor::Icon),
    Rescue,
    Garrison,
    Boarding,
    Select(crate::cursor::Icon),
    Inspect(crate::cursor::Icon),
    Blocked(crate::cursor::Icon),
    Ground,
    /// The object offers nothing itself. The click only brings the selection to it.
    Beside,
}

impl TargetAction {
    fn attack_icon(session: &BattleSession, ids: &[u32], target: u32) -> crate::cursor::Icon {
        use crate::cursor::Icon;
        use rera21_match::battle::MemberAction;
        match session.attack_pointer(ids, target) {
            Some(MemberAction::Sabotage) => Icon::Demolish,
            Some(MemberAction::Plant) => Icon::Dynamite,
            Some(MemberAction::Airstrike) => Icon::Airstrike,
            _ => Icon::Attack,
        }
    }

    pub(crate) fn icon(&self) -> crate::cursor::Icon {
        use crate::cursor::Icon;
        match self {
            Self::Rescue => Icon::Attack,
            Self::Command(Request::PlantCharge { .. }) => Icon::Dynamite,
            Self::Command(Request::DisarmCharge { .. }) => Icon::Disarm,
            Self::Command(Request::Demolish { .. }) => Icon::Demolish,
            Self::Command(Request::EngineerRepair { .. } | Request::RepairTarget { .. }) => {
                Icon::EngineerRepair
            }
            Self::Command(
                Request::Unload { .. } | Request::Deploy { .. } | Request::SetPrimary { .. },
            ) => Icon::Deploy,
            Self::Boarding | Self::Garrison | Self::Command(_) => Icon::Enter,
            Self::Attack(icon) | Self::Group(icon) | Self::Blocked(icon) => *icon,
            Self::Select(icon) | Self::Inspect(icon) => *icon,
            Self::Ground => Icon::Move,
            Self::Beside => Icon::Blocked,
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
    Inspect(u32),
    Ground(i32, i32, bool),
    Terrain(i32, i32, bool),
    Move(i32, i32),
    Approach(i32, i32),
    Gather(i32, i32),
    Advance(i32, i32),
    Guard(i32, i32),
    Escort(u32),
    NoEnter,
    NoAction,
    Reticle,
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
            Self::Guard(..) | Self::Escort(_) => Icon::Guard,
            Self::NoEnter => Icon::NoEnter,
            Self::Inspect(_) | Self::NoAction => Icon::Arrow,
            Self::Reticle => Icon::AttackInRange,
            Self::Approach(..) | Self::Blocked => Icon::Blocked,
            Self::Gather(..) => Icon::Gather,
        }
    }

    fn request(self, selected: &[u32]) -> Option<Request> {
        if matches!(
            self,
            Self::Blocked | Self::NoEnter | Self::Inspect(_) | Self::NoAction | Self::Reticle
        ) {
            return None;
        }
        let ids = selected.to_vec();
        Some(match self {
            Self::Fire(target, _) => Request::ForceAttack { ids, target },
            Self::Ground(x, y, _) => Request::AttackGround { ids, x, y },
            Self::Terrain(x, y, _) => Request::AttackTerrain {
                ids,
                x,
                y,
                force: true,
            },
            Self::Advance(x, y) => Request::AttackMove { ids, x, y },
            Self::Guard(x, y) => Request::GuardArea { ids, x, y },
            Self::Escort(target) => Request::Escort { ids, target },
            Self::Move(x, y) | Self::Approach(x, y) => Request::Move { ids, x, y },
            Self::Gather(x, y) => Request::Gather { ids, x, y },
            Self::Blocked | Self::NoEnter | Self::Inspect(_) | Self::NoAction | Self::Reticle => {
                return None;
            }
        })
    }
}

/// Pointer / selection state consumed by scene and HUD.
#[derive(Clone, Default, Debug)]
pub struct Input {
    pub(crate) field: crate::game::Field,
    pub selected: Vec<u32>,
    /// Empty between queries; only capacity survives a change of snapshot.
    passenger_scratch: Vec<u32>,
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
    /// First new member encountered by the most recent pointer release,
    /// before any command leader is moved to the front.
    pub(crate) selection_speaker: Option<u32>,
    /// Last sole-selected id for MCV double-select deploy.
    last_select: Option<u32>,
    /// Skirmish friend/foe by side; `None` keeps legacy enemy=1.
    skirmish: Option<SkirmishTable>,
}

impl Input {
    /// Record per-side friend/foe once at skirmish start from seat rows.
    ///
    /// Active seats: human and AI rows. Same non-zero
    /// team as the player is allied (not selectable / not ordered through);
    /// other combatants are hostile. Absent call keeps legacy enemy side 1.
    pub fn set_skirmish(&mut self, setup: &crate::config::Setup) {
        let mut present = [false; SKIRMISH_SIDE_SLOTS];
        let mut team = [0u8; SKIRMISH_SIDE_SLOTS];
        for (row, seat) in setup.rows.iter().enumerate() {
            if !setup.occupied(row) {
                continue;
            }
            let side = crate::config::Setup::side_for_row(row) as usize;
            if side >= SKIRMISH_SIDE_SLOTS {
                continue;
            }
            present[side] = true;
            team[side] = seat.team;
        }
        let player_team = team[SIDE_PLAYER as usize];
        let mut table = SkirmishTable {
            hostile: [false; SKIRMISH_SIDE_SLOTS],
            allied: [false; SKIRMISH_SIDE_SLOTS],
        };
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
            selection_only: false,
        });
        self.drag = None;
    }

    /// A dedicated box-select gesture must never become an order on empty terrain.
    pub(crate) fn commit_marquee(&mut self) {
        if let Some(press) = &mut self.press {
            press.dragging = true;
            press.selection_only = true;
        }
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
        press.dragging = press.is_drag(x, y, self.field);
        let (end_x, end_y) = self.field.clip((x, y));
        self.drag = press
            .dragging
            .then_some((press.origin.0, press.origin.1, end_x, end_y));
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

    /// A scripted lock in Yuri disarms sidebar tools without deselecting units
    /// or cancelling the underlying production queue.
    pub(crate) fn end_sidebar_targeting(&mut self) {
        if matches!(
            self.mode,
            Mode::Repair
                | Mode::Sell
                | Mode::Place(_)
                | Mode::Support(_)
                | Mode::ChronoTarget { .. }
        ) {
            self.mode = Mode::Normal;
        }
    }

    /// Battlefield left release with live structure footprints.
    ///
    /// Living kind-2 hits prefer [`BattleSession::structure_size`]; unknown sizes
    /// keep the catalog / type-table path. What the player can see outside the
    /// play area can be picked as well, such as an airship above its border.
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
            sprite_hit,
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
        self.finish(
            x,
            y,
            shift,
            ctrl,
            state,
            poses,
            cell.map(|xy| SurfaceCell { xy, lift: 0 }),
            None,
            None,
        )
    }

    /// Test helper: optional session size, no Terrain load.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn release_with(
        &mut self,
        x: i32,
        y: i32,
        shift: bool,
        ctrl: bool,
        state: &BattleResponse,
        poses: &[Pose],
        cell: Option<(i32, i32)>,
        session: Option<&BattleSession>,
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
        sprite_hit: Option<PaintedPick>,
    ) -> Option<Request> {
        self.selection_speaker = None;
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
        };

        // A captured band can finish over chrome. The clamped endpoint is
        // only a selection boundary, never a synthetic click on an edge cell.
        let end = self.field.clip((x, y));
        let drag = press.filter(|p| self.mode == Mode::Normal && p.is_drag(x, y, self.field));
        if let Some(press) = &drag
            && (self.box_select(press.origin, end, shift, &world) || shift || press.selection_only)
        {
            if !self.selected.is_empty() {
                self.inspected = None;
            }
            return None;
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
                    key: key.clone(),
                    source: *source,
                    target: [x, y],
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
                    u.side == SIDE_PLAYER
                        && u.kind == KIND_BASE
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
                return self.attack_move(pick(), cell);
            }
            Mode::Normal => {}
        }

        self.prune_selection(world.units, world.cargo);
        let target = pick();
        // The band can end on a visible hull without crossing its center.
        // A click-only vehicle consumes that release just like its anchor.
        // Building decks and empty terrain keep their normal release action.
        if drag.is_some()
            && target.is_some_and(|u| {
                u.kind == KIND_VEHICLE && world.marquee_candidate(u) == Some(false)
            })
        {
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

    fn attack_move(&self, target: Option<&UnitDto>, cell: Option<(i32, i32)>) -> Option<Request> {
        if self.selected.is_empty() {
            return None;
        }
        let ids = self.selected.clone();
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
        cell.map(|(x, y)| Request::AttackMove { ids, x, y })
    }

    /// Resolve a unit order from an on-screen radar contact. Power targeting
    /// uses the resolved cell and never changes the selection.
    pub(crate) fn unit_order_on_map(
        &mut self,
        unit: Option<u32>,
        cell: Option<(i32, i32)>,
        state: &BattleResponse,
        session: &BattleSession,
    ) -> Option<Request> {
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
        let target = unit
            .and_then(|id| units.binary_search_by_key(&id, |u| u.id).ok())
            .map(|i| &units[i]);
        match &self.mode {
            Mode::AttackMove => {
                self.prune_selection(units, cargo.as_deref());
                self.attack_move(target, cell)
            }
            Mode::Normal => {
                self.prune_selection(units, cargo.as_deref());
                if self.selected.is_empty() {
                    return None;
                }
                let world = WorldView {
                    units,
                    poses: &[],
                    cargo: cargo.as_deref(),
                    deployed: deployed.as_deref(),
                    catalog: catalog.as_slice(),
                    session: Some(session),
                };
                let PointerModifiers { shift, ctrl, .. } = self.modifiers;
                self.handle_click(target, shift, ctrl, &world, cell)
                    .filter(small_map_gives)
            }
            Mode::Place(_)
            | Mode::Support(_)
            | Mode::ChronoTarget { .. }
            | Mode::Repair
            | Mode::Sell => None,
        }
    }

    pub(crate) fn command(&mut self, cmd: Command, state: &BattleResponse) -> Option<Request> {
        let BattleResponse::State { units, cargo, .. } = state else {
            return None;
        };
        self.prune_selection(units, cargo.as_deref());
        match cmd {
            Command::Team(op, slot) => {
                let i = usize::from(slot);
                match op {
                    Team::Create => self.assign_group(i),
                    Team::Select | Team::Center | Team::Add => {
                        self.mode = Mode::Normal;
                        self.inspected = None;
                        self.recall_group(i, op == Team::Add, units);
                    }
                }
                None
            }
            Command::StopObject if !self.selected.is_empty() => Some(Request::Stop {
                ids: self.selected.clone(),
            }),
            Command::GuardObject if !self.selected.is_empty() => Some(Request::Guard {
                ids: self.selected.clone(),
            }),
            Command::ScatterObject if !self.selected.is_empty() => Some(Request::Scatter {
                ids: self.selected.clone(),
            }),
            Command::DeployObject => self.issue_deploy_or_unload(cargo.as_deref()),
            Command::AttackMove => {
                if self.selection_has_mobile(units) {
                    self.mode = Mode::AttackMove;
                }
                None
            }
            _ => None,
        }
    }

    pub(crate) fn target_action(
        &self,
        t: &UnitDto,
        session: &BattleSession,
        cargo: Option<&[CargoDto]>,
    ) -> TargetAction {
        let ids = self.selected.as_slice();
        let civilian = t.side == SIDE_NEUTRAL;
        if t.player_commands() && session.recruit_inside(t.id) {
            return TargetAction::Blocked(crate::cursor::Icon::Arrow);
        }
        if !ids.is_empty() {
            if t.kind == KIND_VEHICLE
                && !self.is_hostile(t.side)
                && session.can_sonic_rescue(ids, t.id)
            {
                return TargetAction::Rescue;
            }
            // A group click must retain every driver and engineer. A single
            // driver still needs a group action when its invitation is refused.
            let single_facility =
                ids.len() == 1 && t.kind == KIND_BASE && session.has_house_entry_rules(t.id);
            if single_facility && let Some(order) = session.contextual_order(ids, t.id) {
                return TargetAction::Command(order);
            }
            if (single_facility || ids.len() > 1)
                && (t.kind == KIND_BASE || civilian || self.is_hostile(t.side))
                && let Some(action) = session.group_pointer(ids, t.id)
            {
                use crate::cursor::Icon;
                use rera21_match::battle::MemberAction::*;
                return TargetAction::Group(match action {
                    Fire => Icon::Attack,
                    Airstrike => Icon::Airstrike,
                    NoFire | Approach => Icon::Blocked,
                    NoEnter if session.engineer_service_site(ids, t.id) => Icon::Repair(false),
                    NoEnter => Icon::NoEnter,
                    Repair => Icon::EngineerRepair,
                    Plant => Icon::Dynamite,
                    Disarm => Icon::Disarm,
                    Demolish | Sabotage => Icon::Demolish,
                    Occupy | Capture | Infiltrate | EnterFacility => Icon::Enter,
                });
            }
            if !single_facility && let Some(order) = session.contextual_order(ids, t.id) {
                return TargetAction::Command(order);
            }
            if t.kind == KIND_BASE && session.armory_refused(ids, t.id) {
                return TargetAction::Blocked(crate::cursor::Icon::NoEnter);
            }
            // A timed stance has no manual pack command. Hovering the owner
            // shows the unavailable deploy action, distinct from blocked ground.
            if ids == [t.id]
                && t.kind == KIND_INFANTRY
                && session.infantry_stance(t.id).is_some_and(|s| s.deployed)
            {
                return TargetAction::Blocked(crate::cursor::Icon::NoDeploy);
            }
            // An engineer can see the bomb attached to himself but cannot
            // issue a shot at his own body.
            if ids == [t.id]
                && session.is_player_engineer(t.id)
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
            // Map owners are no combatants, so the house treaties and the
            // weapon decide what a direct click does to their objects.
            if civilian {
                use rera21_match::battle::MemberAction;
                match session.group_pointer(ids, t.id) {
                    Some(MemberAction::Airstrike) => {
                        return TargetAction::Group(crate::cursor::Icon::Airstrike);
                    }
                    Some(MemberAction::Sabotage) => {
                        return TargetAction::Group(crate::cursor::Icon::Demolish);
                    }
                    Some(MemberAction::Fire) => {
                        return TargetAction::Group(crate::cursor::Icon::Attack);
                    }
                    Some(MemberAction::Approach | MemberAction::NoFire) => {
                        return TargetAction::Group(crate::cursor::Icon::Blocked);
                    }
                    _ => {}
                }
            }
            if ids == [t.id] {
                if t.kind == KIND_BASE
                    && let Some(promote) = session.primary_action(t.id)
                {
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
                if session.is_mobile_base(t.id) {
                    return if session.can_deploy_mcv(t.id) {
                        TargetAction::Command(Request::Deploy { id: t.id })
                    } else {
                        TargetAction::Blocked(crate::cursor::Icon::NoDeploy)
                    };
                }
                if carrier_has_cargo(cargo, t.id) {
                    return if session.can_unload_here(t.id) {
                        TargetAction::Command(Request::Unload { id: t.id })
                    } else {
                        TargetAction::Blocked(crate::cursor::Icon::NoDeploy)
                    };
                }
            }
            if self.is_hostile(t.side) && session.can_attack(ids, t.id) {
                return TargetAction::Attack(TargetAction::attack_icon(session, ids, t.id));
            }
            if self.is_hostile(t.side) {
                if session.full_control_reticle(ids, t.id) {
                    return TargetAction::Blocked(crate::cursor::Icon::AttackInRange);
                }
                match session.fixed_selection(ids) {
                    // A gun with no legal shot keeps the plain pointer,
                    // but a normal click still inspects the visible enemy.
                    Some(FixedFire::Emplacement | FixedFire::UnarmedBuilding)
                        if !session.inspectable(t.id) =>
                    {
                        return TargetAction::Blocked(crate::cursor::Icon::Arrow);
                    }
                    Some(FixedFire::Emplacement) => {
                        return TargetAction::Inspect(crate::cursor::Icon::Arrow);
                    }
                    Some(FixedFire::Braced) => {
                        return TargetAction::Blocked(crate::cursor::Icon::Blocked);
                    }
                    Some(FixedFire::UnarmedBuilding) => {
                        return TargetAction::Inspect(crate::cursor::Icon::Select);
                    }
                    None => {}
                }
            }
            if self.is_hostile(t.side) && session.repair_only_selection(ids) {
                return TargetAction::Blocked(crate::cursor::Icon::Blocked);
            }
            if let [id] = ids {
                if self.is_hostile(t.side) {
                    use rera21_match::battle::MemberAction;
                    let action = session.group_pointer(ids, t.id);
                    if action == Some(MemberAction::Approach)
                        || action == Some(MemberAction::NoFire)
                            && (t.kind != KIND_BASE
                                || session.infantry_stance(*id).is_some_and(|s| s.deployed))
                    {
                        return TargetAction::Group(crate::cursor::Icon::Blocked);
                    }
                }
                if t.kind == KIND_BASE && session.is_player_engineer(*id) {
                    return TargetAction::Blocked(if session.engineer_service_site(ids, t.id) {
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
        if t.player_commands() {
            TargetAction::Select(if t.kind == KIND_BASE && ids.contains(&t.id) {
                crate::cursor::Icon::Arrow
            } else {
                crate::cursor::Icon::Select
            })
        } else if !civilian || session.inspectable(t.id) {
            TargetAction::Inspect(if self.inspected == Some(t.id) {
                crate::cursor::Icon::Arrow
            } else {
                crate::cursor::Icon::Select
            })
        } else if session.mobile_selection(ids) {
            TargetAction::Beside
        } else {
            TargetAction::Blocked(crate::cursor::Icon::Arrow)
        }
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
        &self,
        target: Option<&UnitDto>,
        session: &BattleSession,
        units: &[UnitDto],
        cell: Option<(i32, i32)>,
    ) -> Option<PointerOverride> {
        use PointerOverride::*;
        let ids = &self.selected;
        if ids.is_empty() {
            return None;
        }
        let PointerModifiers { shift, ctrl, alt } = self.modifiers;
        if ctrl && alt && !shift {
            return Some(if let Some(t) = target {
                if session.can_escort(ids, t.id) {
                    Escort(t.id)
                } else if self.selection_has_mobile(units) {
                    Move(t.x, t.y)
                } else {
                    Blocked
                }
            } else if let Some((x, y)) = cell {
                if session.explored_cell(x, y) && session.can_guard_area(ids, x, y) {
                    Guard(x, y)
                } else if self.selection_has_mobile(units) {
                    Move(x, y)
                } else {
                    Blocked
                }
            } else {
                Blocked
            });
        }
        if ctrl && !shift {
            if let Some(t) = target {
                if session.can_force_attack(ids, t.id) {
                    use crate::cursor::Icon;
                    let icon = match TargetAction::attack_icon(session, ids, t.id) {
                        Icon::Attack => Icon::attack(session.attack_in_reach(ids, t.id)),
                        icon => icon,
                    };
                    return Some(Fire(t.id, icon));
                }
                if self.is_hostile(t.side) && session.full_control_reticle(ids, t.id) {
                    return Some(Reticle);
                }
                match session.fixed_selection(ids) {
                    Some(FixedFire::Emplacement) => {
                        if t.player_commands() {
                            return None;
                        }
                        // An invalid shot can still inspect an enemy without issuing an order.
                        return Some(if self.is_hostile(t.side) && session.inspectable(t.id) {
                            Inspect(t.id)
                        } else {
                            NoAction
                        });
                    }
                    Some(FixedFire::UnarmedBuilding) if self.is_hostile(t.side) => return None,
                    _ => {}
                }
                return Some(Blocked);
            }
            let Some((x, y)) = cell else {
                return Some(Blocked);
            };
            if session.can_attack_terrain(ids, x, y, true) {
                return Some(Terrain(
                    x,
                    y,
                    session.ground_attack_reach(ids, x, y).unwrap_or(false),
                ));
            }
            if let Some(action) = self.scenery_action(session, x, y, true) {
                return Some(action);
            }
            return Some(match session.ground_attack_reach(ids, x, y) {
                Some(near) => Ground(x, y, near),
                None if session.can_gather(ids, x, y) => Gather(x, y),
                None => match session.fixed_selection(ids) {
                    Some(FixedFire::Emplacement | FixedFire::UnarmedBuilding) => NoAction,
                    _ => Blocked,
                },
            });
        }
        if let [id] = ids.as_slice()
            && session.in_tank_berth(*id)
        {
            return Some(Blocked);
        }
        if alt && !ctrl {
            if !self.selection_has_mobile(units) {
                return Some(Blocked);
            }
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
            } else {
                Blocked
            });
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
        if self.has_pointer_override()
            && let Some(session) = world.session
            && let Some(action) = self.pointer_override(target, session, world.units, cell)
        {
            if let PointerOverride::Inspect(id) = action {
                self.inspect_target(id);
                return None;
            }
            return action.request(&self.selected);
        }
        let attack_move = ctrl && shift;
        if target.is_none()
            && let (Some(session), Some((x, y))) = (world.session, cell)
            && session.can_attack_terrain(&self.selected, x, y, ctrl)
        {
            return Some(Request::AttackTerrain {
                ids: self.selected.clone(),
                x,
                y,
                force: ctrl,
            });
        }
        if let Some(t) = target {
            if let Some(session) = world.session {
                // A direct hostile hit still names the object. Only an area
                // command should discard that identity in favor of a cell.
                let directed = attack_move
                    && !self.selected.is_empty()
                    && (self.is_hostile(t.side)
                        || t.side == SIDE_NEUTRAL
                        || (t.side == SIDE_PLAYER && t.kind == KIND_BASE));
                // A weaponless building has no Ctrl override over an enemy.
                // Use the same inspection action as the ordinary pointer.
                if (!shift && (!ctrl || self.is_hostile(t.side))) || directed {
                    match self.target_action(t, session, world.cargo) {
                        TargetAction::Command(req) => return Some(req),
                        TargetAction::Rescue => return session.sonic_rescue(&self.selected, t.id),
                        TargetAction::Group(_) => {
                            return Some(Request::GroupTarget {
                                ids: self.selected.clone(),
                                target: t.id,
                            });
                        }
                        TargetAction::Attack(_) => {
                            return Some(Request::Attack {
                                ids: self.selected.clone(),
                                target: t.id,
                            });
                        }
                        TargetAction::Garrison => {
                            return Some(Request::Garrison {
                                ids: self.selected.clone(),
                                target: t.id,
                            });
                        }
                        TargetAction::Boarding | TargetAction::Blocked(_) => return None,
                        TargetAction::Inspect(_) => {
                            self.inspect_target(t.id);
                            return None;
                        }
                        TargetAction::Select(_) => {
                            return self.click_select(t, false, world);
                        }
                        TargetAction::Ground | TargetAction::Beside => {
                            return self.ground_order(cell, false, world);
                        }
                    }
                }
            }
            if t.player_commands() {
                if world.session.is_some_and(|s| s.recruit_inside(t.id)) {
                    return None;
                }
                if !shift && self.selected.contains(&t.id) {
                    if let Some(req) = self.try_double_select_special(t, world) {
                        return Some(req);
                    }
                    return self.ground_order(cell, attack_move, world);
                }
                return self.click_select(t, shift, world);
            }
            if self.is_skirmish_ally(t.side) {
                return None;
            }
            if !self.selected.is_empty() {
                if world.session.is_none()
                    && t.kind == KIND_BASE
                    && (t.side == SIDE_NEUTRAL || self.is_hostile(t.side))
                    && let Some(id) = first_selected_engineer(&self.selected, world.units)
                {
                    return Some(Request::Capture { id, target: t.id });
                }
                if self.is_hostile(t.side) {
                    return Some(Request::Attack {
                        ids: self.selected.clone(),
                        target: t.id,
                    });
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
            let order = action.request(&self.selected)?;
            // One terrain weapon must not turn a mixed selection into forced fire.
            if self.selected.len() > 1
                && let Request::AttackGround { mut ids, x, y } = order
            {
                if session.wall_at(x, y) {
                    return Some(Request::AttackTerrain {
                        ids,
                        x,
                        y,
                        force: false,
                    });
                }
                ids.retain(|id| {
                    matches!(
                        session.scenery_action(std::slice::from_ref(id), x, y, false),
                        Some(rera21_match::battle::SceneryAction::Attack { .. })
                    )
                });
                return Some(Request::AttackGround { ids, x, y });
            }
            return Some(order);
        }
        self.ground_order(cell, attack_move, world)
    }

    /// Sole double-select deploy / unload when the same id is clicked again.
    fn try_double_select_special(
        &mut self,
        unit: &UnitDto,
        world: &WorldView<'_>,
    ) -> Option<Request> {
        if self.selected.len() != 1
            || self.selected[0] != unit.id
            || self.last_select != Some(unit.id)
        {
            return None;
        }
        if carrier_has_cargo(world.cargo, unit.id) {
            self.last_select = None;
            return Some(Request::Unload { id: unit.id });
        }
        if world.can_deploy_base(unit) || is_brace_capable(unit, world.deployed) {
            self.last_select = None;
            return Some(Request::Deploy { id: unit.id });
        }
        None
    }

    fn click_select(
        &mut self,
        unit: &UnitDto,
        shift: bool,
        world: &WorldView<'_>,
    ) -> Option<Request> {
        if unit_is_passenger(world.cargo, unit.id) || unit.sortie || unit.hp <= 0 {
            return None;
        }
        // Double-select sole MCV / deployable → deploy or unload.
        if !shift && let Some(req) = self.try_double_select_special(unit, world) {
            return Some(req);
        }

        if !shift {
            self.selected.clear();
            self.returning.clear();
        }
        if shift && self.selected.contains(&unit.id) {
            self.selected.retain(|id| *id != unit.id);
            self.last_select = None;
        } else if !self.selected.contains(&unit.id) {
            self.selection_speaker = Some(unit.id);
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

    fn inspect_target(&mut self, id: u32) {
        self.click_select_empty(false);
        self.inspected = Some(id);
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
        let passengers =
            PassengerLookup::new(world.cargo, world.units.len(), &mut self.passenger_scratch);
        let mut caught = false;
        let start = if additive { self.selected.len() } else { 0 };
        let mut prior = None;
        // The two snapshots are in id order. Walk them once even for a full-screen band.
        let mut poses = world.poses.iter().peekable();
        for unit in world.units {
            if unit.hp <= 0 || unit.sortie || passengers.contains(unit.id) {
                continue;
            }
            while poses.peek().is_some_and(|p| p.id < unit.id) {
                poses.next();
            }
            let Some(pose) = poses.peek().filter(|p| p.id == unit.id) else {
                continue;
            };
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
            let Some(selectable) = world.marquee_candidate(unit) else {
                continue;
            };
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
            if selectable
                && unit.player_commands()
                && !prior.as_ref().is_some_and(|s| s.contains(&unit.id))
            {
                self.selected.push(unit.id);
            }
        }
        self.passenger_scratch.clear();
        if caught {
            if world.session.is_some() {
                self.selected[start..].sort_by_cached_key(|id| {
                    unit_by_sorted_id(world.units, *id)
                        .map(|u| (u.air_height > 0, i64::from(u.x) + i64::from(u.y)))
                });
            }
            self.selection_speaker = self.selected.get(start).copied();
            if world.session.is_some() {
                self.order_additions(world.units, start);
            }
        }
        caught
    }

    /// Establish the leader and the next/previous-object traversal anchor
    /// without repeated front insertion or reordering the simulation roster.
    pub(crate) fn order_selection(&mut self, units: &[UnitDto]) {
        self.order_additions(units, 0);
    }

    fn prepends(&self, unit: &UnitDto) -> bool {
        let Some(name) = unit.type_id.as_deref() else {
            return false;
        };
        self.front_types
            .binary_search_by(|key| {
                key.bytes()
                    .cmp(name.bytes().map(|b| b.to_ascii_uppercase()))
            })
            .is_ok()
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
        &self,
        cell: Option<(i32, i32)>,
        attack_move: bool,
        world: &WorldView<'_>,
    ) -> Option<Request> {
        let (x, y) = cell?;
        if let Some(session) = world.session
            && (session.grounded_emplacement(&self.selected)
                || matches!(self.selected.as_slice(), [id] if session.in_tank_berth(*id)))
        {
            return None;
        }
        if let Some(session) = world.session
            && !self.selection_has_mobile(world.units)
        {
            let [id] = self.selected.as_slice() else {
                return None;
            };
            if attack_move {
                return None;
            }
            session.building_ground(*id)?;
            return Some(Request::Move {
                ids: vec![*id],
                x,
                y,
            });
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

    fn issue_deploy_or_unload(&self, cargo: Option<&[CargoDto]>) -> Option<Request> {
        if self.selected.is_empty() {
            return None;
        }
        // Prefer unload when the sole selection is a loaded carrier.
        if self.selected.len() == 1 {
            let id = self.selected[0];
            if carrier_has_cargo(cargo, id) {
                return Some(Request::Unload { id });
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
        self.filter_selection(units, cargo, false, |_| false);
    }

    pub(crate) fn sync_launch_selection(
        &mut self,
        units: &[UnitDto],
        cargo: Option<&[CargoDto]>,
        launched: impl Fn(u32) -> bool,
    ) {
        self.filter_selection(units, cargo, true, launched);
    }

    fn filter_selection(
        &mut self,
        units: &[UnitDto],
        cargo: Option<&[CargoDto]>,
        restore: bool,
        launched: impl Fn(u32) -> bool,
    ) {
        let probes = self.selected.len()
            + usize::from(self.inspected.is_some())
            + if restore { self.returning.len() } else { 0 };
        if probes == 0 {
            return;
        }
        let mut scratch = std::mem::take(&mut self.passenger_scratch);
        let passengers = PassengerLookup::new(cargo, probes, &mut scratch);
        if restore && !self.returning.is_empty() {
            let start = self.selected.len();
            self.returning.retain(|&id| {
                if !unit_is_controllable(units, &passengers, id) {
                    return launched(id);
                }
                self.selected.push(id);
                false
            });
            self.order_additions(units, start);
        }
        self.filter_selection_indexed(units, &passengers, launched);
        scratch.clear();
        self.passenger_scratch = scratch;
    }

    fn filter_selection_indexed(
        &mut self,
        units: &[UnitDto],
        passengers: &PassengerLookup<'_>,
        launched: impl Fn(u32) -> bool,
    ) {
        self.inspected = self.inspected.filter(|&id| {
            self.selected.is_empty()
                && unit_by_sorted_id(units, id)
                    .is_some_and(|u| !u.player_commands() && u.hp > 0 && !passengers.contains(id))
        });
        if self.selected.is_empty() {
            return;
        }
        let mut changed = false;
        self.selected.retain(|&id| {
            let keep = unit_is_controllable(units, passengers, id);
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
        let probes = self.selected.len() + self.groups.iter().map(Vec::len).sum::<usize>();
        let passengers = PassengerLookup::new(cargo, probes, &mut self.passenger_scratch);
        self.selected
            .retain(|id| unit_is_controllable(units, &passengers, *id));
        if self
            .last_select
            .is_some_and(|id| !self.selected.contains(&id))
        {
            self.last_select = None;
        }
        for group in &mut self.groups {
            group.retain(|id| unit_is_controllable(units, &passengers, *id));
        }
        self.passenger_scratch.clear();
    }

    pub(crate) fn extend_by_type(&mut self, units: &[UnitDto], eligible: &[u32]) {
        let mut names = HashSet::new();
        for &id in &self.selected {
            if let Some(name) = unit_by_sorted_id(units, id).and_then(|u| u.type_id.as_deref()) {
                names.insert(name.trim());
            }
        }
        if names.is_empty() {
            return;
        }
        let mut seen: HashSet<_> = self.selected.iter().copied().collect();
        for &id in eligible {
            if seen.contains(&id) {
                continue;
            }
            if let Some(name) = unit_by_sorted_id(units, id).and_then(|u| u.type_id.as_deref())
                && (names.contains(name) || names.iter().any(|s| s.eq_ignore_ascii_case(name)))
            {
                seen.insert(id);
                self.selected.push(id);
            }
        }
    }

    pub(crate) fn group_button(&mut self, slot: u8, state: &BattleResponse) -> Team {
        if let BattleResponse::State { units, cargo, .. } = state {
            self.prune_selection(units, cargo.as_deref());
        }
        let group = &self.groups[slot as usize];
        if group.is_empty() {
            return Team::Create;
        }
        let selected: HashSet<_> = self.selected.iter().copied().collect();
        if group.iter().all(|id| selected.contains(id)) {
            Team::Center
        } else {
            Team::Select
        }
    }

    fn assign_group(&mut self, slot: usize) {
        if slot >= self.groups.len() {
            return;
        }
        let taking: HashSet<_> = self.selected.iter().copied().collect();
        for (index, group) in self.groups.iter_mut().enumerate() {
            if index == slot {
                group.clone_from(&self.selected);
            } else {
                group.retain(|id| !taking.contains(id));
            }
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
            self.selected
                .extend(group.iter().filter(|id| !seen.contains(id)).copied());
        }
        self.selected[start..].sort_unstable();
        self.order_additions(units, start);
        self.last_select = self.selected.last().copied();
    }

    pub(crate) fn replace_selection(&mut self, ids: impl IntoIterator<Item = u32>) {
        self.mode = Mode::Normal;
        self.inspected = None;
        self.selected.clear();
        self.returning.clear();
        self.selected.extend(ids);
        self.last_select = self.selected.last().copied();
    }

    /// True when selection includes at least one living own infantry / vehicle.
    fn selection_has_mobile(&self, units: &[UnitDto]) -> bool {
        self.selected.iter().any(|&id| {
            unit_by_sorted_id(units, id).is_some_and(|u| {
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

/// Ordering in the cargo snapshot is significant for boarding. Sort only
/// scratch ids for membership, without retaining a second copy of the roster.
enum PassengerLookup<'a> {
    Direct(Option<&'a [CargoDto]>),
    Sorted(&'a [u32]),
}

impl<'a> PassengerLookup<'a> {
    fn new(cargo: Option<&'a [CargoDto]>, probes: usize, scratch: &'a mut Vec<u32>) -> Self {
        let Some(entries) = cargo.filter(|rows| !rows.is_empty()) else {
            return Self::Direct(None);
        };
        if probes <= 1 {
            return Self::Direct(cargo);
        }
        scratch.clear();
        for entry in entries {
            scratch.extend_from_slice(&entry.passengers);
        }
        scratch.sort_unstable();
        Self::Sorted(scratch)
    }

    fn contains(&self, id: u32) -> bool {
        match self {
            Self::Direct(cargo) => unit_is_passenger(*cargo, id),
            Self::Sorted(ids) => ids.binary_search(&id).is_ok(),
        }
    }
}

fn unit_is_controllable(units: &[UnitDto], passengers: &PassengerLookup<'_>, id: u32) -> bool {
    let Some(u) = unit_by_sorted_id(units, id) else {
        return false;
    };
    u.player_commands() && u.hp > 0 && !u.sortie && !passengers.contains(id)
}

/// One-shot passenger id set when cargo is non-empty; `None` skips membership tests.
/// Built per call from the live cargo snapshot — never retained across frames.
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
}

impl<'a> WorldView<'a> {
    fn can_deploy_base(&self, unit: &UnitDto) -> bool {
        if let Some(session) = self.session {
            return session.is_mobile_base(unit.id) && session.can_deploy_mcv(unit.id);
        }
        // A standalone snapshot has no rules to query.
        unit.kind == KIND_VEHICLE
            && unit.type_id.as_deref().is_some_and(|name| {
                ["MCV", "AMCV", "SMCV", "PCV"]
                    .iter()
                    .any(|base| name.trim().eq_ignore_ascii_case(base))
            })
    }

    fn marquee_candidate(&self, unit: &UnitDto) -> Option<bool> {
        match self.session {
            Some(session) => session.marquee_candidate(unit.id),
            None => Some(unit.kind != KIND_BASE),
        }
    }

    fn pick(
        &self,
        x: i32,
        y: i32,
        rendered: Option<PaintedPick>,
        surface: Option<SurfaceCell>,
    ) -> Option<&'a UnitDto> {
        match rendered {
            Some(PaintedPick(id)) => id
                .and_then(|id| unit_by_sorted_id(self.units, id))
                .filter(|u| u.hp > 0 && !u.sortie && !unit_is_passenger(self.cargo, u.id)),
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
    let world = WorldView {
        units,
        poses,
        cargo: cargo.as_deref(),
        deployed: deployed.as_deref(),
        catalog,
        session: Some(session),
    };
    let surface = if rendered.is_none() {
        let (wx, wy) = crate::game::screen_to_world(camera, point.0, point.1);
        land.pointer_cell(wx, wy, session)
    } else {
        None
    };
    world
        .pick(point.0, point.1, rendered, surface)
        .map(|u| u.id)
}

/// Lookup in id-ascending [`Motion::poses`] (dead ids omitted; sparse ok).
pub(crate) fn pose_by_id(poses: &[Pose], id: u32) -> Option<&Pose> {
    let i = poses.binary_search_by_key(&id, |p| p.id).ok()?;
    Some(&poses[i])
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
pub(crate) fn ground_hit(pose: &Pose, px: i32, py: i32, (w, h): (i32, i32)) -> Option<u32> {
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
fn hit_unit<'a>(
    px: i32,
    py: i32,
    world: &WorldView<'a>,
    surface: Option<SurfaceCell>,
) -> Option<&'a UnitDto> {
    let mut best = None;
    for (idx, unit) in world.units.iter().enumerate() {
        if unit.hp <= 0 || unit.sortie {
            continue;
        }
        let Some(pose) = pose_by_id(world.poses, unit.id) else {
            continue;
        };
        let size = match unit.kind {
            KIND_INFANTRY | KIND_VEHICLE => (1, 1),
            KIND_BASE => foundation_size(unit, world.catalog, world.session),
            _ => continue,
        };
        let Some(score) = ground_hit_from(pose, (pose.x, pose.y), px, py, size, surface) else {
            continue;
        };
        if score == PICK_SCORE
            && unit.kind == KIND_VEHICLE
            && world
                .session
                .is_some_and(|s| s.vehicle_between_walls(unit.id))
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
    if let Some(session) = session
        && let Some((w, h)) = session.structure_size(unit.id)
    {
        return (w.max(1), h.max(1));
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
    // The visible manifest contains at most one group per carrier, in ID order.
    cargo.is_some_and(|entries| {
        entries
            .binary_search_by_key(&id, |c| c.carrier)
            .is_ok_and(|i| !entries[i].passengers.is_empty())
    })
}

fn first_selected_engineer(ids: &[u32], units: &[UnitDto]) -> Option<u32> {
    for &id in ids {
        if let Some(unit) = units.iter().find(|u| u.id == id)
            && unit.side == SIDE_PLAYER
            && unit.hp > 0
            && is_engineer(unit)
        {
            return Some(id);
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

/// Orders that a click on the small map can give: go somewhere, enter, attack,
/// gather, capture and sabotage. Any other click there moves the view.
fn small_map_gives(request: &Request) -> bool {
    matches!(
        request,
        Request::Move { .. }
            | Request::AttackMove { .. }
            | Request::Gather { .. }
            | Request::GuardArea { .. }
            | Request::Escort { .. }
            | Request::GroupTarget { .. }
            | Request::Attack { .. }
            | Request::ForceAttack { .. }
            | Request::AttackGround { .. }
            | Request::AttackTerrain { .. }
            | Request::Dock { .. }
            | Request::Board { .. }
            | Request::EnterFacility { .. }
            | Request::Garrison { .. }
            | Request::Capture { .. }
            | Request::Infiltrate { .. }
            | Request::Demolish { .. }
    )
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
mod tests;
