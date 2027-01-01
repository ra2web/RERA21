//! A single contact router for the battlefield, menu and production controls.
//! Gestures use canvas coordinates. Only confirmed actions cross into Game.
mod chrome;
mod layout;

use super::{Canvas, Game, Mode};
use crate::commands::{Command, Team};
use crate::hud::touch::{Button, Panel};
#[cfg(not(target_arch = "wasm32"))]
use crate::settings;
use chrome::Chrome;
use layout::Layout;
use rera21_client::touch::{Action, CANCEL, Phase, Point, Touch, Zone};
use serde::{Deserialize, Serialize};
use web_time::Instant;

const MOVE_ATTACK: u8 = 0;
const FORCE: u8 = 1;
const TEAM_FIRST: u8 = 3;
const TEAM_LAST: u8 = 12;
const SAME: u8 = 13;
const DEPLOY: u8 = 14;
const GUARD: u8 = 15;
const STOP: u8 = 16;
const PLAN: u8 = 17;
const COMBAT: u8 = 18;
const CYCLE: u8 = 19;
const SETTINGS: u8 = 20;
const HOME: u8 = 21;
const EVENT: u8 = 22;
const STICK: u8 = 23;
const DOCK: u8 = 24;
const MENU: u8 = 25;
const RESET: u8 = 26;
const EDIT: u8 = 27;
const CLOSE: u8 = 28;
const FLOAT: u8 = 29;
const EDIT_OFFSET: u8 = 30;
const MAP: u8 = EDIT_OFFSET + COMBAT + 1;
const FOLD: u8 = MAP + 1;
const LESS_TRANSPARENT: u8 = FOLD + 1;
const MORE_TRANSPARENT: u8 = LESS_TRANSPARENT + 1;
const MAX_TRANSPARENCY: u8 = 80;

fn default_columns() -> u8 {
    2
}

fn default_transparency() -> u8 {
    50
}

#[cfg(not(target_arch = "wasm32"))]
const PREF_FILE: &str = "touch-controls.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Prefs {
    stick: bool,
    #[serde(default = "default_transparency")]
    transparency: u8,
    /// Relative to the space available to the whole thumb cluster.
    #[serde(default)]
    stick_position: Option<[u16; 2]>,
    dock: u8,
    #[serde(default = "default_columns")]
    columns: u8,
    shortcuts: [u8; 16],
    count: usize,
}

impl Default for Prefs {
    fn default() -> Self {
        let mut shortcuts = [0; 16];
        let keys = [
            TEAM_FIRST,
            TEAM_FIRST + 1,
            SAME,
            DEPLOY,
            GUARD,
            STOP,
            PLAN,
            COMBAT,
        ];
        shortcuts[..keys.len()].copy_from_slice(&keys);
        Self {
            stick: true,
            transparency: default_transparency(),
            stick_position: None,
            dock: 0,
            columns: default_columns(),
            shortcuts,
            count: keys.len(),
        }
    }
}

