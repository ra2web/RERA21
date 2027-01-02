use super::{BattleResponse, CAM_KEY_STEP, Game};
use crate::commands::{Chord, Command, Direction};
use web_time::{Duration, Instant};

#[derive(Clone, Copy)]
struct Stroke {
    command: Command,
    shifted: bool,
    release: bool,
    start: Instant,
}

pub(super) struct Held {
    strokes: [Option<Stroke>; 256],
    pan: [i8; 4],
}
impl Default for Held {
    fn default() -> Self {
        Self {
            strokes: [None; 256],
            pan: [0; 4],
        }
    }
}
impl Game {
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn has_battle_binding(&self, chord: Chord) -> bool {
        self.session.is_some() && !self.hud.menu && self.bindings.lookup(chord).is_some()
    }
    /// A script tap is a paired press and release. Holding a physical key
    /// remembers the pressed binding even if its modifiers change first.
    pub fn key(&mut self, key: &str) {
        if self.is_loading() {
            if let Some(chord) = Chord::script(key) {
                self.key_event(chord, true);
            }
            return;
        }
        if self.in_shell() {
            self.shell_key(key);
            return;
        }
        if let Some(chord) = Chord::script(key) {
            if self.hud.menu || self.closing() {
                self.key_event(chord, true);
                self.key_event(chord, false);
                return;
            }
            if let Some((Command::Pan(direction), false)) = self.bindings.lookup(chord) {
                let (x, y) = match direction {
                    Direction::Left => (-1, 0),
                    Direction::Right => (1, 0),
                    Direction::Up => (0, -1),
                    Direction::Down => (0, 1),
                };
                self.pan_cam(x * CAM_KEY_STEP, y * CAM_KEY_STEP);
            } else {
                self.key_event(chord, true);
                self.key_event(chord, false);
            }
        }
    }
    pub(crate) fn clear_keys(&mut self) {
        self.held = Held::default();
        self.set_scroll_keys((0, 0));
        self.plan.cancel();
    }
    pub(crate) fn key_event(&mut self, chord: Chord, down: bool) {
        if self.is_loading() || self.in_shell() {
            if down && chord.reserved() == Some(Command::Options) {
                self.saves.cancel_load();
            }
            return;
        }
        if down && (self.results_key(chord) || self.panel_chord(chord)) {
            return;
        }
        // Releases always consume the original stroke, even if a modifier was
        // released first. Entering the lock has already cleared earlier presses.
        let locked = down && self.mission_locked();
        let now = self.hud.ui_now();
        let slot = &mut self.held.strokes[chord.index()];
        let stroke = if down {
            if slot.is_some() {
                return;
            }
            let Some((command, release)) = self.bindings.lookup(chord) else {
                // Preserve all ten control groups and customized bindings.
                if !locked && chord.zoom_reset() {
                    self.reset_zoom();
                }
                return;
            };
            if locked && !matches!(command, Command::Options | Command::ScreenCapture) {
                return;
            }
            let stroke = Stroke {
                command,
                release,
                start: now,
                shifted: chord.shifted(),
            };
            *slot = Some(stroke);
            stroke
        } else {
            let Some(initial) = slot.take() else { return };
            initial
        };
        if stroke.release && down {
            return;
        }
        if let Command::Pan(dir) = stroke.command {
            if stroke.release {
                return;
            }
            let p = &mut self.held.pan;
            p[dir as usize] += if down { 1 } else { -1 };
            let dir = (i32::from(p[1] - p[0]), i32::from(p[3] - p[2]));
            self.set_scroll_keys(dir);
            return;
        }
        if !stroke.release && stroke.command == Command::PlanningMode {
            if down {
                if !self.hud.menu && !self.hud.paused && !self.mission_locked() {
                    self.audio.general("startplanningmodesound");
                    self.plan.begin(now, false);
                }
            } else {
                self.execute_plan();
            }
            return;
        }
        if !stroke.release && stroke.command == Command::TypeSelect {
            if down || now.saturating_duration_since(stroke.start) > Duration::from_millis(500) {
                return;
            }
        } else if !down && !stroke.release {
            return;
        }
        // A held finger must never confirm a different target mode, even
        // when both modes use the same aiming cursor (e.g. repair to sell).
        let previous = self
            .contacts
            .touch
            .active()
            .then(|| self.input.mode.clone());
        self.apply_command(stroke.command, stroke.shifted);
        if previous.is_some_and(|mode| mode != self.input.mode) {
            self.abort_field_gesture();
        }
    }

    pub(super) fn run_command(&mut self, cmd: Command) {
        self.apply_command(cmd, false);
    }