impl Prefs {
    fn next_dock(&self) -> u8 {
        (self.dock + 1) % 3
    }
    fn valid(&self) -> bool {
        self.count <= self.shortcuts.len()
            && self.dock < 3
            && (1..=3).contains(&self.columns)
            && self.transparency <= MAX_TRANSPARENCY
            && self.shortcuts[..self.count]
                .iter()
                .enumerate()
                .all(|(i, key)| {
                    (TEAM_FIRST..=COMBAT).contains(key) && !self.shortcuts[..i].contains(key)
                })
    }
    #[cfg(target_arch = "wasm32")]
    fn load() -> Self {
        crate::browser::touch_settings()
            .and_then(|json| serde_json::from_str(&json).ok())
            .filter(Self::valid)
            .unwrap_or_default()
    }
    #[cfg(target_arch = "wasm32")]
    fn save(&self) {
        if let Ok(json) = serde_json::to_string(self) {
            crate::browser::store_touch_settings(&json);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn load() -> Self {
        settings::directory()
            .and_then(|root| std::fs::read(root.join(PREF_FILE)).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .filter(Self::valid)
            .unwrap_or_default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn save(&self) {
        if let Some(folder) = settings::directory()
            && let Err(error) = settings::write_json(&folder, PREF_FILE, self)
        {
            eprintln!("Cannot save touch controls: {error}");
        }
    }
    fn toggle(&mut self, key: u8) {
        if let Some(i) = self.shortcuts[..self.count].iter().position(|&k| k == key) {
            self.shortcuts.copy_within(i + 1..self.count, i);
            self.count -= 1;
            self.shortcuts[self.count] = 0;
        } else if self.count < self.shortcuts.len() && (TEAM_FIRST..=COMBAT).contains(&key) {
            self.shortcuts[self.count] = key;
            self.count += 1;
        }
    }
}

#[derive(Default)]
struct Overlay {
    expanded: bool,
    settings: bool,
    editing: bool,
    collapsed: bool,
    map_folded: bool,
    armed: Option<u8>,
}

struct StickDrag {
    finger: Point,
    center: Point,
}

pub(super) struct Controls {
    drag: Option<StickDrag>,
    touch: Touch,
    chrome: Chrome,
    prefs: Prefs,
    pub(super) panel: Panel,
    overlay: Overlay,
    layout: Layout,
    start: Instant,
    last: Instant,
    carry: (f32, f32),
    in_battle: bool,
    transmission: bool,
}

impl Default for Controls {
    fn default() -> Self {
        Self::new(Prefs::load())
    }
}
impl Controls {
    #[cfg(test)]
    pub(super) fn for_test(dock: u8, collapsed: bool) -> Self {
        let mut c = Self::new(Prefs {
            dock,
            ..Prefs::default()
        });
        c.overlay.collapsed = collapsed;
        c
    }

    fn new(prefs: Prefs) -> Self {
        let panel = Panel::new(crate::present::CONTENT_WIDTH as i32, false, false)
            .with_columns(prefs.columns);
        let now = Instant::now();
        let layout = panel.layout(&prefs, &Overlay::default());
        Self {
            drag: None,
            touch: Touch::default(),
            chrome: Chrome::default(),
            prefs,
            panel,
            overlay: Overlay::default(),
            layout,
            start: now,
            last: now,
            carry: (0., 0.),
            in_battle: false,
            transmission: false,
        }
    }
}

impl Panel {
    fn layout(self, prefs: &Prefs, overlay: &Overlay) -> Layout {
        Layout::new(
            self.width(),
            self.reserve(),
            self.safe,
            prefs,
            overlay.settings,
            overlay.editing,
            overlay.expanded,
        )
    }
}
impl Controls {
    pub(super) fn set_transmission(&mut self, active: bool) {
        if active != self.transmission {
            self.touch.cancel_sidebar();
            self.transmission = active;
        }
    }

    fn drag_stick(&mut self, pos: Point, phase: Phase) {
        match phase {
            Phase::Start => {
                self.drag = self.layout.stick.map(|(center, _)| StickDrag {
                    finger: pos,
                    center,
                });
            }
            Phase::Move | Phase::End => {
                let Some(drag) = &self.drag else { return };
                let target = (
                    drag.center.0 + pos.0 - drag.finger.0,
                    drag.center.1 + pos.1 - drag.finger.1,
                );
                self.layout.move_stick(target);
                if phase == Phase::End {
                    if self
                        .layout
                        .stick
                        .is_some_and(|(center, _)| center != drag.center)
                    {
                        self.prefs.stick_position = self.layout.stick_position();
                        self.prefs.save();
                    }
                    self.drag = None;
                }
            }
            Phase::Cancel => self.refresh(),
        }
    }

    fn refresh(&mut self) {
        if self.drag.take().is_some() {
            // The grip owned all contacts. Reflow invalidates its coordinate space.
            self.touch.reset();
        }
        self.layout = self.panel.layout(&self.prefs, &self.overlay);
        self.touch.retain_stick(self.layout.stick);
        if self.overlay.settings {
            // The settings sheet covers the controls without resizing the field.
            let base = self.panel.layout(
                &self.prefs,
                &Overlay {
                    expanded: self.overlay.expanded,
                    ..Default::default()
                },
            );
            self.layout.dock = base.dock;
            self.layout.bottom = base.bottom;
        }
    }

    /// Reserve the sidebar, left dock and bottom rail. Individual buttons and
    /// the joystick float over the field and never extend camera travel.
    pub(super) fn geometry(&mut self, width: i32) -> (i32, Point) {
        let next = Panel::new(
            width,
            self.overlay.collapsed && !self.transmission,
            self.overlay.map_folded,
        )
        .with_columns(self.prefs.columns);
        if self.panel != next {
            self.panel = next;
            self.refresh();
        }
        (next.reserve(), (self.layout.dock.w, self.layout.bottom.h))
    }
    fn time(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    pub(super) fn disarm(&mut self) {
        self.overlay.armed = None;
    }
    fn clear(&mut self) {
        self.touch.reset();
        if self.drag.is_some() {
            self.refresh();
        }
        self.disarm();
        self.carry = (0., 0.);
    }
}

impl Game {
    pub(crate) fn cancel_contacts(&mut self) {
        if let Some(controls) = self.mobile.as_mut() {
            controls.clear();
            self.leave_canvas();
        }
    }

    pub(crate) fn use_mouse(&mut self) {
        if !cfg!(target_os = "android") && self.mobile.is_some() {
            self.cancel_contacts();
            self.mobile = None;
        }
    }

    #[cfg(target_os = "ios")]
    pub(crate) fn pointer_on_field(&self, pt: (i32, i32)) -> bool {
        self.battle_surface()
            && !self.hud.paused
            && !self.mission_locked()
            && self.viewport.field.contains(pt)
    }

    #[cfg(target_os = "ios")]
    pub(crate) fn pointer_pan(&mut self, from: (i32, i32), to: (i32, i32)) {
        if self.hud.paused || self.mission_locked() {
            return;
        }
        let field = self.viewport.field;
        let (x, y) = field.point(from);
        let (x1, y1) = field.point(to);
        self.pan_cam(x - x1, y - y1);
    }

    pub(super) fn reset_controls(&mut self) {
        if let Some(controls) = self.mobile.as_mut() {
            controls.clear();
            controls.transmission = false;
            controls.overlay = Overlay::default();
            controls.refresh();
        }
    }

    fn contact_zone(&self, raw: Point) -> Zone {
        if !self.battle_surface() {
            return Zone::Ui;
        }
        let Some(m) = self.mobile.as_ref() else {
            return Zone::Ignore;
        };
        if let Some(hit) = m.layout.hit(raw.0, raw.1) {
            return hit;
        }
        if m.panel.reopen(raw) {
            return Zone::Button(FOLD);
        }
        if raw.0 >= self.viewport.field.width {
            if let Some(button) = self.hud.touch_button(raw) {
                return Zone::Button(match button {
                    Button::Fold => FOLD,
                    Button::Map => MAP,
                    Button::Home => HOME,
                    Button::Event => EVENT,
                });
            }
            let (x, y) = raw;
            if self.hud.touch_radar(raw) && !self.touch_radar_enabled() {
                return Zone::Ignore;
            }
            if let Some(spot) = self.radar_spot(x, y) {
                return if self.radar_power(spot).is_some() || self.radar_order(spot).is_some() {
                    Zone::RadarAction
                } else {
                    Zone::Radar
                };
            }
            if self.hud.touch_grid(raw) && !self.hud.paused && !self.mission_locked() {
                return Zone::Production;
            }
            return Zone::Scroll;
        }
        if self.mission_locked() || self.hud.paused {
            return Zone::Ignore;
        }
        if !self.viewport.field.contains(raw) {
            return Zone::Ignore;
        }
        if self.input.mode != Mode::Normal {
            Zone::Aim
        } else {
            Zone::Field
        }
    }

    /// Host points are normalized once, before the first contact owns a zone.
    pub(crate) fn contact(&mut self, id: u64, phase: Phase, pos: Point) {
        if self.mobile.is_none() {
            if phase != Phase::Start {
                return;
            }
            self.leave_canvas();
            let mut controls = Box::<Controls>::default();
            controls.in_battle = self.battle_surface();
            self.mobile = Some(controls);
            // A hybrid host still shows the mouse layout until the next draw.
            // Don't reinterpret the initiating contact as a different command.
            if self.battle_surface() {
                return;
            }
        }
        let zone = self.contact_zone(pos);
        let m = self.mobile.as_mut().unwrap();
        let mut touch = std::mem::take(&mut m.touch);
        touch.handle(id, phase, pos, zone, m.time(), |a| self.touch_action(a));
        if let Some(m) = self.mobile.as_mut() {
            // An action may have reflowed the controls while Touch was borrowed.
            touch.retain_stick(m.layout.stick);
            m.touch = touch;
        }
    }

    pub(super) fn touch_frame(&mut self) {
        if self.mobile.is_none() {
            return;
        }
        let battle = self.battle_surface();
        let locked = !battle || self.hud.paused || self.mission_locked();
        let m = self.mobile.as_mut().unwrap();
        if m.in_battle != battle {
            m.clear();
            m.overlay.settings = false;
            m.overlay.editing = false;
            m.refresh();
            m.in_battle = battle;
        }
        let now = Instant::now();
        let dt = now.saturating_duration_since(m.last).as_secs_f32().min(0.1);
        m.last = now;
        let mut touch = std::mem::take(&mut m.touch);
        touch.tick(m.time(), |a| self.touch_action(a));
        let (x, y) = touch.stick();
        let Some(m) = self.mobile.as_mut() else {
            return;
        };
        m.touch = touch;
        if locked || m.overlay.settings || (x == 0. && y == 0.) {
            m.carry = (0., 0.);
            return;
        }
        let speed = super::BATTLE_H as f32 * dt;
        m.carry.0 += x * speed;
        m.carry.1 += y * speed;
        let dx = m.carry.0.round() as i32;
        let dy = m.carry.1.round() as i32;
        m.carry.0 -= dx as f32;
        m.carry.1 -= dy as f32;
        if (dx, dy) != (0, 0) {
            self.pan_cam(dx, dy);
        }
    }

    fn touch_radar_enabled(&self) -> bool {
        !self.hud.paused
            && !self.mission_locked()
            && self.session.as_ref().and_then(|s| s.local_radar_online()) != Some(false)
    }
    fn placement_point(&self, (x, y): Point) -> Point {
        if matches!(self.input.mode, Mode::Place(_)) {
            (x, (y - 80).max(0))
        } else {
            (x, y)
        }
    }

    fn touch_action(&mut self, action: Action) {
        match action {
            Action::StickDrag(p, phase) => {
                if let Some(m) = self.mobile.as_mut() {
                    m.drag_stick(p, phase);
                }
            }
            Action::Button(id, held) => self.control_button(id, held),
            Action::Tap(p, key) => {
                let key = if self.battle_surface() && self.viewport.field.contains(p) {
                    let m = self.mobile.as_mut().unwrap();
                    key.or(m.overlay.armed.take())
                } else {
                    None
                };
                if key == Some(CANCEL) {
                    self.cancel_order();
                    return;
                }
                if key.is_some() && self.battle_surface() {
                    if self.mission_locked() || self.hud.paused {
                        return;
                    }
                    self.input.mode = Mode::Normal;
                    if key == Some(MOVE_ATTACK) {
                        self.run_command(Command::AttackMove);
                        if self.input.mode != Mode::AttackMove {
                            return;
                        }
                    }
                }
                self.contact_click(p, key == Some(FORCE));
            }
            Action::Right(raw) => {
                if self.battle_surface()
                    && self.viewport.field.contains(raw)
                    && let Some(m) = self.mobile.as_mut()
                    && m.overlay.armed.take().is_some()
                {
                    return;
                }
                let (x, y) = raw;
                self.leave_canvas();
                self.pointer_with_alt("rightdown", x, y, false, false, false);
                self.pointer_with_alt("rightup", x, y, false, false, false);
                self.clear_touch_hover();
            }
            Action::DragStart((x, y)) => {
                self.touch_move((x, y));
                self.pointer_with_alt("down", x, y, false, false, false);
                if self.battle_surface() {
                    self.input.commit_marquee();
                }
            }
            Action::Drag(p) => self.touch_move(p),
            Action::DragEnd((x, y)) => {
                self.pointer_with_alt("up", x, y, false, false, false);
                self.clear_touch_hover();
            }
            Action::Preview(p) => self.touch_move(self.placement_point(p)),
            Action::AimEnd(p) => self.contact_click(self.placement_point(p), false),
            Action::Abort => self.leave_canvas(),
            Action::Pan(from, to) => {
                if self.hud.paused {
                    return;
                }
                let field = self.viewport.field;
                let (x, y) = field.point(from);
                let (x1, y1) = field.point(to);
                self.pan_cam(x - x1, y - y1);
            }
            Action::Zoom(p, ratio) => self.touch_zoom(ratio, p),
            Action::ResizeCards { enlarge } => {
                if self.battle_surface()
                    && !self.hud.paused
                    && !self.mission_locked()
                    && let Some(m) = self.mobile.as_mut()
                {
                    let columns = if enlarge {
                        m.prefs.columns - 1
                    } else {
                        m.prefs.columns + 1
                    }
                    .clamp(1, 3);
                    if columns != m.prefs.columns {
                        m.prefs.columns = columns;
                        m.prefs.save();
                    }
                }
            }
            Action::ScrollCards(delta) => {
                if self.battle_surface() && !self.hud.paused && !self.mission_locked() {
                    self.hud.scroll_cards(delta);
                }
            }
            Action::Scroll(lines) => {
                if self.in_shell() || self.results.is_some() {
                    self.wheel(lines);
                } else if !self.battle_surface() {
                    for _ in 0..lines.abs() as usize {
                        self.wheel(lines.signum());
                    }
                }
            }
            Action::Radar(p) => {
                let (x, y) = p;
                if self.touch_radar_enabled()
                    && let Some(spot) = self.radar_spot(x, y)
                {
                    self.center_radar_spot(spot);
                }
            }
        }
    }

    fn clear_touch_hover(&mut self) {
        self.hover = None;
        self.input.hover = (-1, -1);
        self.mouse_scroll.stop();
        self.pointer_modifiers(false, false, false);
    }

    fn touch_move(&mut self, (x, y): Point) {
        self.pointer_with_alt("move", x, y, false, false, false);
        self.mouse_scroll.stop();
    }

    fn contact_click(&mut self, (x, y): Point, force: bool) {
        for edge in ["move", "down", "up"] {
            self.pointer_with_alt(edge, x, y, false, force, false);
        }
        self.clear_touch_hover();
    }

    fn cancel_order(&mut self) {
        self.leave_canvas();
        if !self.hud.paused && !self.mission_locked() {
            self.plan.deselect();
            self.input.cancel();
        }
    }

    fn control_button(&mut self, id: u8, held: bool) {
        if !self.battle_surface() {
            return;
        }
        let locked = self.mission_locked() || self.hud.paused;
        let Some(m) = self.mobile.as_mut() else {
            return;
        };
        let before = m.prefs;
        let overlay = &mut m.overlay;
        let previous = overlay.armed.take();
        match id {
            FLOAT => overlay.expanded = !overlay.expanded,
            FOLD if !self.hud.transmitting() => overlay.collapsed = !overlay.collapsed,
            MAP if !self.hud.transmitting() => overlay.map_folded = !overlay.map_folded,
            SETTINGS => overlay.settings = true,
            CLOSE => {
                overlay.settings = false;
                overlay.editing = false;
            }
            MENU => {
                overlay.settings = false;
                overlay.editing = false;
                m.refresh();
                self.open_battle_menu();
                return;
            }
            EDIT => overlay.editing = !overlay.editing,
            RESET => m.prefs = Prefs::default(),
            STICK => m.prefs.stick = !m.prefs.stick,
            LESS_TRANSPARENT => m.prefs.transparency = m.prefs.transparency.saturating_sub(10),
            MORE_TRANSPARENT => {
                m.prefs.transparency = (m.prefs.transparency + 10).min(MAX_TRANSPARENCY)
            }
            CYCLE | DOCK => {
                m.prefs.dock = m.prefs.next_dock();
                overlay.expanded = false;
            }
            key if overlay.editing && key >= EDIT_OFFSET => m.prefs.toggle(key - EDIT_OFFSET),
            _ if locked => return,
            CANCEL => {
                if previous.is_none() {
                    self.cancel_order();
                }
                return;
            }
            MOVE_ATTACK | FORCE => {
                if self.input.mode != Mode::Normal {
                    self.input.mode = Mode::Normal;
                }
                overlay.armed = (previous != Some(id)).then_some(id);
            }
            _ => {
                let cmd = match id {
                    TEAM_FIRST..=TEAM_LAST => Command::Team(
                        if held { Team::Create } else { Team::Select },
                        (id - TEAM_FIRST + 1) % 10,
                    ),
                    SAME => Command::TypeSelect,
                    DEPLOY => Command::DeployObject,
                    GUARD => Command::GuardObject,
                    STOP => Command::StopObject,
                    PLAN => Command::PlanningMode,
                    COMBAT => Command::CombatantSelect,
                    HOME => Command::CenterBase,
                    EVENT => Command::CenterOnRadarEvent,
                    _ => return,
                };
                self.run_command(cmd);
                return;
            }
        }
        if m.prefs != before {
            m.prefs.save();
        }
        m.refresh();
    }

    pub(super) fn draw_controls(&mut self, c: &mut Canvas) {
        if self.hud.menu {
            return;
        }
        let Some(m) = self.mobile.as_mut() else {
            return;
        };
        let (theme, zh) = self.hud.touch_theme();
        if m.panel.reserve() == 0 && !m.overlay.settings {
            let (x, y, w, h) = m.panel.handle();
            let ink = theme.ink;
            c.rect(x, y, w, h, theme.base);
            c.outline(x, y, w, h, ink);
            for dy in -14i32..=14 {
                c.rect(x + w / 2 - 6 + dy.abs(), y + h / 2 + dy, 4, 2, ink);
            }
        }
        let active = m.overlay.armed.or(self.plan.active.then_some(PLAN));
        m.chrome.draw(
            c,
            &m.layout,
            &m.prefs,
            &m.touch,
            m.drag.is_some(),
            active,
            matches!(self.input.mode, Mode::Place(_)),
            theme,
            zh,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_shortcuts_preserve_order_and_reject_invalid_data() {
        let mut prefs = Prefs::default();
        prefs.toggle(DEPLOY);
        prefs.toggle(TEAM_LAST);
        prefs.toggle(DEPLOY);
        assert_eq!(
            &prefs.shortcuts[..prefs.count],
            &[
                TEAM_FIRST,
                TEAM_FIRST + 1,
                SAME,
                GUARD,
                STOP,
                PLAN,
                COMBAT,
                TEAM_LAST,
                DEPLOY
            ]
        );
        assert!(prefs.valid());
        let saved = serde_json::to_vec(&prefs).unwrap();
        assert_eq!(serde_json::from_slice::<Prefs>(&saved).unwrap(), prefs);
        prefs.shortcuts[1] = prefs.shortcuts[0];
        assert!(!prefs.valid());
        prefs.count = usize::MAX;
        assert!(!prefs.valid());
    }

    #[test]
    fn existing_touch_settings_gain_a_translucent_stick_and_preserve_shortcuts() {
        let old =
            br#"{"stick":true,"dock":2,"shortcuts":[4,3,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"count":2}"#;
        let p: Prefs = serde_json::from_slice(old).unwrap();
        assert!(p.valid());
        assert_eq!(p.transparency, 50);
        assert_eq!(p.columns, 2);
        for columns in 0..=4 {
            let updated = Prefs { columns, ..p };
            assert_eq!(updated.valid(), (1..=3).contains(&columns));
            let saved = serde_json::to_vec(&updated).unwrap();
            assert_eq!(serde_json::from_slice::<Prefs>(&saved).unwrap(), updated);
        }
        assert_eq!(p.stick_position, None);
        assert_eq!(&p.shortcuts[..p.count], &[4, 3]);
        let mut c = Controls::new(p);
        let before = c.layout.handle().unwrap();
        c.drag_stick(before, Phase::Start);
        c.drag_stick((before.0 + 55, before.1 - 40), Phase::Move);
        assert_eq!(c.layout.handle(), Some((before.0 + 55, before.1 - 40)));
        c.drag_stick((0, 0), Phase::Cancel);
        assert_eq!(c.layout.handle(), Some(before));
        assert_eq!(c.prefs, p);
    }

    #[test]
    fn reflow_releases_the_handle_and_discards_only_the_pending_drag() {
        let prefs = Prefs {
            stick_position: Some([20_000, 45_000]),
            ..Prefs::default()
        };
        let mut controls = Controls::new(prefs);
        let pos = controls.layout.handle().unwrap();
        controls
            .touch
            .handle(1, Phase::Start, pos, Zone::StickHandle, 0, |_| {});
        controls.drag_stick(pos, Phase::Start);
        controls.drag_stick((pos.0 + 40, pos.1 - 40), Phase::Move);
        controls.geometry(2080);
        assert!(controls.drag.is_none());
        assert_eq!(controls.prefs, prefs);
        let mut actions = Vec::new();
        controls
            .touch
            .handle(1, Phase::End, pos, Zone::Field, 100, |a| actions.push(a));
        controls
            .touch
            .handle(2, Phase::Start, pos, Zone::Field, 110, |a| actions.push(a));
        controls
            .touch
            .handle(2, Phase::End, pos, Zone::Field, 140, |a| actions.push(a));
        assert_eq!(actions, [Action::Tap(pos, None)]);
    }

    #[test]
    fn hidden_panel_gives_the_world_its_full_width_until_video_opens() {
        let mut c = Controls::new(Prefs::default());
        let width = 2080;
        let (sidebar, open) = c.geometry(width);
        assert!(sidebar > 0);
        c.overlay.collapsed = true;
        c.overlay.map_folded = true;
        let hidden = c.geometry(width);
        assert_eq!(hidden.0, 0);
        assert_eq!(hidden.1, open);
        assert_eq!(open.0, 0);
        c.set_transmission(true);
        assert_eq!(c.geometry(width), (sidebar, open));
        c.set_transmission(false);
        assert_eq!(c.geometry(width), hidden);
        assert!(c.overlay.map_folded);
    }
}