    fn apply_command(&mut self, cmd: Command, shifted: bool) {
        use Command::*;
        if self.is_loading() || self.in_shell() {
            return;
        }
        if cmd == Options {
            self.clear_keys();
            self.on_escape();
            return;
        }
        if cmd == ScreenCapture {
            self.capture_requested = true;
            return;
        }
        if self.hud.menu || self.hud.paused || self.mission_locked() {
            return;
        }
        if self.plan.active {
            // An inapplicable shortcut never issues a command to the planner.
            match cmd {
                StopObject | ScatterObject if self.input.selected.is_empty() => return,
                DeployObject
                    if !self
                        .session
                        .as_ref()
                        .is_some_and(|session| session.has_deploy_action(&self.input.selected)) =>
                {
                    return;
                }
                _ => {}
            }
            if self.plan.reject(cmd, self.hud.ui_now()) {
                self.plan_feedback();
                return;
            }
        }
        if !matches!(cmd, Command::Team(..)) {
            self.nav.group = None;
        }
        if !matches!(cmd, TypeSelect | CombatantSelect | HealthNav | VeterancyNav) {
            self.nav.previous = None;
        }
        match cmd {
            Speed(delta) => self.adjust_speed(delta.into()),
            CenterBase => {
                self.nav.follow = None;
                self.focus_player_base_cam();
            }
            CenterView => self.center_selection(),
            SetView(n) => self.nav.views[n as usize] = Some(self.cam),
            View(n) => {
                if let Some(world) = self.nav.views[n as usize] {
                    self.nav.follow = None;
                    self.set_camera(world);
                }
            }
            CenterOnRadarEvent => {
                if let (Some((x, y)), Some(land)) = (self.hud.last_alert(), self.land.as_ref()) {
                    self.nav.follow = None;
                    self.center_world(land.world(x, y));
                }
            }
            Follow => {
                let target = self
                    .input
                    .selected
                    .first()
                    .copied()
                    .or(self.input.inspected);
                self.nav.follow = if self.nav.follow == target {
                    None
                } else {
                    target
                };
            }
            NextObject | PreviousObject | TypeSelect | CombatantSelect | HealthNav
            | VeterancyNav => {
                self.nav.follow = None;
                self.select_command(cmd, shifted);
                self.expand_waypoint_group();
                if !self.input.selected.is_empty() {
                    self.plan.deselect();
                    // Bulk commands notify additions before ordering the group.
                    if !matches!(cmd, TypeSelect | CombatantSelect) {
                        self.audio.selection(&self.input.selected);
                    }
                }
            }
            Tab(_) | ToggleRepair | ToggleSell | SidebarUp | SidebarDown => {
                if let Tab(index) = cmd {
                    if let Some(state) = self.state.as_ref()
                        && self.hud.tab_hotkey(index, state, &mut self.input)
                    {
                        // An earlier button-down cannot confirm a newly armed placement.
                        self.abort_field_gesture();
                    }
                } else {
                    self.hud.sidebar_command(cmd, &mut self.input);
                }
            }
            AllToCheer => {
                #[cfg(not(target_arch = "wasm32"))]
                if self.lan.active() {
                    self.lan_submit(crate::lan::Input::Cheer);
                    return;
                }
                if let (Some(session), Some(BattleResponse::State { tick, .. })) =
                    (&mut self.session, self.state.as_ref())
                {
                    self.saves.record_cheer(*tick);
                    if session.cheer_player() {
                        self.audio.general("cheersound");
                    }
                }
            }
            Team(op, n) => {
                use crate::commands::Team as Op;
                let Some(state) = self.state.as_ref() else {
                    return;
                };
                self.input.command(cmd, state);
                self.expand_waypoint_group();
                if !self.input.selected.is_empty() {
                    self.plan.deselect();
                    if op != Op::Create {
                        self.audio.selection(&self.input.selected);
                    }
                }
                if op == Op::Create {
                    self.nav.group = None;
                    return;
                }
                let now = self.hud.ui_now();
                let double = op == Op::Select
                    && self.nav.group.is_some_and(|(last, at)| {
                        last == n && now.saturating_duration_since(at) < Duration::from_millis(800)
                    });
                self.nav.group = (op == Op::Select).then_some((n, now));
                if op == Op::Select && !double {
                    let tick = self.tick();
                    self.input
                        .selected
                        .iter()
                        .for_each(|&id| self.hud.flash_dot(id, tick));
                }
                if (op == Op::Center || double) && !self.input.groups[n as usize].is_empty() {
                    self.nav.follow = None;
                    self.center_selection();
                }
                self.target_lines.restart(self.tick());
            }
            Delete => self.delete_waypoint(),
            MergeWaypoint => self.merge_waypoint(),
            // Multiplayer communication and alliances require a remote peer.
            // Local campaign and computer opponents never receive those events.
            Taunt(_) | PageUser | ToggleAlliance | PlaceBeacon => {}
            StopObject | DeployObject | ScatterObject | GuardObject | AttackMove => {
                let Some(state) = self.state.as_ref() else {
                    return;
                };
                if let Some(request) = self.input.command(cmd, state) {
                    self.dispatch(request);
                }
            }
            PlanningMode => {
                if self.plan.active {
                    self.execute_plan()
                } else {
                    self.audio.general("startplanningmodesound");
                    self.plan.begin(self.hud.ui_now(), true);
                }
            }
            Options | ScreenCapture | Pan(_) => {}
        }
    }
}

impl Game {
    pub(super) fn remap(&mut self, command: Command, key: Option<Chord>) -> Result<(), String> {
        if key
            .and_then(Chord::reserved)
            .is_some_and(|owner| owner != command)
        {
            return Err("此键已保留，请选择其他按键。".to_owned());
        }
        let mut candidate = self.bindings.clone();
        candidate.assign(command, key);
        candidate.persist(&self.lib)?;
        self.bindings = candidate;
        self.clear_keys();
        Ok(())
    }
    pub(super) fn reset_bindings(&mut self) -> Result<(), String> {
        let original = crate::commands::Bindings::defaults(&self.lib);
        original.persist(&self.lib)?;
        self.bindings = original;
        self.clear_keys();
        Ok(())
    }
}
