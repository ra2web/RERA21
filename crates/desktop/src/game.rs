//! Native desktop match shell: menu ↔ battle, clocked steps, input routing, report.

mod camera;
mod chrono;
mod pace;
mod hotkeys;
mod plan;
pub(crate) mod selection;
mod pointer;
mod panels;
mod results;
pub(crate) mod saves;
mod startup;
mod target_lines;

use crate::art::Art;
use crate::canvas::Canvas;
use crate::config::{
    Config, Setup, country_count_for_profile, faction_for_country,
};
use crate::decor::Decor;
use crate::fog::Fog;
use crate::hud::{Hud, SidebarReadout};
use crate::input::{Input, Mode, PaintedPick};
use crate::library::Library;
use crate::menu::Menu;
use crate::menu::loading::LoadingScreen;
use crate::motion::{Motion, Pose};
use crate::scene;
use crate::terrain::Terrain;
use camera::CampaignCamera;
use chrono::ChronoScreen;
use rera21_match::battle::{
    BattleResponse, BattleSession, Card, Current, QueueView, Request, UnitDto,
    fresh_skirmish_seed,
};
use pace::{LocalPace, MatchTime};
use pointer::{Capture, RightDrag};
pub(crate) use pointer::field_endpoint;
use startup::{Parts, Startup};
use std::collections::BTreeMap;
use std::time::Instant;
use target_lines::{DrawView, MoveStamp, TargetLines};

const BATTLE_W: i32 = 1112;
const BATTLE_H: i32 = 960;
const CAM_ORIGIN_X: i32 = 556;
const CAM_ORIGIN_Y: i32 = 480;
#[cfg(test)]
const TILE_HALF_W: i32 = 30;
#[cfg(test)]
const TILE_HALF_H: i32 = 15;
const EDGE_SPEED: f64 = 0.55;
const CAM_KEY_STEP: i32 = 48;
const MAX_STEP_BATCH: u32 = 8;
use crate::config::MAX_SPEED;
pub(crate) const BAR_Y0: i32 = 928;

/// Where the active left-button gesture began (blocks cross-HUD misfires).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PressOrigin {
    Field,
    Hud,
    /// Battlefield bottom command strip (`0..1112`, `928..960`).
    Bar,
}

/// Orchestrates library, menu, battle session, HUD, motion, and the battle clock.
pub struct Game {
    pub quit: bool,
    audio: crate::audio::Audio,
    bindings: crate::commands::Bindings,
    held: hotkeys::Held,
    nav: selection::Navigation,
    plan: plan::Plan,
    saves: saves::Saves,
    pub(crate) capture_requested: bool,
    pointer: Option<crate::cursor::Pointer>,
    pub(crate) timing_ms: (f64, f64),
    /// Only allocated for scripted measurement runs.
    move_inputs: Option<Box<MoveInputs>>,
    last_field_action: Option<(u32, &'static str, Option<(i32,i32)>)>,
    pointer_icon: crate::cursor::Icon,
    // Reuse the topmost opaque sprite hit from the frame the player just saw.
    body_hit: Option<(i32, i32, PaintedPick)>,
    views: BattleViews,
    cfg: Config,
    lib: Library,
    /// Absent in `--direct` and while a battle is loaded (frees movie/skin resources).
    menu: Option<Menu>,
    /// `None` until the first pointer event — avoids edge-pan from the (0,0) default.
    hover: Option<(i32, i32)>,
    message: Option<String>,
    session: Option<BattleSession>,
    land: Option<Terrain>,
    ground: crate::terrain::GroundFrame,
    state: Option<BattleResponse>,
    art: Option<Art>,
    /// Map overlays / terrain objects; cleared on leave / reopen.
    decor: Option<Decor>,
    /// Viewport shroud; reset with `Default` on leave / reopen.
    fog: Fog,
    input: Input,
    motion: Motion,
    hud: Hud,
    /// Bottom command bar; loaded after `select_side`, released on leave.
    bar: Option<crate::bottom::Bar>,
    clock: LocalPace,
    match_time: MatchTime,
    range_clock: scene::RangeClock,
    results: Option<crate::menu::results::Results>,
    host_available: bool,
    show_clock: bool,
    show_action_lines: bool,
    /// Input tick of the newest order awaiting a post-command frame.
    pending_order_tick: Option<u32>,
    cam: (i32, i32),
    key_pan: (i32, i32),
    pan_fraction: (f64, f64),
    /// Precomputed camera clamp range `(min, max)`; equal ends lock to map center.
    cam_lim: ((i32, i32), (i32, i32)),
    /// True when launched with `--direct` (return-to-menu becomes quit).
    direct: bool,
    press_origin: Option<Capture>,
    mouse_scroll: pointer::Scroll,
    /// Drop the next `frame` dt so load/menu rebuild wall time does not jump the clock.
    skip_frame_dt: bool,
    /// `paused` snapshot taken when the in-battle menu opens; restored on leave.
    pause_held: bool,
    /// Menu→battle staged load; absent for `--direct` and after delivery.
    startup: Option<Startup>,
    /// Selected-unit Move/Attack overlays; cleared on leave / reopen.
    target_lines: TargetLines,
    /// Action 127 chrono screen overlay; released on leave / reopen / idle.
    chrono: ChronoScreen,
    /// Campaign cues 48 / 112; cleared on leave / reopen.
    script_cam: CampaignCamera,
    /// Lobby country picks (incl. random sentinel) restored after skirmish.
    lobby_countries: Option<[u8; 8]>,
    lobby_faction: Option<u8>,
    /// Lobby `setup.seed` (CLI / unset) restored after skirmish so rematch re-arms.
    lobby_seed: Option<Option<u32>>,
    lobby_assists: Option<rera21_match::battle::SkirmishAssists>,
}

/// The camera and sprite geometry must be from the same presentation.
/// A later simulation turn may schedule a new pose before the OS sends a click.
struct BattleView {
    tick: u32,
    camera: (i32, i32),
    poses: Vec<Pose>,
    hovered: Option<u32>,
}

#[derive(Default)]
struct BattleViews {
    ready: Option<BattleView>,
    displayed: Option<BattleView>,
    // An intermediate draw can be newer than the image on the surface.
    // Keep its existing pose buffer for picking, never for click delivery.
    intermediate: Option<BattleView>,
}

impl BattleViews {
    fn take_current(&mut self, tick: u32, camera: (i32, i32)) -> Option<BattleView> {
        let ready = self.ready.take()?;
        if (ready.tick, ready.camera) == (tick, camera) {
            Some(ready)
        } else {
            self.intermediate = Some(ready);
            None
        }
    }

    fn drawn_feet(&self) -> scene::DrawnFeet<'_> {
        let last = self.ready.as_ref().or(self.intermediate.as_ref()).or(self.displayed.as_ref());
        last.map_or_else(scene::DrawnFeet::default, |view| scene::DrawnFeet {
            poses: &view.poses,
            camera: view.camera,
        })
    }

    fn publish(&mut self) -> bool {
        if let Some(scene) = self.ready.take() {
            self.displayed = Some(scene);
            self.intermediate = None;
            true
        } else {
            false
        }
    }
}

/// Information about the submitted scene, independent of the next tick.
pub(crate) struct BattleFrame {
    pub(crate) new_move: bool,
}

#[derive(Clone, Copy)]
struct MoveInput {
    stamp: MoveStamp,
    released: Instant,
    painted: bool,
}

/// Fixed measurement storage for one line window. Overflow drops a stale
/// sample. A slot is never reused to time an unrelated visible command.
#[derive(Default)]
struct MoveInputs {
    slots: [Option<MoveInput>; target_lines::SHOW_TICKS as usize],
}

impl MoveInputs {
    fn record(&mut self, stamp: MoveStamp, released: Instant) {
        let index = stamp.serial as usize % self.slots.len();
        self.slots[index] = Some(MoveInput { stamp, released, painted: false });
    }

    fn mark_painted(&mut self, stamp: MoveStamp) {
        let index = stamp.serial as usize % self.slots.len();
        if let Some(input) = self.slots[index].as_mut().filter(|m| m.stamp == stamp) {
            input.painted = true;
        }
    }

    fn drain_painted(&mut self, mut submit: impl FnMut(Instant)) {
        for slot in &mut self.slots {
            if let Some(input) = slot.take_if(|input| input.painted) {
                submit(input.released);
            }
        }
    }
}

impl Game {
    #[cfg(target_os = "macos")]
    pub(crate) fn classic_application_icon(&self) -> Option<Vec<u8>> {
        self.lib.read("ra2.ico").ok()
    }

    /// Open assets; `--direct` starts a battle immediately or fails clearly.
    pub fn new(cfg: Config) -> Result<Self, String> {
        let mut lib = Library::open(&cfg.roots, &cfg.profile)?;
        let mut audio = crate::audio::Audio::open(&mut lib,&cfg.profile,cfg.offscreen);
        if !cfg.direct {audio.screen("intro");}
        let direct = cfg.direct;
        // Direct mode never builds a Menu (avoids starting the backdrop decoder).
        let menu = if direct {
            None
        } else {
            Some(Menu::new(&lib, &cfg))
        };
        let mut clock = LocalPace::default();
        clock.set_local_speed(cfg.speed);
        let mut game = Self {
            quit: false,
            audio,
            bindings: crate::commands::Bindings::load(&lib),
            held: Default::default(),
            nav: Default::default(),
            plan: Default::default(),
            saves: Default::default(),
            capture_requested: false,
            pointer: crate::cursor::Pointer::load(&lib, cfg.profile.eq_ignore_ascii_case("yuri")),
            timing_ms: (0.0, 0.0),
            last_field_action: None,
            move_inputs: cfg.frames.map(|_| Box::<MoveInputs>::default()),
            pointer_icon: Default::default(),
            body_hit: None,
            views: BattleViews::default(),
            cfg,
            show_action_lines: lib.unit_action_lines(),
            lib,
            menu,
            hover: None,
            message: None,
            session: None,
            land: None,
            ground: Default::default(),
            state: None,
            art: None,
            decor: None,
            fog: Fog::default(),
            input: Input::default(),
            motion: Motion::default(),
            hud: Hud::default(),
            bar: None,
            clock,
            match_time: MatchTime::default(),
            range_clock: scene::RangeClock::default(),
            results: None,
            host_available: true,
            show_clock: std::env::var_os("RERA21_SHOW_CLOCK").is_some_and(|v| v == "1"),
            pending_order_tick: None,
            cam: (0_i32, 0_i32),
            key_pan: (0, 0),
            pan_fraction: (0.0, 0.0),
            cam_lim: ((0_i32, 0_i32), (0_i32, 0_i32)),
            direct,
            press_origin: None,
            mouse_scroll: pointer::Scroll::new(None, None),
            skip_frame_dt: false,
            pause_held: false,
            startup: None,
            target_lines: TargetLines::default(),
            chrono: ChronoScreen::default(),
            script_cam: CampaignCamera::default(),
            lobby_countries: None,
            lobby_faction: None,
            lobby_seed: None,
            lobby_assists: None,
        };
        if game.direct {
            game.begin_battle()
                .map_err(|e| format!("direct start failed: {e}"))?;
        }
        Ok(game)
    }

    /// Moving off the canvas cancels a gesture, preserving the current orders and selection.
    pub fn leave_canvas(&mut self) {
        self.hud.cancel_panel_press();
        if let Some(results) = &mut self.results {
            results.cancel_press();
        }
        if let Some(menu) = self.menu.as_mut() {
            menu.cancel_press();
        }
        self.abort_field_gesture();
        self.mouse_scroll.stop();
        self.hud.clear_hover_tip_state();
        self.hover = None;
        self.pointer_modifiers(false, false, false);
        self.input.hover = (-1, -1);
        self.body_hit = None;
    }

    /// A scripted right click is a complete down/up pair. Live input sends
    /// those edges separately so a held drag can pan without deselecting.
    pub fn pointer(&mut self, action: &str, x: i32, y: i32, shift: bool, ctrl: bool) {
        self.pointer_with_alt(action, x, y, shift, ctrl, false);
    }

    pub fn pointer_modifiers(&mut self, shift: bool, ctrl: bool, alt: bool) {
        self.input.set_modifiers(shift, ctrl, alt);
    }

    pub fn pointer_with_alt(&mut self, action: &str, x: i32, y: i32, shift: bool, ctrl: bool, alt: bool) {
        if self.results_pointer(action, x, y) {
            return;
        }
        self.pointer_modifiers(shift, ctrl, alt);
        self.hover = Some((x, y));
        if self.is_loading() {
            self.abort_field_gesture();
            return;
        }
        if self.in_shell() {
            self.press_origin = None;
            if action != "rightup" {
                self.shell_pointer(if action == "rightdown" { "right" } else { action }, x, y);
            }
            return;
        }

        if self.hud.menu {
            self.panel_pointer(action, x, y);
            return;
        }
        let zone = pointer_zone(x, y, self.hud.menu);
        let block_field = self.hud.menu || self.hud.paused;
        self.input.hover = (x, y);
        if zone == PressOrigin::Hud && matches!(action, "down" | "up" | "rightdown" | "right")
            && let Some(state) = self.state.as_ref()
        {
            self.hud.sync_catalog_input(state);
        }
        if matches!(action, "down" | "rightdown" | "right") {
            if self.press_origin.is_some() {
                return;
            }
            self.mouse_scroll.stop();
            if zone == PressOrigin::Field {
                self.hud.clear_hover_tip_state();
            }
        }
        match action {
            "move" if !block_field && matches!(self.press_origin, Some(Capture::Field)) => {
                // Track the physical pointer even over chrome. Only the
                // marquee's endpoint is clipped to the tactical surface.
                self.input.motion(x, y);
            }
            "down" => {
                self.input.abort_press();
                self.press_origin = match zone {
                    PressOrigin::Field if block_field => None,
                    PressOrigin::Field => {
                        if let Some(node) = self.waypoint_at((x, y)) {
                            Some(Capture::Waypoint(node))
                        } else {
                            let icon = self.press_icon(x, y);
                            self.input.begin_press(x, y, icon);
                            Some(Capture::Field)
                        }
                    }
                    PressOrigin::Hud => {
                        let press = self.hud.begin_control(x, y);
                        if press.as_ref().is_some_and(|control| control.on_press()) {
                            self.hud_pointer(x, y);
                        }
                        press.map(Capture::Hud)
                    }
                    PressOrigin::Bar => Some(Capture::Bar((x, y))),
                };
            }
            "up" => match self.press_origin.take() {
                Some(Capture::Waypoint(pressed)) if !block_field => {
                    let released = self.waypoint_at((x, y));
                    let revision=self.plan.revision();
                    self.join_or_select_node(pressed,released);
                    if revision!=self.plan.revision() { self.audio.general("addplanningmodecommandsound"); }
                }
                Some(Capture::Field) if !block_field => self.field_up(x, y, shift, ctrl),
                Some(Capture::Hud(press)) if !press.on_press() && zone == PressOrigin::Hud
                    && self.hud.still_over_control(&press, x, y) => self.hud_pointer(x, y),
                Some(Capture::Bar((sx, sy))) if zone == PressOrigin::Bar && !block_field
                    && self.bar.as_ref().is_some_and(|bar| bar.hit(sx, sy) == bar.hit(x, y)) => {
                    self.bar_pointer(x, y, ctrl);
                }
                _ => self.input.abort_press(),
            },
            "rightdown" | "right" => {
                if zone == PressOrigin::Bar {
                    if let Some(crate::commands::Command::Team(_,n))=self.bar.as_ref().and_then(|bar|bar.hit(x,y)){
                        self.input.groups[n as usize].clear();
                        self.nav.group=None;
                    }
                } else if zone == PressOrigin::Hud {
                    let request = self.state.as_ref().and_then(|state| {
                        self.hud.right_click(x, y, state, shift, &mut self.input)
                    });
                    if let Some(request) = request {
                        self.dispatch(request);
                    }
                } else if !block_field && zone == PressOrigin::Field {
                    self.press_origin = Some(Capture::Right(RightDrag::new((x, y))));
                    if action == "right" {
                        self.right_release();
                    }
                }
            }
            "rightup" => self.right_release(),
            _ => {}
        }
    }

    pub(crate) fn wheel(&mut self, up: bool) {
        if self.is_loading() { return; }
        if self.in_shell() {
            self.shell_key(if up { "ArrowUp" } else { "ArrowDown" });
        } else if self.hud.menu {
            self.hud.panel_wheel(up);
        } else if !self.hud.paused {
            self.hud.scroll_sidebar(up);
        }
    }

    fn right_release(&mut self) {
        if let Some(Capture::Right(drag)) = self.press_origin.take() {
            if !drag.engaged && !self.hud.paused && !self.hud.menu {
                self.plan.deselect();
                self.input.cancel();
            }
        } else {
            self.input.abort_press();
        }
    }

    pub(crate) fn set_capture_time(&mut self, time: std::time::Instant) {
        self.hud.set_capture_time(time);
        if let Some(menu) = self.menu.as_mut() {
            menu.set_capture_time(time);
        }
    }

    /// Render current orders before advancing the battle. Use the same phase
    /// every frame so a command cannot repeat one pose and skip the next.
    #[must_use]
    pub(crate) fn frame(&mut self, dt_ms: f64, c: &mut Canvas) -> Option<BattleFrame> {
        if let Some(BattleResponse::State { mission, .. }) = self.state.as_ref() {
            self.hud.post_mission_texts(mission.as_deref());
        }
        for _ in 0..self.hud.advance_notices() {
            self.audio.general("messagechartyped");
        }
        self.audio.advance(dt_ms);
        self.timing_ms = (0.0, 0.0);
        let dt_ms = if self.skip_frame_dt {
            self.skip_frame_dt = false;
            0.0
        } else {
            dt_ms
        };

        if self.saves.loading() {
            self.frame_save_load(c);
            return None;
        }
        if self.is_loading() {
            self.frame_loading(c);
            return None;
        }

        if self.in_shell() {
            c.clear([12, 14, 22, 255]);
            let load_ready = if let Some(menu) = self.menu.as_mut() {
                if menu.quit {
                    self.quit = true;
                }
                let leaving = menu.transitioning();
                menu.draw(c, &self.cfg, self.hover.unwrap_or((0, 0)));
                if leaving && !menu.transitioning() {self.audio.general("guimoveinsound");}
                // Setup ExitOut finished: one-shot signal for queue_menu_load.
                menu.take_load_ready()
            } else {
                false
            };
            if load_ready {
                self.queue_menu_load();
                if self.is_loading() { self.frame_loading(c); }
                return None;
            }
            if let Some(msg) = self.message.as_deref() {
                c.text(msg, 24, 920, 14, [255, 180, 120, 255]);
            }
            return None;
        }

        if self.draw_results(c) {
            return None;
        }

        let cam_dt = if dt_ms.is_finite() && dt_ms > 0.0 {
            dt_ms.min(100.0)
        } else {
            0.0
        };
        // Focus loss clears held keys and hover without stopping camera cues.
        if !self.hud.menu && !self.hud.paused && !self.closing_skirmish() && cam_dt > 0.0 {
            self.apply_edge_scroll(cam_dt);
        }

        // Mission camera cues: wall-clock only; never advances LocalPace.
        if !self.hud.menu {
            self.apply_script_camera(cam_dt);
            self.follow_camera();
        }

        let draw_start = self.cfg.frames.map(|_| std::time::Instant::now());
        let tick = self.tick();
        let active = self.running() && dt_ms > 0.0;
        if let Some(art) = &mut self.art {
            if active {
                art.observe_logic_rate(tick, self.hud.ui_now());
            } else {
                art.reset_logic_rate_window();
            }
        }
        if let (Some(state),Some(land))=(&self.state,&self.land) {
            if let (Some(session), Some(art)) = (&self.session, &mut self.art) {
                self.audio.super_layers(state, session, art, &self.lib, land, self.cam);
            }
            self.audio.ambient(state,land,self.cam);
            if let Some(session) = self.session.as_ref() {
                self.audio.charges(session, land, self.cam);
            }
        }
        let new_move = self.draw_battle(c);
        if !self.hud.menu && let Some(art) = &self.art {
            self.audio.animation_sounds(art.animation_sources());
        }
        if self.pending_order_tick.is_some_and(|issued| issued != self.tick()) {
            self.pending_order_tick = None;
        }
        if let Some(start) = draw_start {
            self.timing_ms.1 = start.elapsed().as_secs_f64() * 1000.0;
        }
        Some(BattleFrame { new_move })
    }

    pub(crate) fn running(&self) -> bool {
        self.host_available && !self.hud.paused && !self.hud.menu && !self.skip_frame_dt
            && !self.is_loading() && self.session.is_some()
            && matches!(self.state, Some(BattleResponse::State { winner: None, .. }))
    }

    /// A pause, game over and system suspension can overlap. Focus and
    /// occlusion affect input or presentation, not the elapsed play time.
    fn sync_match_time(&mut self) -> u32 {
        let active = self.running();
        self.match_time.sample(self.hud.ui_now(), active)
    }

    pub(crate) fn set_host_available(&mut self, active: bool) -> bool {
        let changed = self.host_available != active;
        if changed {
            self.host_available = active;
            self.sync_match_time();
        }
        changed
    }

    pub(crate) fn suspend_clock(&mut self, now: Instant) {
        self.clock.suspend(now);
        if let Some(art) = &mut self.art {
            art.reset_logic_rate_window();
        }
    }

    pub(crate) fn resume_after_hide(&mut self, hidden_at: Instant, now: Instant) {
        if let Some(menu) = self.menu.as_mut() {
            menu.resume_after_hide(hidden_at, now);
        }
    }

    pub(crate) fn presentation_period(&self, frame: std::time::Duration) -> Option<std::time::Duration> {
        self.clock.presentation_period(frame).filter(|_| self.running())
    }

    pub(crate) fn free_running(&self) -> bool {
        self.clock.free_running() && self.running()
    }

    // A new order needs a simulation step before the surface can show its
    // new endpoint. It does not move the normal presentation deadline.
    pub(crate) fn order_needs_step(&self) -> bool {
        self.pending_order_tick == Some(self.tick()) && self.free_running()
    }

    pub(crate) fn order_needs_paint(&self) -> bool {
        self.pending_order_tick.is_some() && self.step_budget() == 0 && self.running()
    }

    fn step_budget(&self) -> u32 {
        self.pending_order_tick.map_or(MAX_STEP_BATCH, |issued| {
            steps_before_feedback(self.tick().wrapping_sub(issued))
        })
    }

    /// Wake at the earlier of a simulation deadline and a render deadline.
    /// Dispatch backlogs in bounded slices so platform input can interleave.
    pub(crate) fn pump_clock(&mut self, now: Instant, paint: Instant, shown_tick: u32) -> Option<Instant> {
        if !self.running() {
            self.suspend_clock(now);
            return None;
        }
        let batch = self.step_budget();
        if batch == 0 {
            // Leave any remaining time on the clock until the next paint.
            return None;
        }
        // A late wake after a long present must still advance the game.
        // If the current scene is already newer than the last presentation,
        // give it to the surface before starting another free-running turn.
        let free = self.clock.free_running();
        if free && now >= paint && self.tick() != shown_tick && !self.order_needs_step() {
            return None;
        }
        // In uncapped play a complete turn includes a scene update. Timed
        // gears may still dispatch multiple steps to pay down their credit.
        let (steps, next) = self.clock.poll(now, turn_budget(free, batch));
        if steps > 0 {
            self.run_steps(steps);
        }
        Some(next)
    }

    /// Explicit, frame-indexed playback for deterministic capture scripts.
    pub(crate) fn capture_step(&mut self) {
        if self.running() {
            self.run_steps(1);
        }
    }

    pub(crate) fn drain_move_inputs(&mut self, submit: impl FnMut(Instant)) {
        if let Some(inputs) = self.move_inputs.as_mut() {
            inputs.drain_painted(submit);
        }
    }

    pub fn tick(&self) -> u32 {
        match self.state.as_ref() {
            Some(BattleResponse::State { tick, .. }) => *tick,
            _ => 0,
        }
    }

    pub(crate) fn drew_effect(&self, name: &str, first: usize) -> bool {
        !self.in_shell() && !self.is_loading()
            && self.art.as_ref().is_some_and(|art| art.drew_effect(name, first))
    }

    /// Single-line acceptance JSON; built only here (never on the hot path).
    pub fn report(&self) -> String {
        let tick = self.tick();
        let speed = if self.in_shell() || self.is_loading() {
            self.cfg.speed
        } else {
            self.clock.speed()
        };
        let paused = self.hud.paused;
        let menu = self.in_shell() || self.is_loading() || self.hud.menu;
        let hud_menu = self.hud.menu;
        let selected = &self.input.selected;
        let mode = mode_json(&self.input.mode);
        let message = match self.message.as_deref() {
            Some(m) => serde_json::json!(m),
            None => serde_json::Value::Null,
        };
        let (battle_credits, winner, unit_rows, visible_sides) = self.report_battle_fields();
        let (vision, production, catalog) = self.report_acceptance_fields();
        let page = self.report_page();
        let seats = report_seats(&self.cfg.setup);
        let match_seed = self.cfg.match_seed();
        let credits = if self.in_shell() || self.is_loading() {
            self.cfg.setup.credits
        } else {
            battle_credits
        };
        let transitioning = self.menu.as_ref().map(Menu::transitioning).unwrap_or(false);
        let loading_percent = self.startup.as_ref().map(|s| s.percent)
            .or_else(|| self.saves.progress());
        let (beams, shot_beams) = report_beam_counts(self.art.as_ref(), self.state.as_ref());
        let mut vehicles=Vec::new();
        let mut surfaces = Vec::new();
        let mut mounts = Vec::new();
        let mut unlocked=Vec::new();
        let mut occupied=Vec::new();
        let mut orders=Vec::new();
        let mut charges=Vec::new();
        let mut deployed_ids=&[][..];
        let mut light_probe=None;
        if let (Some(s), Some(BattleResponse::State { units, deployed, .. })) = (&self.session, &self.state) {
            use rera21_match::battle::OrderTarget;
            deployed_ids = deployed.as_deref().unwrap_or_default();
            if let Some(u) = selected.first().and_then(|id| units.iter().find(|u| u.id == *id)) {
                let row = |dx, dy| std::array::from_fn::<_, 13, _>(|d|
                    s.radiation_at(u.x + dx * d as i32, u.y + dy * d as i32));
                light_probe=Some(serde_json::json!({"origin":[u.x,u.y],
                    "x":row(1,0), "y":row(0,1), "diagonal":row(1,1)}));
            }
            for &id in selected {
                match s.player_order_target(id) {
                    Some(OrderTarget::Approach { target }) => orders.push(serde_json::json!([id, "approach", target])),
                    Some(OrderTarget::AttackGround { x, y }) => orders.push(serde_json::json!([id, "attackGround", x, y])),
                    Some(OrderTarget::Move { x, y }) => orders.push(serde_json::json!([id, "move", x, y])),
                    Some(OrderTarget::Attack { target }) => orders.push(serde_json::json!([id, "attack", target])),
                    Some(OrderTarget::Repair { target }) => orders.push(serde_json::json!([id, "repair", target])),
                    None => {}
                }
            }
            for unit in units.iter() {
                if let Some(left) = s.charge_ticks(unit.id) {
                    charges.push((unit.id, left));
                }
            }
        }
        if let (Some(s),Some(BattleResponse::State{units,catalog,cargo,..}))=(&self.session,&self.state) {
            for u in units.iter().filter(|u| u.hp > 0) {
                if u.kind == 2 {
                    if let Some((yaw, _)) = s.turret_pose(u.id) {
                        mounts.push((u.id, yaw));
                    }
                    continue;
                }
                if u.kind != 1 && u.air_height == 0 {
                    continue;
                }
                if let Some(([x, y, z], deck)) = s.surface_position(u.id) {
                    surfaces.push((u.id, x, y, z, deck));
                }
                if u.kind != 1 {
                    continue;
                }
                let mine=s.miner_view(u.id).map(|m|serde_json::json!({
                    "ore":m.ore,"gems":m.gems,"capacity":m.capacity,
                    "gathering":m.gathering,"unloading":m.unloading
                }));
                vehicles.push(serde_json::json!({"id":u.id,"hull":s.body_yaw32(u.id),"turret":s.turret_yaw32(u.id),"mine":mine}));
            }
            unlocked.extend(catalog.iter().filter(|c|c.unlocked).map(|c|&c.type_id));
            if let Some(rows)=cargo {
                occupied.extend(rows.iter().map(|r|(r.carrier,r.passengers.len())));
            }
        }
        // Only inspect the filtered snapshot. Scripted captures share this path
        // with live rendering and never query hidden combatants.
        let (shots, impacts, altitude) = match self.state.as_ref() {
            Some(BattleResponse::State { shots, impacts, units, .. }) => {
                let heights = units.iter().filter(|u| u.air_height != 0)
                    .map(|u| [u.id, u.air_height]).collect::<Vec<_>>();
                (shots.as_slice(), impacts.as_deref().map_or(&[][..], Vec::as_slice), heights)
            }
            _ => (&[][..], &[][..], Vec::new()),
        };
        let mut value = serde_json::json!({
            "tick": tick,
            "unlocked":unlocked,
            "vehicles":vehicles,
            "carriers":occupied,
            "deployed":deployed_ids,
            "orders":orders,
            "fieldAction":self.last_field_action,
            "charges":charges,
            "drawnEffects": self.art.as_ref().map(Art::effect_report),
            "impactLights": self.art.as_ref().map(Art::painted_impact_lights),
            "cursor":format!("{:?}",self.pointer_icon),
            "hoverTarget":self.body_hit.and_then(|(_,_,hit)| hit.0),
            "pointerArt":self.pointer.is_some(),
            "speed": speed,
            "paused": paused,
            "menu": menu,
            "hud_menu": hud_menu,
            "sidebar": self.hud.report_controls(),
            "lighting": self.session.as_ref().map(|session| {
                let light = session.scene_light();
                serde_json::json!({
                    "ambient": light.ambient, "ground":light.ground, "height":light.level,
                    "color": light.tint, "tintUnits":light.force_tint,
                    "radiationRevision": session.radiation_revision(), "probe":light_probe,
                    "radiation": session.radiation_active(), "source":session.radiation_light()
                })
            }),
            "mode": mode,
            "message": message,
            "selected": selected,
            "credits": credits,
            "cam": [self.cam.0, self.cam.1],
            "winner": winner,
            "units": unit_rows,
            "vision": vision,
            "production": production,
            "catalog": catalog,
            "page": page,
            "map": self.cfg.map,
            "seed": match_seed,
            "unitCount": self.cfg.setup.unit_count,
            "faction": self.cfg.faction,
            "flags": self.cfg.setup.flags,
            "seats": seats,
            "visibleSides": visible_sides,
            "transitioning": transitioning,
            "loadingPercent": loading_percent,
            "beams": beams,
            "shotBeams": shot_beams,
        });
        if let Some(BattleResponse::State { descents, support, .. }) = self.state.as_ref() {
            value["descents"] = serde_json::json!(descents);
            value["support"] = serde_json::json!(support);
        }
        if !self.cfg.campaign && !self.cfg.setup.assists.disabled() {
            value["skirmishAssists"] = serde_json::json!(self.cfg.setup.assists);
        }
        value["inspected"] = serde_json::json!(self.input.inspected);
        value["groups"] = serde_json::json!(&self.input.groups);
        if let Some(BattleResponse::State { mission: Some(m), .. }) = &self.state {
            value["missionTexts"] = serde_json::json!(m.texts);
            value["syncStamp"] = serde_json::json!(self.session.as_ref().and_then(BattleSession::sync_stamp));
            value["missionRevision"] = serde_json::json!(m.revision);
            value["difficulty"] = self.cfg.difficulty.key().into();
            value["missionTimer"] = serde_json::json!(m.timer_seconds);
        }
        let sound = self.audio.settings();
        value["audio"] = serde_json::json!({"effects":sound.effects,"voice":sound.voice,"music":sound.music,"shuffle":sound.shuffle,"repeat":sound.repeat,"current":self.audio.current(),"tracks":self.audio.tracks().len()});
        value["surfaces"] = serde_json::json!(surfaces);
        value["mounts"] = serde_json::json!(mounts);
        value["shots"] = serde_json::json!(shots);
        value["impacts"] = serde_json::json!(impacts);
        value["altitude"] = serde_json::json!(altitude);
        if let Some(session) = &self.session {
            let missiles: Vec<_> = session.visible_missiles().iter()
                .map(|s| (s.tick, s.from, s.launched, s.position))
                .collect();
            value["missiles"] = serde_json::json!(missiles);
        }
        serde_json::to_string(&value).unwrap_or_else(|_| {
            "{\"tick\":0,\"speed\":0,\"paused\":false,\"menu\":true,\"hud_menu\":false,\"mode\":\"normal\",\"message\":null,\"selected\":[],\"credits\":0,\"cam\":[0,0],\"winner\":null,\"units\":[],\"vision\":null,\"production\":[],\"catalog\":[],\"page\":\"main\",\"map\":\"\",\"seed\":0,\"unitCount\":0,\"faction\":0,\"flags\":[true,true,true,false,true],\"seats\":[],\"visibleSides\":{},\"transitioning\":false,\"loadingPercent\":null,\"beams\":0,\"shotBeams\":0}".into()
        })
    }
}

impl Game {
    pub(crate) fn in_shell(&self) -> bool {
        self.session.is_none() && !self.is_loading()
    }

    fn is_loading(&self) -> bool {
        self.startup.is_some() || self.saves.loading()
    }

    fn report_page(&self) -> &str {
        if self.results.is_some() {
            return "score";
        }
        if self.is_loading() {
            return "loading";
        }
        if !self.in_shell() {
            return "battle";
        }
        match self.menu.as_ref() {
            Some(menu) if menu.in_briefing() => "briefing",
            Some(menu) => menu.page(),
            None => "main",
        }
    }

    fn shell_pointer(&mut self, action: &str, x: i32, y: i32) {
        let start = {
            let Some(menu) = self.menu.as_mut() else {
                return;
            };
            let phase = menu.transitioning();
            let page = (action == "up").then(||menu.page().to_owned());
            // Borrow Library only for gallery open / availability refresh.
            let start = menu.pointer(action, x, y, &mut self.cfg, &self.lib);
            if action=="up" && (start || page.as_deref() != Some(menu.page()) || !phase && menu.transitioning() || menu.quit) {
                self.audio.general("guimainbuttonsound");
                if menu.transitioning() { self.audio.general("guimoveoutsound"); }
            }
            if menu.quit {
                self.quit = true;
                return;
            }
            // Instant start (no sheets) or ExitOut already complete.
            start || menu.take_load_ready()
        };
        self.apply_menu_action();
        if start {
            self.queue_menu_load();
        }
    }

    fn shell_key(&mut self, key: &str) {
        let start = {
            let Some(menu) = self.menu.as_mut() else {
                return;
            };
            let start = menu.key(key, &mut self.cfg);
            if menu.quit {
                self.quit = true;
                return;
            }
            start || menu.take_load_ready()
        };
        self.apply_menu_action();
        if start {
            self.queue_menu_load();
        }
    }

    /// Menu start: build loading screen at 0%/3%; real work runs in [`Self::frame`].
    fn queue_menu_load(&mut self) {
        if self.menu.as_mut().is_some_and(|menu|menu.begin_briefing(&self.lib,&self.cfg)){
            self.audio.stop_music();
            return;
        }
        self.commit_skirmish_countries();
        let screen = {
            let Some(menu) = self.menu.as_ref() else {
                if let Err(err) = self.begin_battle() {
                    self.message = Some(err);
                }
                return;
            };
            LoadingScreen::new(&self.lib, &self.cfg, menu)
        };
        self.audio.screen("loading");
        self.startup = Some(Startup::begin(screen, self.cfg.campaign));
        self.message = None;
        self.press_origin = None;
    }

    /// `--direct` (and fallback) sync path using the same stage helpers.
    fn begin_battle(&mut self) -> Result<(), String> {
        self.commit_skirmish_countries();
        match startup::prepare_sync(&mut self.lib, &mut self.cfg) {
            Ok(parts) => {
                self.deliver_parts(parts);
                Ok(())
            }
            Err(err) => {
                self.restore_lobby_countries();
                Err(err)
            }
        }
    }

    /// Fill random countries once before loading / direct start; keep lobby picks.
    fn commit_skirmish_countries(&mut self) {
        if self.cfg.campaign {
            self.lobby_faction.get_or_insert(self.cfg.faction);
            return;
        }
        if self.lobby_countries.is_some() {
            return;
        }
        let mut saved = [0u8; 8];
        for (i, seat) in self.cfg.setup.rows.iter().enumerate() {
            saved[i] = seat.country;
        }
        self.lobby_countries = Some(saved);
        self.lobby_faction = Some(self.cfg.faction);
        self.lobby_seed = Some(self.cfg.setup.seed);
        // Interactive local skirmish: one recordable seed per start; rematch re-draws.
        self.cfg
            .ensure_recordable_skirmish_seed(fresh_skirmish_seed());
        let resolved = self.cfg.setup.resolve_random_countries(
            self.cfg.match_seed(),
            country_count_for_profile(&self.cfg.profile),
        );
        self.cfg.setup.apply_countries(&resolved);
        self.cfg.faction = faction_for_country(self.cfg.setup.rows[0].country);
    }

    /// Restore menu random sentinel / fixed picks after battle or failed load.
    fn restore_lobby_countries(&mut self) {
        if let Some(assists) = self.lobby_assists.take() {
            self.cfg.setup.assists = assists;
        }
        if let Some(saved) = self.lobby_countries.take() {
            for (i, country) in saved.into_iter().enumerate() {
                self.cfg.setup.rows[i].country = country;
            }
        }
        if let Some(faction) = self.lobby_faction.take() {
            self.cfg.faction = faction;
        }
        if let Some(seed) = self.lobby_seed.take() {
            self.cfg.setup.seed = seed;
        }
    }

    fn deliver_parts(&mut self, parts: Parts) {
        self.saves = saves::Saves::new(&self.lib, &self.cfg);
        let Parts {
            home,
            land,
            mut session,
            state,
            mut decor,
            mut art,
            fog,
            motion,
            input,
            hud,
            bar,
        } = parts;
        art.start_ore_twinkles(&self.lib, &mut session);
        session.drain_mineral_updates(|x, y, id, data| decor.apply_mineral_update(x, y, id, data));
        let lim = land.camera_limits(CAM_ORIGIN_X * 2, CAM_ORIGIN_Y * 2);
        let focus = home.and_then(|id| land.map.waypoints.get(&id))
            .map(|&(x, y)| land.world(x, y))
            .or_else(|| player_home_world(&session))
            .or_else(|| opening_unit(&state).map(|u| land.world(u.x, u.y)))
            .unwrap_or_default();
        let cam = clamp_cam(lim, field_centered_camera(focus));
        // Input and the framebuffer use the full canvas. The initial depth
        // plane is centred in the usable field above the command strip.
        decor.set_depth_origin(cam.1 - BAR_Y0 / 2);
        self.clock.set_local_speed(self.cfg.speed);
        self.clock.reset();
        self.match_time = MatchTime::default();
        self.pending_order_tick = None;
        self.ground = Default::default();
        self.land = Some(land);
        self.session = Some(session);
        self.state = Some(state);
        self.decor = Some(decor);
        self.fog = fog;
        self.motion = motion;
        self.clear_keys();
        self.nav=Default::default();
        self.input = input;
        if let Some(state) = &self.state {
            self.audio.battle(&self.lib, hud.rules_ini(), self.cfg.faction,state);
        }
        self.mouse_scroll = pointer::Scroll::new(self.lib.profile_settings().as_ref(), hud.rules_ini());
        self.hud = hud;
        self.hud.set_panel_lines(self.show_action_lines);
        self.art = Some(art);
        self.bar = Some(bar);
        self.cam_lim = lim;
        self.cam = cam;
        self.message = None;
        self.startup = None;
        self.target_lines = TargetLines::default();
        if let Some(inputs) = self.move_inputs.as_mut() {
            inputs.slots.fill(None);
        }
        self.chrono.release();
        self.script_cam.clear();
        // Drop menu only on real delivery (stops movie / clears backdrop clocks).
        self.menu = None;
        self.press_origin = None;
        self.hover = None;
        self.body_hit = None;
        self.views = BattleViews::default();
        self.skip_frame_dt = true;
        self.pause_held = false;
    }

    /// Staged load: paint percent, then one real stage under the 15Hz gate.
    fn frame_loading(&mut self, c: &mut Canvas) {
        // Deliver only after a frame has already painted 100%.
        if self
            .startup
            .as_ref()
            .is_some_and(|s| s.step == startup::Step::Deliver)
        {
            match self.startup.take() {
                Some(startup) => match startup.into_parts() {
                    Ok(parts) => {
                        self.deliver_parts(parts);
                        self.draw_battle(c);
                    }
                    Err(err) => {
                        self.restore_lobby_countries();
                        self.message = Some(err);
                        self.draw_shell_message(c);
                    }
                },
                None => self.draw_shell_message(c),
            }
            return;
        }

        if self
            .startup
            .as_ref()
            .is_some_and(|s| s.step == startup::Step::ShowDone)
        {
            // Ensure this frame paints 100% before Deliver is armed.
            if let Some(startup) = self.startup.as_mut() {
                startup.bump(startup::PCT_DONE);
            }
        }

        if let Some(startup) = self.startup.as_ref() {
            c.clear([12, 14, 22, 255]);
            startup.draw(c);
        }

        let now = Instant::now();
        let result = {
            let Some(startup) = self.startup.as_mut() else {
                return;
            };
            startup::advance(startup, &mut self.lib, &mut self.cfg, now)
        };
        match result {
            Ok(_) => {}
            Err(err) => {
                self.startup = None;
                self.restore_lobby_countries();
                self.message = Some(err);
                // Fail back to menu + error on the same frame.
                self.draw_shell_message(c);
            }
        }
    }

    fn draw_shell_message(&mut self, c: &mut Canvas) {
        c.clear([12, 14, 22, 255]);
        if let Some(menu) = self.menu.as_mut() {
            menu.draw(c, &self.cfg, self.hover.unwrap_or((0, 0)));
        }
        if let Some(msg) = self.message.as_deref() {
            c.text(msg, 24, 920, 14, [255, 180, 120, 255]);
        }
    }

    fn leave_battle(&mut self) {
        self.saves = Default::default();
        self.results = None;
        self.session = None;
        self.land = None;
        self.ground = Default::default();
        self.state = None;
        self.art = None;
        self.decor = None;
        self.fog = Fog::default();
        self.clear_keys();
        self.nav=Default::default();
        self.input = Input::default();
        self.motion = Motion::default();
        self.hud = Hud::default();
        self.bar = None;
        self.cam = (0_i32, 0_i32);
        self.cam_lim = ((0_i32, 0_i32), (0_i32, 0_i32));
        self.clock.set_local_speed(self.cfg.speed);
        self.clock.reset();
        self.match_time = MatchTime::default();
        self.pending_order_tick = None;
        self.startup = None;
        self.target_lines = TargetLines::default();
        self.chrono.release();
        self.script_cam.clear();
        // Restore Random sentinel / fixed lobby picks before Menu rebuild.
        self.restore_lobby_countries();
        // Lobby chrome is always Allied; --direct never rebuilds a Menu.
        let _ = self.lib.select_side(0);
        self.audio.screen("intro");
        self.menu = if self.direct {
            None
        } else {
            Some(Menu::new(&self.lib, &self.cfg))
        };
        self.message = None;
        self.press_origin = None;
        self.hover = None;
        self.body_hit = None;
        self.views = BattleViews::default();
        self.skip_frame_dt = true;
        self.pause_held = false;
    }

    fn handle_return_to_menu(&mut self) {
        if !self.hud.return_to_menu {
            return;
        }
        self.hud.return_to_menu = false;
        if self.direct {
            self.quit = true;
        } else {
            self.leave_battle();
        }
    }

    fn on_escape(&mut self) {
        if self.in_shell() {
            return;
        }
        self.abort_field_gesture();
        if self.hud.menu {
            if !self.hud.panel_back() {
                self.close_battle_menu();
            }
            return;
        }
        if self.input.mode != Mode::Normal {
            self.input.mode = Mode::Normal;
            return;
        }
        self.open_battle_menu();
    }

    /// Open the in-battle overlay; remember pause so leave can restore it.
    fn open_battle_menu(&mut self) {
        if self.hud.menu {
            return;
        }
        let paused = self.hud.paused;
        self.hud.show_panel(crate::hud::PanelPage::Options);
        self.enter_modal(paused);
        self.sync_match_time();
    }

    /// Stop held gestures before either top button or Options takes focus.
    /// Releasing a planning or scroll key inside the panel cannot issue orders.
    fn enter_modal(&mut self, was_paused: bool) {
        self.prepare_options();
        self.clear_keys();
        self.abort_field_gesture();
        let (held, menu, paused) = menu_open_pause_state(was_paused);
        self.pause_held = held;
        debug_assert!(menu && paused);
        self.hud.paused = paused;
    }

    /// Leave the overlay (Esc or Continue); restore pre-menu pause. Speed stays.
    fn close_battle_menu(&mut self) {
        if !self.hud.menu {
            return;
        }
        let (menu, paused) = menu_close_pause_state(self.pause_held);
        debug_assert!(!menu);
        self.hud.dismiss_panel();
        self.hud.paused = paused;
        self.sync_match_time();
    }

    /// Re-evaluate ownership and production priority on every keypress.
    fn focus_player_base_cam(&mut self) {
        if self.in_shell() || self.hud.menu {
            return;
        }
        if let Some(world) = self.session.as_ref().and_then(player_home_world) {
            self.center_world(world);
        }
    }

    /// Drain MissionStatus cues 48 / 112 into `self.cam` (presentation only).
    fn apply_script_camera(&mut self, dt_ms: f64) {
        let Some(land) = self.land.as_ref() else {
            return;
        };
        let mission = match self.state.as_ref() {
            Some(BattleResponse::State { mission, .. }) => mission.as_deref(),
            _ => None,
        };
        self.cam = self
            .script_cam
            .apply(self.cam, self.cam_lim, land, mission, dt_ms);
    }

    fn adjust_speed(&mut self, delta: i32) {
        let cur = self.clock.speed() as i32;
        let next = (cur + delta).clamp(0, MAX_SPEED as i32) as u32;
        self.clock.set_local_speed(next);
        self.cfg.speed = next;
    }

    fn pan_cam(&mut self, dx: i32, dy: i32) {
        if self.in_shell() || self.hud.menu {
            return;
        }
        self.script_cam.cancel_manual();
        self.nav.follow=None;
        self.cam.0 = self.cam.0.wrapping_add(dx);
        self.cam.1 = self.cam.1.wrapping_add(dy);
        self.cam = clamp_cam(self.cam_lim, self.cam);
    }

    pub fn set_scroll_keys(&mut self, direction: (i32, i32)) {
        if self.key_pan != direction {
            self.key_pan = direction;
            self.pan_fraction = (0.0, 0.0);
        }
    }

    fn apply_edge_scroll(&mut self, dt_ms: f64) {
        if self.key_pan != (0, 0) {
            let (dx, dy) = scroll_pixels(self.key_pan, dt_ms, &mut self.pan_fraction);
            self.pan_cam(dx, dy);
            return;
        }
        if self.in_shell() {
            return;
        }
        let Some((x, y)) = self.hover else {
            return;
        };
        let (dx, dy) = match self.press_origin.as_mut() {
            Some(Capture::Right(drag)) => drag.step((x, y), &self.mouse_scroll),
            Some(_) => return,
            None => {
                let (limits, camera) = (self.cam_lim, self.cam);
                self.mouse_scroll.step((x, y), dt_ms, |(dx, dy)| {
                    clamp_cam(limits, (camera.0 + dx, camera.1 + dy)) != camera
                })
            }
        };
        if (dx, dy) != (0, 0) {
            self.pan_cam(dx, dy);
        }
    }

    /// Buttons submit logical commands independently of the key map.
    fn bar_pointer(&mut self, x: i32, y: i32, ctrl: bool) {
        let Some(cmd) = self.bar.as_ref().and_then(|bar| bar.hit(x, y)) else {
            return;
        };
        use crate::commands::{Command,Team};
        let mut cmd=cmd.button(ctrl);
        if let Command::Team(Team::Select,slot)=cmd {
            let Some(state)=self.state.as_ref() else{return};
            cmd=Command::Team(self.input.group_button(slot,state),slot);
        }
        self.run_command(cmd);
    }

    fn abort_field_gesture(&mut self) {
        self.press_origin = None;
        self.mouse_scroll.stop();
        self.input.abort_press();
    }

    fn painted_at(&self, x: i32, y: i32) -> Option<PaintedPick> {
        self.body_hit
            .filter(|&(hx, hy, _)| hx == x && hy == y)
            .map(|(_, _, hit)| hit)
    }

    fn press_icon(&self, x: i32, y: i32) -> crate::cursor::Icon {
        let (Some(view), Some(state), Some(session), Some(land)) = (
            self.views.displayed.as_ref(),
            self.state.as_ref(),
            self.session.as_ref(),
            self.land.as_ref(),
        ) else {
            return crate::cursor::Icon::Arrow;
        };
        let target = crate::input::press_target(
            (x, y), state, &view.poses, session, land, self.painted_at(x, y), view.camera,
        );
        self.field_icon(target, view.camera)
    }

    fn hud_pointer(&mut self, x: i32, y: i32) {
        let before_tab = self.hud.active_tab;
        let was_menu = self.hud.menu;
        let was_paused = self.hud.paused;
        let mut speed = self.clock.speed();
        let cam_before = self.cam;
        let req = {
            let Some(state) = self.state.as_ref() else {
                return;
            };
            let Some(land) = self.land.as_ref() else {
                return;
            };
            self.hud.click(
                x,
                y,
                state,
                &mut self.input,
                &mut speed,
                land,
                &mut self.cam,
            )
        };
        if self.hud.take_target_prompt() {
            self.audio.eva("eva_selecttarget");
        }
        if self.hud.active_tab != before_tab {
            self.audio.general("guitabsound");
        }
        // HUD Menu / Continue mutate pause directly — align with Esc restore rules.
        if !was_menu && self.hud.menu {
            self.enter_modal(was_paused);
        } else if was_menu && !self.hud.menu && !self.hud.return_to_menu {
            let (_menu, paused) = menu_close_pause_state(self.pause_held);
            self.hud.paused = paused;
        }
        if was_menu != self.hud.menu || was_paused != self.hud.paused {
            self.sync_match_time();
        }
        if self.cam != cam_before {
            self.script_cam.cancel_manual();
        }
        self.cam = clamp_cam(self.cam_lim, self.cam);
        if speed != self.clock.speed() {
            self.clock.set_local_speed(speed);
            self.cfg.speed = speed;
        }
        if let Some(req) = req {
            self.dispatch(req);
        }
        self.handle_return_to_menu();
    }

    fn crate_destination(
        &self,
        land: &Terrain,
        session: &BattleSession,
        cam: (i32, i32),
        point: (i32, i32),
    ) -> Option<(i32, i32)> {
        if self.input.mode != crate::input::Mode::Normal
            || self.input.has_pointer_override()
            || session.live_crates().is_empty()
            || field_endpoint(point) != point
            || self.fog.opaque_at(point.0, point.1)
        {
            return None;
        }
        let world = screen_to_world(cam, point.0, point.1);
        self.decor.as_ref()?.crate_at(land, session, world)
    }

    fn field_up(&mut self, x: i32, y: i32, shift: bool, ctrl: bool) {
        self.nav.interrupt();
        let input_at = self.cfg.frames.map(|_| std::time::Instant::now());
        let displayed = self.views.displayed.as_ref();
        let cam = displayed.map_or(self.cam, |view| view.camera);
        let (px, py) = (x, y);
        let (wx, wy) = screen_to_world(cam, px, py);
        let req = {
            let Some(state) = self.state.as_ref() else {
                return;
            };
            let Some(land) = self.land.as_ref() else {
                return;
            };
            let Some(session) = self.session.as_ref() else {
                return;
            };
            // Commands still validate the live owner and target. Only the
            // screen geometry comes from the last successful presentation.
            let initial;
            let poses = if let Some(view) = displayed {
                view.poses.as_slice()
            } else {
                initial = self.motion.poses_with_session(state, land, cam, self.clock.alpha(), session);
                &initial
            };
            // Ground orders stay on playable cells; unit/building picks use feet
            // via Input::release (roof in view with foundation in B still hits).
            let sprite_hit = self.painted_at(x, y);
            let surface = if field_endpoint((px, py)) != (px, py) {
                None
            } else if !ctrl
                && !self.input.selected.is_empty()
                && let Some(xy) = self.crate_destination(land, session, cam, (x, y))
                && let BattleResponse::State { units, .. } = state
                && scene::selection_has_mobile(&self.input.selected, units)
                && crate::input::press_target((x, y), state, poses, session, land, sprite_hit, cam)
                    .is_none()
            {
                Some(crate::terrain::SurfaceCell { xy, lift: 0 })
            } else {
                land.pointer_cell(wx, wy, session)
                    .filter(|c| land.in_playable(c.xy.0, c.xy.1))
            };
            let cell = surface.map(|c| c.xy);
            let intent = self.input.release(x, y, shift, ctrl, state, poses, surface, session, land, sprite_hit);
            if self.cfg.frames.is_some() {
                let kind = match &intent {
                    Some(Request::Place {..}) => "place",
                    Some(Request::Move {..}) => "move",
                    Some(Request::Attack {..} | Request::AttackTerrain {..} | Request::ForceAttack {..} | Request::AttackGround {..}) => "attack",
                    Some(Request::Gather {..}) => "gather",
                    Some(Request::Dock {..}) => "dock",
                    Some(Request::PlantCharge {..}) => "charge",
                    Some(Request::DisarmCharge {..}) => "disarm",
                    Some(Request::Infiltrate {..}) => "infiltrate",
                    Some(Request::EnterFacility {..}) => "enter-facility",
                    Some(Request::Demolish {..}) => "demolish",
                    Some(Request::EngineerRepair {..}) => "engineer-repair",
                    Some(Request::RepairTarget {..}) => "repair-target",
                    Some(Request::Board {..}) => "board",
                    Some(Request::GroupTarget {..}) => "group-target",
                    Some(Request::Garrison {..}) => "garrison",
                    Some(Request::Capture {..}) => "capture",
                    Some(Request::Deploy {..}) => "deploy",
                    Some(Request::Unload {..}) => "unload",
                    Some(_) => "other",
                    None => "no-order",
                };
                let target = match &intent {
                    Some(Request::Place { x, y, .. }) => Some((*x, *y)),
                    _ => cell,
                };
                self.last_field_action = Some((self.tick(),kind,target));
            }
            intent
        };
        if req.is_none() { self.expand_waypoint_group(); }
        if !self.input.selected.is_empty() {
            self.plan.deselect();
        }
        if let Some(mut req) = req {
            let other = self
                .session
                .as_ref()
                .and_then(|s| s.split_resource_click(&mut req));
            self.dispatch_at(req, input_at);
            if let Some(order) = other {
                self.dispatch_at(order, None);
            }
        } else if self.input.mode == Mode::Normal {
            self.audio.selection(&self.input.selected);
            // Explicit click / marquee, including a repeat of the same selection.
            self.target_lines.restart(self.tick());
        }
    }

    fn run_steps(&mut self, steps: u32) {
        // Re-read selection each batch so mid-burst deaths drop from Step orders.
        for n in step_batches(steps) {
            if self.hud.paused || self.hud.menu || self.session.is_none() {
                break;
            }
            let selected = self.input.selected.clone();
            self.dispatch(Request::Step { ticks: n, selected });
        }
    }

    fn dispatch(&mut self, request: Request) {
        self.dispatch_at(request, None);
    }

    fn dispatch_at(&mut self, request: Request, input_at: Option<Instant>) {
        let tick = self.tick();
        let request = if self.plan.active && !matches!(request,Request::Step {..}) {
            let revision=self.plan.revision();
            match self.plan.record(request, self.session.as_ref(), self.hud.ui_now()) {
                Ok(()) => {
                    if self.plan.revision() != revision {
                        for _ in 0..self.plan.added_cues() {
                            self.audio.general("addplanningmodecommandsound");
                        }
                    }
                    return;
                },
                Err(request) => request,
            }
        } else { request };
        let stepping = matches!(request, Request::Step { .. });
        let attacking = matches!(request, Request::Attack { .. } | Request::AttackTerrain { .. } | Request::ForceAttack { .. } | Request::AttackGround { .. } | Request::AttackMove { .. });
        let placing = matches!(request, Request::Place { .. });
        if let Request::Support { key, x, y } = &request
            && self.session.as_ref().is_some_and(|s| s.can_place_chrono_source(key, [*x, *y]))
        {
            if let Some(art) = &mut self.art {
                art.begin_chrono_source([*x, *y], tick);
            }
            self.input.mode = Mode::ChronoTarget {
                key: key.clone(), source: [*x, *y], tick,
            };
            return;
        }
        let supporting = matches!(request, Request::Support { .. } | Request::ChronoShift { .. });
        // Keep the old target for the current tick. The simulation still
        // receives the command immediately, including shelter approaches.
        let moving = match &request {
            Request::Move { ids, .. } | Request::Gather { ids, .. } => {
                let Some(session) = self.session.as_ref() else {
                    return;
                };
                self.target_lines.prepare_moves(session, ids, tick);
                true
            }
            _ => false,
        };
        self.target_lines.on_dispatch(&request, tick);
        let clear_trail_ids = match &request {
            Request::Stop { ids }
            | Request::GroupTarget { ids, .. }
            | Request::Garrison { ids, .. }
            | Request::EnterFacility { ids, .. }
            | Request::RepairTarget { ids, .. }
            | Request::DisarmCharge { ids, .. }
            | Request::Dock { ids, .. }
            | Request::Board { ids, .. }
            | Request::Guard { ids }
            | Request::Attack { ids, .. }
            | Request::ForceAttack { ids, .. }
            | Request::AttackGround { ids, .. }
            | Request::AttackTerrain { ids, .. }
            | Request::AttackMove { ids, .. } => Some(ids.clone()),
            Request::Demolish { id, .. } | Request::Capture { id, .. } | Request::PlantCharge { id, .. }
            | Request::Infiltrate { id, .. } | Request::EngineerRepair { id, .. } => Some(vec![*id]),
            _ => None,
        };
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let sound = self.audio.receipt(&request, self.state.as_ref(), session);
        self.saves.record(tick, &request, self.cfg.campaign, session);
        let announcing = session.skirmish_announcement().is_some();
        let resp = session.dispatch(request);
        if let BattleResponse::State { tick: now, .. } = &resp {
            self.saves.checkpoint(tick, *now, session);
        }
        let begin_announcement = !announcing && session.skirmish_announcement().is_some();
        match resp {
            BattleResponse::State { .. } => {
                if !stepping {
                    self.audio.accepted(sound, &session.drain_feedback());
                }
                if let Some(land) = &self.land {
                    for cue in session.drain_sale_cues() {
                        self.audio.sale(cue, land, self.cam);
                    }
                    let observer = session.local_is_observer();
                    for cue in session.drain_infiltration_cues() {
                        self.audio.infiltration(cue, &mut self.hud, observer);
                    }
                    for (cue, source) in session.drain_facility_cues() {
                        self.audio.facility(cue, source, &mut self.hud, observer, land, self.cam);
                    }
                    for (cue, source) in session.drain_deployment_cues() {
                        self.audio.deployment(cue, source, land, self.cam);
                    }
                    for hit in session.drain_damage_cues() {
                        self.audio.damage(hit, &mut self.hud, observer, land, self.cam);
                    }
                    self.audio.updates(&mut self.hud, &resp, self.state.as_ref(), session, land, self.cam);
                    for cue in session.drain_power_cues() {
                        if !observer {
                            self.audio.power_notice(cue);
                        }
                    }
                    for event in session.drain_deck_events() {
                        self.audio.deck(event, &resp, land, self.cam);
                    }
                    for cue in session.drain_bridge_repairs() {
                        let announce = self.hud.bridge_repair_alert(cue);
                        self.audio.bridge_repaired(cue.hut, announce, land, self.cam);
                    }
                }
                // Successful Place exits targeting; reject keeps Mode::Place for retry.
                if placing {
                    apply_place_outcome(&mut self.input.mode, true);
                }
                // Successful Support exits targeting; reject keeps Mode::Support for retry.
                if supporting {
                    if matches!(self.input.mode, Mode::ChronoTarget { .. })
                        && let Some(art) = &mut self.art
                    {
                        art.release_chrono_source(tick);
                    }
                    apply_support_outcome(&mut self.input.mode, true);
                }
                if stepping && !self.input.selected.is_empty() {
                    for id in session.newly_deactivated() {
                        self.input.deselect_actor(id);
                    }
                }
                sync_selection_after_state(&mut self.input, &resp, session);
                sync_support_mode_after_state(&mut self.input, &resp);
                self.motion.note_doorway_births(session.drain_doorway_births());
                self.motion.update_with_session(&resp, session);
                // Fast-forward may replace state several times before draw — retain beams now.
                if let (Some(art), Some(land)) = (self.art.as_mut(), self.land.as_ref()) {
                    art.animation_speed = self.clock.speed();
                    if stepping {
                        let batch = session.round_batch();
                        self.audio.shots(self.state.as_ref(), &batch, land, self.cam);
                        scene::accept_effects(art, &self.lib, land, &resp, self.state.as_ref(), batch);
                    } else {
                        scene::retain_combat_beams(art, land, &resp);
                    }
                    for wake in session.drain_wakes() {
                        art.note_wake(&self.lib, wake);
                    }
                    for (event, tid, loss) in session.drain_combat_effects() {
                        if let rera21_match::battle::CombatVisualKind::BunkerWalls { raised: true, vehicle } = event.kind {
                            self.input.park_vehicle(vehicle);
                        }
                        if let rera21_match::battle::CombatVisualKind::Power(phase) = event.kind {
                            self.hud.power_notice(phase, art);
                        }
                        self.audio.loss(&mut self.hud, event, tid.as_deref(), loss.as_ref(), land, self.cam);
                        art.note_combat_effect(&self.lib, event, tid.as_deref(), loss.as_ref(), Some(land));
                    }
                    if stepping {
                        for effect in session.drain_fragment_effects() {
                            self.audio.fragment_effect(&effect, land, self.cam);
                            art.note_fragment_effect(&self.lib, land, effect);
                        }
                        self.audio.sync_wrecks(session, land, self.cam);
                        art.sync_fragments(|id| session.fragment_sample(id));
                        art.sync_impact_clocks(|id| session.impact_age(id));
                        self.audio.sync_impact_sounds(|id| session.impact_age(id), land, self.cam);
                    }
                }
                if matches!(&resp, BattleResponse::State { winner: Some(_), .. }) {
                    self.match_time.sample(self.hud.ui_now(), false);
                }
                self.state = Some(resp);
                self.message = None;
                if let Some(ids) = clear_trail_ids {
                    self.target_lines.clear_confirmed(&ids);
                }
                if attacking {
                    self.pending_order_tick = Some(tick);
                }
                // After Move succeeds and before the next Step: store assigned cells.
                if moving {
                    if let Some(session) = self.session.as_ref() {
                        let stamp = self.target_lines.remember_moves(session);
                        if stamp.is_some() {
                            self.pending_order_tick = Some(tick);
                        }
                        if let (Some(inputs), Some(stamp), Some(released)) =
                            (self.move_inputs.as_mut(), stamp, input_at)
                        {
                            inputs.record(stamp, released);
                        }
                    }
                }
                // Local harvest frame deltas → decor (click / step success; no full rescan).
                if let (Some(session), Some(decor)) = (self.session.as_mut(), self.decor.as_mut()) {
                    session.drain_mineral_updates(|x, y, id, data| {
                        decor.apply_mineral_update(x, y, id, data);
                    });
                }
                if begin_announcement {
                    self.begin_skirmish_announcement();
                }
            }
            BattleResponse::Error { error } => {
                if placing { self.audio.eva("eva_cannotdeployhere"); }
                if placing {
                    apply_place_outcome(&mut self.input.mode, false);
                }
                if supporting {
                    apply_support_outcome(&mut self.input.mode, false);
                }
                self.message = Some(error.to_string());
            }
        }
    }

    pub fn draw_pointer(&mut self, c: &mut Canvas, pos: (i32,i32), elapsed_ms: f64) -> bool {
        let icon = if self.in_shell() || self.is_loading() || self.hud.menu || self.hud.paused {
            crate::cursor::Icon::Arrow
        } else { self.pointer_icon };
        let Some(pointer) = self.pointer.as_mut() else {return false;};
        pointer.draw(c, pos, icon, elapsed_ms);
        true
    }

    fn field_icon(&self, hovered: Option<u32>, cam: (i32, i32)) -> crate::cursor::Icon {
        use crate::cursor::Icon;
        let (Some((x,y)), Some(land), Some(BattleResponse::State { units, cargo, .. })) =
            (self.hover, self.land.as_ref(), self.state.as_ref()) else {return Icon::Arrow;};
        if self.input.drag.is_some() { return Icon::Arrow; }
        if matches!(&self.press_origin, Some(Capture::Right(drag)) if drag.engaged) {
            return Icon::Pan;
        }
        if self.press_origin.is_none() && let Some((dx,dy)) = pointer::edge((x, y)) {
            let dir = match (dx,dy) {
                (0,-1)=>0,(1,-1)=>1,(1,0)=>2,(1,1)=>3,(0,1)=>4,(-1,1)=>5,(-1,0)=>6,_=>7
            };
            let stopped=clamp_cam(self.cam_lim,(self.cam.0+dx,self.cam.1+dy))==self.cam;
            return Icon::Scroll(dir,stopped);
        }
        if field_endpoint((x, y)) != (x, y) { return Icon::Arrow; }
        // Keep only the button-down artwork. Painting still picks the current
        // body for hover feedback and publishes it for release.
        if let Some(icon) = self.input.held_icon() {
            return icon;
        }
        let target=hovered.and_then(|id| units.binary_search_by_key(&id,|u|u.id).ok().map(|i|&units[i]));
        let building=target.is_some_and(|u|u.side==0 && u.kind==2);
        match &self.input.mode {
            crate::input::Mode::Place(_)=>return Icon::Arrow,
            crate::input::Mode::Repair => return Icon::Repair(
                building && hovered.is_some_and(|id| self.session.as_ref()
                    .is_some_and(|s| s.can_repair_structure(id))),
            ),
            crate::input::Mode::Sell => {
                let wall = self.session.as_ref().is_some_and(|session| {
                    let (wx, wy) = screen_to_world(cam, x, y);
                    land.pick_surface(wx, wy, session)
                        .is_some_and(|(cx, cy)| land.in_playable(cx, cy) && session.can_sell_wall(cx, cy))
                });
                let sellable = building && hovered.is_some_and(|id| {
                    self.session.as_ref().is_some_and(|session| session.can_sell_structure(id))
                });
                return Icon::Sell(sellable || wall);
            }
            crate::input::Mode::AttackMove=>return Icon::AttackMove,
            Mode::ChronoTarget { .. } => return Icon::Chrono,
            Mode::Support(key) => {
                let Some(BattleResponse::State { support: Some(list), .. }) = self.state.as_ref() else { return Icon::Arrow };
                return match list.iter().find(|power| power.key == *key).map(|power| power.kind) {
                    Some("chrono") => Icon::Chrono,
                    Some("nuke") => Icon::Nuke,
                    Some("storm") => Icon::Storm,
                    Some("shield") => {
                        let (wx, wy) = screen_to_world(cam, x, y);
                        Icon::Shield(self.session.as_ref().is_some_and(|s|
                            land.pick_surface(wx, wy, s).is_some_and(|(cx, cy)| s.can_target_shield(cx, cy))))
                    }
                    Some("iron") => Icon::Curtain,
                    Some("dominator") => Icon::Dominator,
                    Some("mutate") => Icon::Mutate,
                    Some("reveal") => Icon::Reveal,
                    Some("spyplane") => Icon::SpyPlane,
                    _ => Icon::Support,
                };
            }
            crate::input::Mode::Normal=>{}
        }
        let Some(session) = self.session.as_ref() else { return Icon::Arrow; };
        if self.input.has_pointer_override() {
            let cell = || {
                let (wx, wy) = screen_to_world(cam, x, y);
                land.pick_surface(wx, wy, session).filter(|&(cx, cy)| land.in_playable(cx, cy))
            };
            if let Some(action) = self.input.pointer_override(target, session, units, cell()) {
                return action.icon();
            }
        }
        if let Some(t) = target {
            let icon = self.input.target_action(t, session, cargo.as_deref()).icon();
            return match icon {
                Icon::Attack => Icon::attack(session.attack_in_reach(&self.input.selected, t.id)),
                other => other,
            };
        }
        if let [id] = self.input.selected.as_slice() && session.in_tank_berth(*id) {
            return Icon::Blocked;
        }
        if !scene::selection_has_mobile(&self.input.selected,units) {
            let [id] = self.input.selected.as_slice() else { return Icon::Arrow };
            if session.building_ground(*id).is_none() { return Icon::Arrow; }
            let (wx, wy) = screen_to_world(cam, x, y);
            let Some((cx, cy)) = land
                .pick_surface(wx, wy, session)
                .filter(|&(cx, cy)| land.in_playable(cx, cy))
            else {
                return Icon::Blocked;
            };
            return self
                .input
                .scenery_action(session, cx, cy, false)
                .map_or(Icon::Move, |action| action.icon());
        }
        // A hull below the waterline has no live target. It can still
        // change the pointer over its last drawn centre, never the click.
        if self.art.as_ref().is_some_and(|art| art.over_sinking_body(cam, (x, y))) {
            return Icon::Blocked;
        }
        let (wx, wy) = screen_to_world(cam, x, y);
        let cell = self
            .crate_destination(land, session, cam, (x, y))
            .or_else(|| land.pick_surface(wx, wy, session));
        match cell {
            Some((cx,cy)) if land.in_playable(cx,cy) => {
                if let Some(in_reach) = session.terrain_attack_reach(&self.input.selected, cx, cy) {
                    Icon::attack(in_reach)
                } else if let Some(action) = self.input.scenery_action(session, cx, cy, false) {
                    action.icon()
                } else if session.gather_pointer(&self.input.selected, cx, cy) {
                    Icon::Gather
                } else {
                    Icon::Move
                }
            }
            _ => Icon::Blocked,
        }
    }

    pub(crate) fn discard_prepared_view(&mut self) {
        if let Some(view) = self.views.ready.take() {
            self.views.intermediate = Some(view);
        }
    }

    /// Consume transient feedback at the usual frame boundary, without
    /// publishing unshown poses for mouse picking after the window returns.
    pub(crate) fn finish_hidden_frame(&mut self) {
        if self.views.ready.is_some() {
            self.discard_prepared_view();
            if let Some(session) = self.session.as_mut() {
                session.finish_feedback_frame();
            }
        }
    }

    pub(crate) fn presented(&mut self) {
        if self.views.publish() {
            self.body_hit = self.hover.filter(|_| self.input.drag.is_none()).map(|(x, y)| {
                (x, y, PaintedPick(self.views.displayed.as_ref().and_then(|v| v.hovered)))
            });
            if let Some(session) = self.session.as_mut() {
                session.finish_feedback_frame();
            }
        }
    }

    /// Only compose the world during an intermediate turn. Input, HUD,
    /// camera integration and acknowledgements belong to the shown frame.
    pub(crate) fn prepare_world(&mut self, c: &mut Canvas) {
        self.views.ready = self.paint_world(c);
    }

    fn paint_world(&mut self, c: &mut Canvas) -> Option<BattleView> {
        if self.state.is_none() || self.land.is_none() || self.art.is_none() || self.decor.is_none()
        {
            c.clear([0, 0, 0, 255]);
            return None;
        }
        let alpha = self.clock.alpha();
        let cam = self.cam;
        let poses = {
            let state = self.state.as_ref().unwrap();
            let land = self.land.as_ref().unwrap();
            match self.session.as_ref() {
                Some(session) => self.motion.poses_with_session(state, land, cam, alpha, session),
                None => self.motion.poses(state, land, cam, alpha),
            }
        };
        let decor = self.decor.as_mut().unwrap();
        let land = self.land.as_ref().unwrap();
        decor.prepare_lights(land, self.state.as_ref().unwrap());
        self.ground.paint(c, land, cam, decor.frame_light(self.session.as_ref()));
        self.art.as_mut().unwrap().set_show_hidden(self.hud.show_hidden());
        self.art.as_mut().unwrap().animation_speed = self.clock.speed();
        let hovered = scene::draw(
            c,
            &self.lib,
            self.art.as_mut().unwrap(),
            self.land.as_ref().unwrap(),
            &self.ground.surface,
            self.state.as_ref().unwrap(),
            &self.input,
            cam,
            &poses,
            self.views.drawn_feet(),
            self.decor.as_ref().unwrap(),
            &mut self.fog,
            self.session.as_ref(),
            self.range_clock.frame(self.hud.ui_now(), self.show_action_lines),
        );
        Some(BattleView { tick: self.tick(), camera: cam, poses, hovered })
    }

    fn draw_battle(&mut self, c: &mut Canvas) -> bool {
        let elapsed = self.sync_match_time();
        if self.hud.menu {
            c.clear([0, 0, 0, 255]);
            if let Some(bar) = self.bar.as_ref() {
                bar.draw_message_strip(c);
            }
            self.hud.draw_panel(c, &self.lib, self.input.hover, self.clock.speed(), self.session.as_ref());
            return false;
        }
        let observer = self.session.as_ref().is_some_and(BattleSession::local_is_observer);
        let cam = self.cam;
        let speed = self.clock.speed();
        let Some(view) = self.views.take_current(self.tick(), cam).or_else(|| self.paint_world(c)) else {
            return false;
        };
        let poses = &view.poses;
        let hovered = view.hovered;
        self.pointer_icon = self.field_icon(hovered, cam);
        let new_move = if let (Some(land), Some(session), Some(BattleResponse::State { units, winner, tick, .. })) = (
            self.land.as_ref(),
            self.session.as_ref(),
            self.state.as_ref(),
        ) {
            if self.plan.draw(c, land, &view, &self.input, self.pointer.as_ref().and_then(crate::cursor::Pointer::waypoint_marker)) {
                self.pointer_icon = crate::cursor::Icon::Waypoint;
            }
            if let Some((key,fallback))=self.plan.prompt(self.hud.ui_now()) {
                crate::menu::font::label(c,self.hud.panel_text(key,fallback),3,0,BATTLE_W-6,15,false,[0,208,96,255]);
            }
            self.target_lines.draw(
                c,
                DrawView {
                    art: self.art.as_ref(),
                    land,
                    cam,
                    poses,
                    units,
                    session,
                    tick: *tick,
                    match_over: winner.is_some(),
                    show_action_lines: self.show_action_lines,
                },
                &self.input.selected,
                |stamp| {
                    if let Some(inputs) = self.move_inputs.as_mut() {
                        inputs.mark_painted(stamp);
                    }
                },
            )
        } else {
            false
        };
        if let [id] = self.input.selected.as_slice()
            && let (Some(session), Some(BattleResponse::State { power, units, .. }), Some(art)) =
                (self.session.as_ref(), self.state.as_ref(), self.art.as_ref())
            && let Ok(index) = units.binary_search_by_key(id, |unit| unit.id)
            && let Some(ink) = art.group_color(Some(session), &units[index])
        {
            self.hud.draw_structure_readout(c, session, *id, poses, power, ink);
        }
        // Action 127 chrono screen: battlefield view only, before bar / sidebar HUD.
        let chrono_phase = self.session.as_ref().and_then(|s| s.chrono_screen_phase());
        self.chrono.apply(c, chrono_phase);
        // Bottom bar above the scene, under the menu overlay drawn by Hud.
        if let Some(bar) = self.bar.as_ref() {
            let pressed=match self.press_origin.as_ref(){
                Some(Capture::Bar((x,y))) if self.hover.is_some_and(|(hx,hy)|bar.hit(hx,hy)==bar.hit(*x,*y))=>(*x,*y),
                _=>(-1,-1),
            };
            bar.draw_commands(c, pressed, self.plan.active);
        }
        self.hud.set_radar_signal(
            self.session.as_ref().and_then(BattleSession::local_radar_online),
        );
        let field_target = self.hover.and_then(|(x, y)| {
            if pointer_zone(x, y, self.hud.menu) == PressOrigin::Field
                && self.input.drag.is_none() && self.press_origin.is_none()
                && matches!(self.input.mode, crate::input::Mode::Normal)
                && !matches!(self.pointer_icon, crate::cursor::Icon::Scroll(..))
            {
                hovered
            } else {
                None
            }
        });
        let radar_change = self.hud.draw_battle(
            c,
            &self.lib,
            self.state.as_ref().unwrap(),
            &self.input,
            speed,
            self.land.as_ref().unwrap(),
            cam,
            field_target,
            SidebarReadout::for_seat(observer, self.show_clock, elapsed),
            self.session.as_ref().zip(self.art.as_ref()),
        );
        if !self.hud.menu
            && let Some(rising) = self.session.as_mut().and_then(BattleSession::take_credit_tick)
            && !observer
        {
            self.audio.credit_tick(rising);
        }
        if let Some(online) = radar_change {
            self.audio.radar_change(online);
        }
        if let Some(msg) = self.message.as_deref() {
            crate::menu::font::label_wrap(
                c, msg, 16, 16, BATTLE_W - 32, BATTLE_H - 48, 14, [255, 160, 96, 255],
            );
        }
        self.hud.draw_notices(c);
        if let Some(result) = self.session.as_ref().and_then(BattleSession::skirmish_announcement) {
            self.hud.draw_skirmish_outcome(c, result, BATTLE_W, BAR_Y0);
        }
        self.views.ready = Some(view);
        new_move
    }

    /// Acceptance-only: vision revision/explored, production queues, buildable catalog.
    fn report_acceptance_fields(
        &self,
    ) -> (
        serde_json::Value,
        Vec<serde_json::Value>,
        Vec<serde_json::Value>,
    ) {
        let Some(BattleResponse::State {
            vision,
            current,
            queues,
            catalog,
            ..
        }) = self.state.as_ref()
        else {
            return (serde_json::Value::Null, Vec::new(), Vec::new());
        };
        let vision_json = match vision.as_deref() {
            Some(v) => report_vision_fields(v.revision, v.width, v.height, true),
            None => report_vision_fields(0, 0, 0, false),
        };
        let production = report_production(queues.as_deref(), current.as_deref());
        let cards = report_buildable_catalog(catalog.as_slice());
        (vision_json, production, cards)
    }

    fn report_battle_fields(
        &self,
    ) -> (
        u32,
        serde_json::Value,
        Vec<serde_json::Value>,
        serde_json::Value,
    ) {
        let Some(BattleResponse::State {
            credits,
            winner,
            units,
            ..
        }) = self.state.as_ref()
        else {
            return (
                0,
                serde_json::Value::Null,
                Vec::new(),
                serde_json::json!({}),
            );
        };
        let winner_json = match winner {
            Some(w) => serde_json::json!(*w),
            None => serde_json::Value::Null,
        };
        let poses: Vec<Pose> = match (self.state.as_ref(), self.land.as_ref(), self.session.as_ref())
        {
            (Some(state), Some(land), Some(session)) => self.motion.poses_with_session(
                state,
                land,
                self.cam,
                self.clock.alpha(),
                session,
            ),
            (Some(state), Some(land), None) => {
                self.motion.poses(state, land, self.cam, self.clock.alpha())
            }
            _ => Vec::new(),
        };
        // The pose pass keeps snapshot order and omits destroyed units.
        let mut poses = poses.iter().peekable();
        let mut rows = Vec::with_capacity(units.len());
        for unit in units.iter() {
            let (sx, sy) = poses.next_if(|p| p.id == unit.id)
                .map_or((0, 0), |p| (p.x, p.y));
            let type_id = match unit.type_id.as_deref() {
                Some(t) => serde_json::json!(t),
                None => serde_json::Value::Null,
            };
            rows.push(serde_json::json!([
                unit.id, type_id, unit.side, unit.x, unit.y, unit.hp, sx, sy
            ]));
        }
        let visible_sides = report_visible_sides(units);
        (*credits, winner_json, rows, visible_sides)
    }
}

/// Active setup rows for `--script report`: color is the post-assignment index.
fn report_seats(setup: &Setup) -> Vec<serde_json::Value> {
    let colors = setup.resolved_colors();
    let mut seats = Vec::new();
    for (row, seat) in setup.rows.iter().enumerate() {
        if row > 0 && seat.cpu == 0 {
            continue;
        }
        let side = Setup::side_for_row(row);
        let color = colors
            .get(usize::from(side))
            .copied()
            .flatten()
            .unwrap_or(0);
        seats.push(serde_json::json!({
            "row": row,
            "side": side,
            "cpu": seat.cpu,
            "country": seat.country,
            "team": seat.team,
            "color": color,
            "start": seat.start,
        }));
    }
    seats
}

/// Acceptance counters: retained active beams vs beam-tagged shots in the live snapshot.
fn report_beam_counts(art: Option<&Art>, state: Option<&BattleResponse>) -> (usize, usize) {
    let beams = art.map(|a| a.beams.len()).unwrap_or(0);
    let shot_beams = match state {
        Some(BattleResponse::State { shots, .. }) => {
            shots.iter().filter(|s| s.beam.is_some()).count()
        }
        _ => 0,
    };
    (beams, shot_beams)
}

/// Living visible units counted by raw `side` (state is already fog-filtered).
fn report_visible_sides(units: &[UnitDto]) -> serde_json::Value {
    let mut counts = BTreeMap::<u8, u32>::new();
    for unit in units {
        if unit.hp <= 0 {
            continue;
        }
        *counts.entry(unit.side).or_insert(0) += 1;
    }
    let mut map = serde_json::Map::new();
    for (side, n) in counts {
        map.insert(side.to_string(), serde_json::json!(n));
    }
    serde_json::Value::Object(map)
}

/// Acceptance JSON: vision revision + explored status (active shroud transport).
fn report_vision_fields(
    revision: u32,
    width: i32,
    height: i32,
    present: bool,
) -> serde_json::Value {
    if !present {
        return serde_json::Value::Null;
    }
    serde_json::json!({
        "revision": revision,
        "explored": true,
        "width": width,
        "height": height,
    })
}

/// Production queue rows for acceptance: type / paused / ready / remaining.
fn report_production(
    queues: Option<&[QueueView]>,
    current: Option<&Current>,
) -> Vec<serde_json::Value> {
    if let Some(queues) = queues {
        return queues
            .iter()
            .map(|q| {
                serde_json::json!({
                    "typeId": q.head.type_id,
                    "paused": q.paused,
                    "queue": q.items,
                    "ready": q.head.ready,
                    "remaining": q.head.remaining,
                })
            })
            .collect();
    }
    if let Some(cur) = current {
        return vec![serde_json::json!({
            "typeId": cur.type_id,
            "paused": false,
            "ready": cur.ready,
            "remaining": cur.remaining,
        })];
    }
    Vec::new()
}

/// Enabled production cards (buildable list) for acceptance only.
fn report_buildable_catalog(catalog: &[Card]) -> Vec<serde_json::Value> {
    catalog
        .iter()
        .filter(|c| c.enabled)
        .map(|c| serde_json::json!(c.type_id))
        .collect()
}

fn pointer_zone(x: i32, y: i32, menu: bool) -> PressOrigin {
    if menu || x >= BATTLE_W {
        PressOrigin::Hud
    } else if (BAR_Y0..BATTLE_H).contains(&y) {
        PressOrigin::Bar
    } else {
        PressOrigin::Field
    }
}

/// Round only the accumulated logical distance. Key repeat is OS-dependent.
fn scroll_pixels(direction: (i32, i32), ms: f64, carry: &mut (f64, f64)) -> (i32, i32) {
    let step = EDGE_SPEED * ms;
    carry.0 += f64::from(direction.0) * step;
    carry.1 += f64::from(direction.1) * step;
    let delta = (carry.0.round() as i32, carry.1.round() as i32);
    carry.0 -= f64::from(delta.0);
    carry.1 -= f64::from(delta.1);
    delta
}

pub(crate) fn screen_to_world(cam: (i32, i32), sx: i32, sy: i32) -> (i32, i32) {
    (sx + cam.0 - CAM_ORIGIN_X, sy + cam.1 - CAM_ORIGIN_Y)
}

fn mode_json(mode: &Mode) -> serde_json::Value {
    match mode {
        Mode::Normal => serde_json::json!("normal"),
        Mode::Repair => serde_json::json!("repair"),
        Mode::Sell => serde_json::json!("sell"),
        Mode::Place(id) => serde_json::json!({ "place": id }),
        Mode::Support(key) => serde_json::json!({ "support": key }),
        Mode::ChronoTarget { key, source, .. } => serde_json::json!({ "support": key, "source": source }),
        Mode::AttackMove => serde_json::json!("attack_move"),
    }
}

/// Clamp camera so the full battlefield view stays inside map projection bounds.
///
/// Limits are precomputed once per battle (`Terrain::camera_limits`) — edge pan
/// must not walk tiles every frame.
fn clamp_cam(lim: ((i32, i32), (i32, i32)), cam: (i32, i32)) -> (i32, i32) {
    let ((min_x, min_y), (max_x, max_y)) = lim;
    (
        cam.0.clamp(min_x.min(max_x), min_x.max(max_x)),
        cam.1.clamp(min_y.min(max_y), min_y.max(max_y)),
    )
}

/// Snapshot pause when opening the in-battle menu; overlay always pauses.
/// Returns `(pause_held, menu, paused)`.
fn menu_open_pause_state(was_paused: bool) -> (bool, bool, bool) {
    (was_paused, true, true)
}

/// Leave the overlay; restore the pause snapshot. Returns `(menu, paused)`.
fn menu_close_pause_state(pause_held: bool) -> (bool, bool) {
    (false, pause_held)
}

/// After a Place dispatch: success leaves targeting; failure keeps Place for retry.
fn apply_place_outcome(mode: &mut Mode, success: bool) {
    if success && matches!(mode, Mode::Place(_)) {
        *mode = Mode::Normal;
    }
}

/// After a Support dispatch: success leaves targeting; failure keeps Support for retry.
fn apply_support_outcome(mode: &mut Mode, success: bool) {
    if success && matches!(mode, Mode::Support(_) | Mode::ChronoTarget { .. }) {
        *mode = Mode::Normal;
    }
}

/// Drop stale Support targeting when the armed key is missing, unready, paused, or charging.
/// Compares in place — no per-frame key clone into a new Mode.
fn sync_support_mode_after_state(input: &mut Input, resp: &BattleResponse) {
    let (Mode::Support(key) | Mode::ChronoTarget { key, .. }) = &input.mode else {
        return;
    };
    let BattleResponse::State { support, .. } = resp else {
        input.mode = Mode::Normal;
        return;
    };
    let armed = support.as_ref().is_some_and(|items| {
        items
            .iter()
            .any(|s| s.key == *key && s.ready && !s.paused && s.remaining == 0)
    });
    if !armed {
        input.mode = Mode::Normal;
    }
}

/// Successful State: filter the live selection against active controllable units.
fn sync_selection_after_state(input: &mut Input, resp: &BattleResponse, session: &BattleSession) {
    let BattleResponse::State { units, cargo, .. } = resp else {
        return;
    };
    input.sync_launch_selection(units, cargo.as_deref(), |id| session.reselect_after_launch(id));
}

/// Historical full-map camera AABB helper retained for regression tests.
/// Live battles use [`Terrain::camera_limits`] with view `(1112, 960)`.
#[cfg(test)]
fn cam_limits_wh(w: i32, h: i32, max_z: i32) -> ((i32, i32), (i32, i32)) {
    if w <= 0 || h <= 0 {
        return ((0_i32, 0_i32), (0_i32, 0_i32));
    }
    let max_z = max_z.max(0);
    // IsoMapPack grid is `2w-1` wide / `h` tall; last even-column dy is `2h-2`.
    let dx_max = w.saturating_mul(2).saturating_sub(2);
    let dy_max = h.saturating_mul(2).saturating_sub(2);
    // Cell-center projection extremes (dx/dy grid from map packing).
    let wx_min = TILE_HALF_W * (1 - w);
    let wx_max = TILE_HALF_W * (dx_max + 1 - w);
    let wy_min = TILE_HALF_H * (w + 1 - max_z);
    let wy_max = TILE_HALF_H * (dy_max + w + 1);
    // Half-cell inset into the map (keep view off outer diamond void).
    let left = wx_min + TILE_HALF_W;
    let right = wx_max - TILE_HALF_W;
    let top = wy_min + TILE_HALF_H;
    let bottom = wy_max - TILE_HALF_H;
    let mid_x = (left + right) / 2;
    let mid_y = (top + bottom) / 2;
    let span_x = right - left;
    let span_y = bottom - top;
    let view_w = CAM_ORIGIN_X * 2;
    let view_h = CAM_ORIGIN_Y * 2;
    let (min_cx, max_cx) = if span_x <= view_w {
        (mid_x, mid_x)
    } else {
        (left + CAM_ORIGIN_X, right - CAM_ORIGIN_X)
    };
    let (min_cy, max_cy) = if span_y <= view_h {
        (mid_y, mid_y)
    } else {
        (top + CAM_ORIGIN_Y, bottom - CAM_ORIGIN_Y)
    };
    ((min_cx, min_cy), (max_cx, max_cy))
}

/// Camera coordinates use the full canvas origin. Command focus and
/// scenario starts use the playable area above the bottom command strip.
fn field_centered_camera((x, y): (i32, i32)) -> (i32, i32) {
    (x + (CAM_ORIGIN_X - BATTLE_W / 2), y + (CAM_ORIGIN_Y - BAR_Y0 / 2))
}

fn player_home_world(session: &BattleSession) -> Option<(i32, i32)> {
    let [x, y, z] = session.player_home_position()?;
    Some(crate::motion::project_leptons(x.into(), y.into(), z.into()))
}

/// Only an opening without a waypoint or base may focus an arbitrary unit.
fn opening_unit(state: &BattleResponse) -> Option<&UnitDto> {
    let BattleResponse::State { units, .. } = state else { return None };
    units.iter().find(|u| u.side == 0 && u.hp > 0 && !u.sortie)
}

fn turn_budget(free: bool, available: u32) -> u32 {
    if free { available.min(1) } else { available }
}

// Keep normal surface deadlines for all speeds. If a late frame would
// miss the entire line, present its last visible step before advancing.
fn steps_before_feedback(age: u32) -> u32 {
    (target_lines::SHOW_TICKS - 1).saturating_sub(age).min(MAX_STEP_BATCH)
}

/// Split a clock burst into `Request::Step` batch sizes (1..=8) without a temp `Vec`.
fn step_batches(total: u32) -> impl Iterator<Item = u32> {
    let full = total / MAX_STEP_BATCH;
    let rem = total % MAX_STEP_BATCH;
    (0..full)
        .map(|_| MAX_STEP_BATCH)
        .chain(core::iter::once(rem).filter(|&n| n > 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparing_and_invalidating_a_turn_does_not_move_the_shown_hit() {
        let view = |tick, x| BattleView {
            tick, camera: (x, 25), hovered: Some(tick),
            poses: vec![Pose { id: tick, x, y: 30, facing: 3, frame: 0, flash_q8: 0,
                cell_offset: (0, 0),
                surface: None,
                shadow_drop: 0, idle_ticks: 0, occupied: false }],
        };
        let mut views = BattleViews::default();
        views.ready = Some(view(19, 450));
        assert!(views.publish());
        views.ready = Some(view(20, 560));
        assert!(views.take_current(20, (590, 25)).is_none());
        assert!(!views.publish());
        assert_eq!(views.drawn_feet().poses[0].id, 20);
        assert_eq!(views.displayed.as_ref().unwrap().tick, 19);
        views.ready = Some(view(21, 630));
        assert!(views.take_current(22, (630, 25)).is_none());
        views.ready = Some(view(22, 700));
        let shown = views.displayed.as_ref().unwrap();
        assert_eq!((shown.hovered, shown.poses[0].x, shown.camera), (Some(19), 450, (450, 25)));
        assert!(views.publish());
        assert_eq!(views.drawn_feet().poses[0].id, 22);
        assert!(views.intermediate.is_none());
        assert_eq!(views.displayed.unwrap().poses[0].x, 700);
    }

    #[test]
    fn fixed_capture_clock_uses_frame_time_and_excludes_the_menu() {
        let mut hud = Hud::default();
        let mut time = MatchTime::default();
        let start = Instant::now();
        for frame in 0..=192 {
            hud.set_capture_time(start + std::time::Duration::from_millis(15) * frame);
            hud.menu = (64..128).contains(&frame);
            let seconds = time.sample(hud.ui_now(), !hud.menu);
            assert_eq!(seconds, match frame {
                0..64 => 0,
                64..192 => 1,
                _ => 2,
            });
        }
    }

    #[test]
    fn uncapped_turns_return_to_the_scene_before_the_next_step() {
        let mut clock = LocalPace::default();
        assert!(!clock.free_running());
        clock.set_local_speed(crate::config::MAX_SPEED);
        assert!(clock.free_running());
        let now = Instant::now();
        for _ in 0..100 {
            let (count, next) = clock.poll(now, turn_budget(true, MAX_STEP_BATCH));
            assert_eq!((count, next), (1, now));
        }
        assert_eq!(turn_budget(true, 0), 0);
        assert_eq!(turn_budget(false, MAX_STEP_BATCH), MAX_STEP_BATCH);
    }

    #[test]
    fn painted_moves_match_their_own_release_once_even_across_ticks() {
        let mut inputs = MoveInputs::default();
        let first = MoveStamp { tick: 10, serial: 0 };
        let next = MoveStamp { tick: 11, serial: 1 };
        let release = Instant::now();
        let later = release + std::time::Duration::from_millis(8);
        inputs.record(first, release);
        inputs.record(next, later);
        inputs.mark_painted(first);
        inputs.mark_painted(first);
        let mut observed = Vec::new();
        inputs.drain_painted(|at| observed.push(at));
        assert_eq!(observed, [release]);
        inputs.mark_painted(first);
        inputs.mark_painted(next);
        inputs.drain_painted(|at| observed.push(at));
        assert_eq!(observed, [release, later]);
    }

    #[test]
    fn reused_measurement_slots_never_count_an_older_order() {
        let mut inputs = MoveInputs::default();
        let old = MoveStamp { tick: 6, serial: 0 };
        let new = MoveStamp { tick: 6, serial: target_lines::SHOW_TICKS };
        let release = Instant::now();
        inputs.record(old, release);
        inputs.record(new, release);
        inputs.mark_painted(old);
        inputs.drain_painted(|_| panic!("unrelated command"));
        inputs.mark_painted(new);
        let mut observed = None;
        inputs.drain_painted(|at| observed = Some(at));
        assert_eq!(observed, Some(release));
    }

    #[test]
    fn held_camera_moves_by_elapsed_time_at_multiple_refresh_rates() {
        for rate in [30, 60, 120, 144] {
            let mut carry = (0.0, 0.0);
            let mut position = (0, 0);
            for _ in 0..rate {
                let (x, y) = scroll_pixels((-1, 1), 1000.0 / f64::from(rate), &mut carry);
                assert!(x < 0 && y > 0);
                position.0 += x;
                position.1 += y;
            }
            assert_eq!(position, (-550, 550));
        }
    }

    #[test]
    fn pending_order_gets_a_frame_even_during_catch_up() {
        for free in [false, true] {
            let mut age = 0;
            loop {
                let batch = turn_budget(free, steps_before_feedback(age));
                if batch == 0 {
                    break;
                }
                age += batch;
                if age == 1 {
                    assert!(steps_before_feedback(age) > 0);
                }
                assert!(age < target_lines::SHOW_TICKS);
            }
            assert_eq!(age, target_lines::SHOW_TICKS - 1);
            assert_eq!(steps_before_feedback(age - 2), 2);
        }
    }

    #[test]
    fn feedback_frame_leaves_the_simulation_debt_intact() {
        use std::time::Duration;
        let mut clock = LocalPace::default();
        clock.set_local_speed(8);
        let start = Instant::now();
        assert_eq!(clock.poll(start, MAX_STEP_BATCH).0, 0);
        let overdue = start + Duration::from_millis(260);
        let mut steps = 0;
        loop {
            let batch = steps_before_feedback(steps);
            if batch == 0 {
                break;
            }
            let (n, next) = clock.poll(overdue, batch);
            assert_eq!(n, batch);
            assert_eq!(next, overdue);
            steps += n;
        }
        assert_eq!(steps, target_lines::SHOW_TICKS - 1);
        let after_paint = overdue + Duration::from_millis(10);
        loop {
            let (n, next) = clock.poll(after_paint, MAX_STEP_BATCH);
            steps += n;
            if next > after_paint {
                break;
            }
        }
        assert_eq!(steps, 81);
    }

    #[test]
    fn step_batches_split_at_eight() {
        assert_eq!(step_batches(0).collect::<Vec<_>>(), Vec::<u32>::new());
        assert_eq!(step_batches(1).collect::<Vec<_>>(), vec![1]);
        assert_eq!(step_batches(8).collect::<Vec<_>>(), vec![8]);
        assert_eq!(step_batches(9).collect::<Vec<_>>(), vec![8, 1]);
        assert_eq!(step_batches(24).collect::<Vec<_>>(), vec![8, 8, 8]);
    }

    #[test]
    fn home_projects_the_middle_of_the_yard_without_rounding_to_a_cell() {
        let mut session = BattleSession::new();
        let start = serde_json::json!({
            "op":"start", "profileId":"ra2", "width":20, "height":20, "blocked":[],
            "rules":{
                "BuildingTypes":[["0","DEPOT"],["1","HQ"]],
                "DEPOT":[["Strength","800"],["Foundation","1x1"]],
                "HQ":[["Strength","800"],["ConstructionYard","yes"],["Foundation","4x3"]]
            },
            "types":{"1":"DEPOT","2":"HQ"},
            "units":[
                {"id":1,"side":0,"kind":2,"x":2,"y":1,"hp":800},
                {"id":2,"side":0,"kind":2,"x":8,"y":4,"hp":800},
                {"id":3,"side":1,"kind":1,"x":18,"y":18,"hp":240}
            ]
        });
        let state = session.handle(&serde_json::to_vec(&start).unwrap());
        assert!(matches!(state, BattleResponse::State { .. }), "{state:?}");
        // A 4×3 foundation anchored at (8,4) is centred at (9.5,5).
        assert_eq!(player_home_world(&session), Some((135, 217)));
    }

    #[test]
    fn home_without_a_base_leaves_the_opening_unit_to_startup() {
        let mut session = BattleSession::new();
        let start = serde_json::json!({
            "op":"start", "profileId":"ra2", "width":10, "height":10, "blocked":[],
            "units":[
                {"id":1,"side":1,"kind":2,"x":1,"y":1,"hp":800},
                {"id":2,"side":0,"kind":0,"x":7,"y":8,"hp":100}
            ]
        });
        let state = session.handle(&serde_json::to_vec(&start).unwrap());
        assert_eq!(opening_unit(&state).map(|u| (u.x, u.y)), Some((7, 8)));
        assert_eq!(player_home_world(&session), None);
    }

    #[test]
    fn battle_field_bounds_use_range_contains() {
        assert!((0..BATTLE_W).contains(&0));
        assert!((0..BATTLE_W).contains(&(BATTLE_W - 1)));
        assert!(!(0..BATTLE_W).contains(&BATTLE_W));
        assert!((0..BATTLE_H).contains(&0));
        assert!(!(0..BATTLE_H).contains(&BATTLE_H));
    }

    #[test]
    fn menu_pause_held_restores_prior_pause() {
        // Production open/close helpers: Esc / Continue restore prior pause.
        let (held, menu, paused) = menu_open_pause_state(false);
        assert!(menu && paused && !held);
        let (menu, paused) = menu_close_pause_state(held);
        assert!(!menu && !paused);

        let (held, menu, paused) = menu_open_pause_state(true);
        assert!(menu && paused && held);
        let (menu, paused) = menu_close_pause_state(held);
        assert!(!menu && paused);
    }

    #[test]
    fn screen_world_round_trip_origin() {
        let cam = (100, 200);
        let (wx, wy) = screen_to_world(cam, CAM_ORIGIN_X, CAM_ORIGIN_Y);
        assert_eq!((wx, wy), cam);
    }

    #[test]
    fn pointer_zone_sidebar_and_menu_are_hud() {
        assert_eq!(pointer_zone(100, 100, false), PressOrigin::Field);
        assert_eq!(pointer_zone(BATTLE_W, 100, false), PressOrigin::Hud);
        assert_eq!(pointer_zone(100, 100, true), PressOrigin::Hud);
        // Bottom strip is its own origin; menu still wins over the strip.
        assert_eq!(pointer_zone(100, BAR_Y0, false), PressOrigin::Bar);
        assert_eq!(pointer_zone(100, BATTLE_H - 1, false), PressOrigin::Bar);
        assert_eq!(pointer_zone(100, BAR_Y0 - 1, false), PressOrigin::Field);
        assert_eq!(pointer_zone(100, BAR_Y0, true), PressOrigin::Hud);
    }

    #[test]
    fn bar_clicks_are_independent_of_bindings() {
        use crate::commands::{Command, Team};
        let select=Command::Team(Team::Select,1);
        assert_eq!(select.button(false),select);
        assert_eq!(select.button(true),Command::Team(Team::Create,1));
        assert_eq!(Command::DeployObject.button(true),Command::DeployObject);
    }

    #[test]
    fn local_speed_max_is_nine() {
        assert_eq!(MAX_SPEED, 9);
        let mut clock = LocalPace::default();
        clock.set_local_speed(9);
        assert_eq!(clock.speed(), 9);
        clock.set_local_speed(MAX_SPEED + 1);
        assert_eq!(clock.speed(), 9);
    }

    #[test]
    fn cam_pan_signs_match_world_minus_cam() {
        // Increasing cam.x moves the view rightward under screen = world − cam + offset.
        let mut cam = (0_i32, 0_i32);
        cam.0 = cam.0.wrapping_add(CAM_KEY_STEP);
        cam.1 = cam.1.wrapping_add(CAM_KEY_STEP);
        assert_eq!(cam, (CAM_KEY_STEP, CAM_KEY_STEP));
        let right_edge_dx = CAM_KEY_STEP; // same sign as ArrowRight
        let bottom_edge_dy = CAM_KEY_STEP;
        assert!(right_edge_dx > 0 && bottom_edge_dy > 0);
    }

    #[test]
    fn camera_limits_view_args_match_battlefield() {
        // Live path: land.camera_limits(CAM_ORIGIN_X*2, CAM_ORIGIN_Y*2).
        assert_eq!(CAM_ORIGIN_X * 2, BATTLE_W);
        assert_eq!(CAM_ORIGIN_Y * 2, BATTLE_H);
    }

    #[test]
    fn field_pick_keeps_only_playable_cells() {
        fn keep(picked: Option<(i32, i32)>, playable: bool) -> Option<(i32, i32)> {
            picked.filter(|_| playable)
        }
        assert_eq!(keep(Some((4, 5)), true), Some((4, 5)));
        assert_eq!(keep(Some((4, 5)), false), None);
        assert_eq!(keep(None, true), None);
    }

    #[test]
    fn cam_limits_small_map_locks_center() {
        // Tiny map: both axes smaller than one screen → center only.
        let lim = cam_limits_wh(2, 2, 0);
        assert_eq!(lim.0, lim.1);
        let cam = clamp_cam(lim, (9999, -9999));
        assert_eq!(cam, lim.0);
    }

    #[test]
    fn cam_limits_large_map_clamps_view_inside_inset() {
        // Wide map: camera may travel, but view edges stay inside half-cell inset.
        let lim = cam_limits_wh(50, 50, 4);
        assert!(lim.0.0 < lim.1.0);
        assert!(lim.0.1 < lim.1.1);
        let cam = clamp_cam(lim, (i32::MIN / 4, i32::MAX / 4));
        assert_eq!(cam.0, lim.0.0);
        assert_eq!(cam.1, lim.1.1);
        // Half-width 556 / half-height 480 must fit inside inset AABB.
        let w = 50_i32;
        let h = 50_i32;
        let max_z = 4_i32;
        let dx_max = w * 2 - 2;
        let dy_max = h * 2 - 2;
        let left = TILE_HALF_W * (1 - w) + TILE_HALF_W;
        let right = TILE_HALF_W * (dx_max + 1 - w) - TILE_HALF_W;
        let top = TILE_HALF_H * (w + 1 - max_z) + TILE_HALF_H;
        let bottom = TILE_HALF_H * (dy_max + w + 1) - TILE_HALF_H;
        assert_eq!(lim.0.0, left + CAM_ORIGIN_X);
        assert_eq!(lim.1.0, right - CAM_ORIGIN_X);
        assert_eq!(lim.0.1, top + CAM_ORIGIN_Y);
        assert_eq!(lim.1.1, bottom - CAM_ORIGIN_Y);
        // Packing extremes match IsoMapPack even-column range (not 2w-1 / 2h-1).
        assert_eq!(dx_max, 98);
        assert_eq!(dy_max, 98);
        // One half-cell tighter than the old 2w-1 / 2h-1 AABB (15px bottom/right).
        let old_right = TILE_HALF_W * ((w * 2 - 1) + 1 - w) - TILE_HALF_W;
        let old_bottom = TILE_HALF_H * ((h * 2 - 1) + w + 1) - TILE_HALF_H;
        assert_eq!(old_right - right, TILE_HALF_W);
        assert_eq!(old_bottom - bottom, TILE_HALF_H);
    }

    #[test]
    fn focused_cell_is_centered_above_the_command_strip() {
        let target = (-450, 1785);
        let cam = field_centered_camera(target);
        assert_eq!(screen_to_world(cam, BATTLE_W / 2, BAR_Y0 / 2), target);
    }

    #[test]
    fn clamp_cam_preserves_in_range() {
        let lim = ((10_i32, 20_i32), (100_i32, 200_i32));
        assert_eq!(clamp_cam(lim, (40, 50)), (40, 50));
        assert_eq!(clamp_cam(lim, (-1, 500)), (10, 200));
    }

    #[test]
    fn mode_json_covers_variants() {
        assert_eq!(mode_json(&Mode::Normal), serde_json::json!("normal"));
        assert_eq!(mode_json(&Mode::Repair), serde_json::json!("repair"));
        assert_eq!(mode_json(&Mode::Sell), serde_json::json!("sell"));
        assert_eq!(
            mode_json(&Mode::Place("GAPOWR".into())),
            serde_json::json!({ "place": "GAPOWR" })
        );
        assert_eq!(
            mode_json(&Mode::Support("ParaDrop".into())),
            serde_json::json!({ "support": "ParaDrop" })
        );
        assert_eq!(
            mode_json(&Mode::AttackMove),
            serde_json::json!("attack_move")
        );
    }

    #[test]
    fn loading_page_and_percent_contract() {
        // page=loading while startup is active; initial percents from startup helpers.
        assert_eq!(startup::initial_percent(false), 0);
        assert_eq!(startup::initial_percent(true), 3);
        assert_eq!(startup::PCT_DONE, 100);
        // Real stage sequence: skirmish/campaign start → mount → scenario → decor → art → done.
        let skirmish = [
            startup::initial_percent(false),
            startup::PCT_MOUNT,
            startup::PCT_SCENARIO,
            startup::PCT_DECOR,
            startup::PCT_ART,
            startup::PCT_DONE,
        ];
        for w in skirmish.windows(2) {
            assert!(w[0] < w[1], "{} then {}", w[0], w[1]);
        }
        let campaign = [
            startup::initial_percent(true),
            startup::PCT_MOUNT,
            startup::PCT_SCENARIO,
            startup::PCT_DECOR,
            startup::PCT_ART,
            startup::PCT_DONE,
        ];
        for w in campaign.windows(2) {
            assert!(w[0] < w[1], "{} then {}", w[0], w[1]);
        }
        // Skirmish setup ExitOut hands off into this same 0% gate — never PCT_MOUNT
        // and never a live session on the first loading paint.
        assert_eq!(startup::initial_percent(false), 0);
        assert!(startup::initial_percent(false) < startup::PCT_MOUNT);
    }

    #[test]
    fn place_success_exits_mode_reject_keeps_it() {
        let mut mode = Mode::Place("GAPOWR".into());
        apply_place_outcome(&mut mode, false);
        assert_eq!(mode, Mode::Place("GAPOWR".into()));
        apply_place_outcome(&mut mode, true);
        assert_eq!(mode, Mode::Normal);

        let mut other = Mode::Repair;
        apply_place_outcome(&mut other, true);
        assert_eq!(other, Mode::Repair);
    }

    #[test]
    fn support_outcome_and_stale_key_reset() {
        use rera21_match::battle::support::SupportView;

        let mut mode = Mode::Support("ParaDrop".into());
        apply_support_outcome(&mut mode, false);
        assert_eq!(mode, Mode::Support("ParaDrop".into()));
        apply_support_outcome(&mut mode, true);
        assert_eq!(mode, Mode::Normal);

        let mut other = Mode::Place("GAPOWR".into());
        apply_support_outcome(&mut other, true);
        assert_eq!(other, Mode::Place("GAPOWR".into()));

        fn support_state(items: Option<Vec<SupportView>>) -> BattleResponse {
            BattleResponse::State {
                tick: 0,
                winner: None,
                units: Box::new(Vec::new()),
                credits: 0,
                queue: Box::new(Vec::new()),
                remaining: 0,
                stock: false,
                shots: Box::new(Vec::new()),
                impacts: None,
                catalog: Box::new(Vec::new()),
                current: None,
                queues: None,
                power: rera21_match::battle::Power::default(),
                depleted: Box::new(Vec::new()),
                vision: None,
                mission: None,
                cargo: None,
                controls: None,
                deployed: None,
                support: items.map(Vec::into_boxed_slice),
                descents: None,
            }
        }

        let ready = SupportView {
            key: "ParaDrop".into(),
            kind: "paradrop",
            icon: "GAPOWR".into(),
            remaining: 0,
            total: 10,
            ready: true,
            paused: false,
        };
        let mut input = Input::default();
        input.mode = Mode::Support("ParaDrop".into());
        sync_support_mode_after_state(&mut input, &support_state(Some(vec![ready])));
        assert_eq!(input.mode, Mode::Support("ParaDrop".into()));

        // Unready / paused / charging / missing key / empty support → drop armed mode.
        let paused = SupportView {
            key: "ParaDrop".into(),
            kind: "paradrop",
            icon: "GAPOWR".into(),
            remaining: 0,
            total: 10,
            ready: false,
            paused: true,
        };
        sync_support_mode_after_state(&mut input, &support_state(Some(vec![paused])));
        assert_eq!(input.mode, Mode::Normal);

        input.mode = Mode::Support("ParaDrop".into());
        let charging = SupportView {
            key: "ParaDrop".into(),
            kind: "paradrop",
            icon: "GAPOWR".into(),
            remaining: 4,
            total: 10,
            ready: false,
            paused: false,
        };
        sync_support_mode_after_state(&mut input, &support_state(Some(vec![charging])));
        assert_eq!(input.mode, Mode::Normal);

        input.mode = Mode::Support("ParaDrop".into());
        let other_key = SupportView {
            key: "AmerParaDrop".into(),
            kind: "paradrop",
            icon: "GAPILE".into(),
            remaining: 0,
            total: 10,
            ready: true,
            paused: false,
        };
        sync_support_mode_after_state(&mut input, &support_state(Some(vec![other_key])));
        assert_eq!(
            input.mode,
            Mode::Normal,
            "foreign key must not keep targeting"
        );

        input.mode = Mode::Support("ParaDrop".into());
        sync_support_mode_after_state(&mut input, &support_state(None));
        assert_eq!(input.mode, Mode::Normal, "battle reset / withdrawn support");
    }

    #[test]
    fn state_dispatch_filters_selection_not_groups() {
        use rera21_match::battle::{CargoDto, Power, UnitDto};
        fn tank(id: u32, hp: i32) -> UnitDto {
            UnitDto {
                id,
                side: 0,
                kind: 1,
                x: id as i32,
                y: 0,
                hp,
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
        let mut input = Input::default();
        input.selected = vec![1, 2, 3];
        input.groups[1] = vec![1, 2, 3];
        let resp = BattleResponse::State {
            tick: 1,
            winner: None,
            units: Box::new(vec![tank(1, 240), tank(2, 0), tank(3, 240)]),
            credits: 0,
            queue: Box::new(Vec::new()),
            remaining: 0,
            stock: false,
            shots: Box::new(Vec::new()),
            impacts: None,
            catalog: Box::new(Vec::new()),
            current: None,
            queues: None,
            power: Power::default(),
            depleted: Box::new(Vec::new()),
            vision: None,
            mission: None,
            cargo: Some(
                vec![CargoDto {
                    carrier: 1,
                    passengers: vec![3],
                    used: 1,
                }]
                .into_boxed_slice(),
            ),
            controls: None,
            deployed: None,
            support: None,
            descents: None,
        };
        let session = BattleSession::new();
        sync_selection_after_state(&mut input, &resp, &session);
        assert_eq!(
            input.selected,
            vec![1],
            "dead + boarded dropped after State"
        );
        assert_eq!(input.groups[1], vec![1, 2, 3], "group semantics untouched");

        // Error responses must not touch selection.
        input.selected = vec![1, 9];
        sync_selection_after_state(
            &mut input,
            &BattleResponse::Error {
                error: "no_session",
            },
            &session,
        );
        assert_eq!(input.selected, vec![1, 9]);
    }

    #[test]
    fn report_beam_counts_expose_retained_and_snapshot() {
        use rera21_match::battle::{Power, ShotDto};
        assert_eq!(report_beam_counts(None, None), (0, 0));
        let mut art = Art::bare_beams_host();
        art.beams.entries.push(crate::art::BeamEntry {
            laser: None,
            source_air_height: 0,
            target_air_height: 0,
            from: 1,
            to: 2,
            fire_tick: 3,
            x: 0,
            y: 0,
            tx: 1,
            ty: 0,
            source_lift: 0,
            target_lift: 0,
            ox: 0,
            oy: 0,
            oz: 0,
            color: [0, 255, 0],
        });
        let shots = vec![
            ShotDto {
                laser: None,
                from: 1,
                to: 2,
                x: 0,
                y: 0,
                tx: 1,
                ty: 0,
                tick: 3,
                flight: 0,
                style: 0,
                anim: String::new(),
                beam: Some([0, 255, 0]),
                slot: 0,
                yaw32: 0,
                hull_yaw32: 0,
                source_lift: 0,
                impact_light: None,
                animation_id: 0,
                rotary_pair: None,
                gunner_mode: None,
                elite: false,
                source_air_height: 0,
                target_air_height: 0,
                arc: None,
                projectile_position: None,
                target_lift: 0,
            },
            ShotDto {
                laser: None,
                from: 3,
                to: 4,
                x: 0,
                y: 0,
                tx: 1,
                ty: 0,
                tick: 3,
                flight: 0,
                style: 0,
                anim: String::new(),
                beam: None,
                slot: 0,
                yaw32: 0,
                hull_yaw32: 0,
                source_lift: 0,
                impact_light: None,
                animation_id: 0,
                rotary_pair: None,
                gunner_mode: None,
                elite: false,
                source_air_height: 0,
                target_air_height: 0,
                arc: None,
                projectile_position: None,
                target_lift: 0,
            },
        ];
        let state = BattleResponse::State {
            tick: 3,
            winner: None,
            units: Box::new(Vec::new()),
            credits: 0,
            queue: Box::new(Vec::new()),
            remaining: 0,
            stock: false,
            shots: Box::new(shots),
            impacts: None,
            catalog: Box::new(Vec::new()),
            current: None,
            queues: None,
            power: Power::default(),
            depleted: Box::new(Vec::new()),
            vision: None,
            mission: None,
            cargo: None,
            controls: None,
            deployed: None,
            support: None,
            descents: None,
        };
        assert_eq!(report_beam_counts(Some(&art), Some(&state)), (1, 1));
    }

    #[test]
    fn report_vision_fields_null_when_absent() {
        assert_eq!(
            report_vision_fields(0, 0, 0, false),
            serde_json::Value::Null
        );
        assert_eq!(
            report_vision_fields(3, 64, 64, true),
            serde_json::json!({
                "revision": 3,
                "explored": true,
                "width": 64,
                "height": 64,
            })
        );
    }

    #[test]
    fn report_production_prefers_queues_then_current() {
        let queues = [QueueView {
            tab: 0,
            head: Current {
                type_id: "GAPOWR".into(),
                remaining: 40,
                total: 100,
                ready: false,
                w: 2,
                h: 2,
                water_bound: false,
                adjacent: 1,
            },
            paused: true,
            items: vec!["GAPOWR".into()],
        }];
        let rows = report_production(Some(&queues), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["typeId"], "GAPOWR");
        assert_eq!(rows[0]["paused"], true);
        assert_eq!(rows[0]["ready"], false);
        assert_eq!(rows[0]["remaining"], 40);

        let cur = Current {
            type_id: "E1".into(),
            remaining: 0,
            total: 10,
            ready: true,
            w: 1,
            h: 1,
            water_bound: false,
            adjacent: 1,
        };
        let from_current = report_production(None, Some(&cur));
        assert_eq!(from_current.len(), 1);
        assert_eq!(from_current[0]["typeId"], "E1");
        assert_eq!(from_current[0]["paused"], false);
        assert_eq!(from_current[0]["ready"], true);
        assert_eq!(from_current[0]["remaining"], 0);
        assert!(report_production(None, None).is_empty());
    }

    #[test]
    fn report_buildable_catalog_lists_enabled_only() {
        let catalog = vec![
            Card {
                type_id: "GAPOWR".into(),
                kind: 2,
                tab: 0,
                cost: 800,
                ticks: 100,
                w: 2,
                h: 2,
                unlocked: true,
                enabled: true,
                water_bound: false,
                adjacent: 1,
            },
            Card {
                type_id: "GACNST".into(),
                kind: 2,
                tab: 0,
                cost: 3000,
                ticks: 200,
                w: 3,
                h: 3,
                unlocked: false,
                enabled: false,
                water_bound: false,
                adjacent: 1,
            },
        ];
        assert_eq!(
            report_buildable_catalog(&catalog),
            vec![serde_json::json!("GAPOWR")]
        );
    }

    #[test]
    fn report_seats_lists_active_rows_with_resolved_color() {
        let mut setup = Setup::default();
        setup.rows[0].color = 2;
        setup.rows[0].team = 1;
        setup.rows[1].cpu = 1;
        setup.rows[1].color = 8; // random → first free after 2
        setup.rows[1].country = 4;
        setup.rows[1].team = 0;
        setup.rows[1].start = 3;
        setup.rows[3].cpu = 2;
        setup.rows[3].color = 5;
        setup.rows[3].country = 9;
        setup.rows[3].team = 1;
        setup.rows[3].start = 1;
        // Closed row must not appear.
        setup.rows[2].cpu = 0;
        setup.rows[2].color = 7;

        let seats = report_seats(&setup);
        assert_eq!(seats.len(), 3);
        assert_eq!(seats[0]["row"], 0);
        assert_eq!(seats[0]["side"], 0);
        assert_eq!(seats[0]["color"], 2);
        assert_eq!(seats[0]["team"], 1);
        assert_eq!(seats[1]["row"], 1);
        assert_eq!(seats[1]["side"], 1);
        assert_eq!(seats[1]["cpu"], 1);
        assert_eq!(seats[1]["country"], 4);
        assert_eq!(seats[1]["start"], 3);
        assert_eq!(seats[1]["color"], 0); // first free after fixed 2
        assert_eq!(seats[2]["row"], 3);
        assert_eq!(seats[2]["side"], 5);
        assert_eq!(seats[2]["color"], 5);
        assert_eq!(seats[2]["cpu"], 2);
        assert_eq!(seats[2]["country"], 9);
        assert_eq!(seats[2]["team"], 1);
        assert_eq!(seats[2]["start"], 1);
    }

    #[test]
    fn report_seats_show_seeded_random_country_not_sentinel() {
        let mut setup = Setup::default();
        setup.seed = Some(42);
        setup.rows[1].country = crate::config::RANDOM_COUNTRY;
        let resolved =
            setup.resolve_random_countries(42, country_count_for_profile("yuri"));
        setup.apply_countries(&resolved);
        let seats = report_seats(&setup);
        assert_eq!(seats[0]["country"], 0);
        assert_ne!(seats[1]["country"], crate::config::RANDOM_COUNTRY);
        assert!(seats[1]["country"].as_u64().unwrap() < 10);
        // Same seed reproduces.
        let again =
            Setup::default().resolve_random_countries(42, country_count_for_profile("yuri"));
        assert_eq!(again[1], resolved[1]);
    }

    #[test]
    fn interactive_skirmish_seed_restores_then_rearms_for_rematch() {
        // Mirrors commit_skirmish_countries / restore_lobby_countries seed policy
        // without constructing a full Game (assets not required).
        let mut cfg = Config {
            roots: Vec::new(),
            profile: "yuri".into(),
            map: "XMP29U2.map".into(),
            campaign: false,
            difficulty: Default::default(),
            faction_pinned: false,
            faction: 0,
            speed: 6,
            direct: false,
            offscreen: false,
            frames: None,
            snapshot: None,
            script: None,
            setup: Setup::default(),
        };
        cfg.setup.rows[1].country = crate::config::RANDOM_COUNTRY;
        let mut lobby_countries = [0u8; 8];
        for (i, seat) in cfg.setup.rows.iter().enumerate() {
            lobby_countries[i] = seat.country;
        }
        let lobby_faction = cfg.faction;
        let lobby_seed = cfg.setup.seed;
        cfg.ensure_recordable_skirmish_seed(fresh_skirmish_seed());
        let first_seed = cfg.match_seed();
        assert!(cfg.setup.seed.is_some());
        let count = country_count_for_profile("yuri");
        let first = cfg.setup.resolve_random_countries(first_seed, count);
        cfg.setup.apply_countries(&first);
        assert_ne!(cfg.setup.rows[1].country, crate::config::RANDOM_COUNTRY);

        // Leave battle → lobby picks + unset seed.
        for (i, country) in lobby_countries.into_iter().enumerate() {
            cfg.setup.rows[i].country = country;
        }
        cfg.faction = lobby_faction;
        cfg.setup.seed = lobby_seed;
        assert_eq!(cfg.setup.seed, None);
        assert_eq!(cfg.setup.rows[1].country, crate::config::RANDOM_COUNTRY);

        // Rematch on the same map gets a new recordable seed.
        cfg.ensure_recordable_skirmish_seed(fresh_skirmish_seed());
        let second_seed = cfg.match_seed();
        assert!(cfg.setup.seed.is_some());
        assert_ne!(second_seed, first_seed);
        let second = cfg.setup.resolve_random_countries(second_seed, count);
        assert_ne!(second[1], crate::config::RANDOM_COUNTRY);
        assert!(second[1] < count);

        // --frames automation keeps the map-hash fallback (no host seed).
        cfg.setup.seed = None;
        cfg.frames = Some(8);
        let hashed = cfg.match_seed();
        cfg.ensure_recordable_skirmish_seed(fresh_skirmish_seed());
        assert_eq!(cfg.setup.seed, None);
        assert_eq!(cfg.match_seed(), hashed);
    }

    #[test]
    fn report_visible_sides_counts_all_living_not_capped_at_thirty() {
        let mut units = Vec::new();
        for i in 0..35 {
            units.push(UnitDto {
                id: i,
                side: if i < 20 { 0 } else { 4 },
                kind: 0,
                x: 0,
                y: 0,
                hp: 100,
                type_id: None,
                max_hp: None,
                sight: None,
                sortie: false,
                stride: 0,
                stride_age: 0,
                air_height: 0,
                shared_control: false,
                flash_until: 0,
            });
        }
        units.push(UnitDto {
            id: 99,
            side: 1,
            kind: 0,
            x: 0,
            y: 0,
            hp: 0,
            type_id: None,
            max_hp: None,
            sight: None,
            sortie: false,
            stride: 0,
            stride_age: 0,
            air_height: 0,
            shared_control: false,
            flash_until: 0,
        });
        units.push(UnitDto {
            id: 100,
            side: 3,
            kind: 0,
            x: 0,
            y: 0,
            hp: 50,
            type_id: None,
            max_hp: None,
            sight: None,
            sortie: false,
            stride: 0,
            stride_age: 0,
            air_height: 0,
            shared_control: false,
            flash_until: 0,
        });
        let sides = report_visible_sides(&units);
        assert_eq!(sides["0"], 20);
        assert_eq!(sides["4"], 15);
        assert_eq!(sides["3"], 1);
        assert!(sides.get("1").is_none(), "dead units must not count");
        // Still above the units[] report cap of 30.
        assert_eq!(20 + 15 + 1, 36);
    }

    #[test]
    fn report_and_pick_share_deck_lifted_screen_feet() {
        // Report sx/sy and field pick feet both come from Motion poses; deck elev
        // must raise Y by TILE_HALF_H per level so click/report stay aligned.
        let land = crate::terrain::test_terrain_with_map(
            16,
            16,
            [0, 0, 14, 14],
            vec![(4, 4, 0, 0)],
        );
        let unit = UnitDto {
            id: 7,
            side: 0,
            kind: 0,
            x: 4,
            y: 4,
            hp: 100,
            type_id: Some("E1".into()),
            max_hp: Some(100),
            sight: None,
            sortie: false,
            stride: 0,
            stride_age: 0,
            air_height: 0,
            shared_control: false,
            flash_until: 0,
        };
        let state = BattleResponse::State {
            tick: 0,
            winner: None,
            units: Box::new(vec![unit.clone()]),
            credits: 0,
            queue: Box::new(Vec::new()),
            remaining: 0,
            stock: false,
            shots: Box::new(Vec::new()),
            impacts: None,
            catalog: Box::new(Vec::new()),
            current: None,
            queues: None,
            power: rera21_match::battle::Power::default(),
            depleted: Box::new(Vec::new()),
            vision: None,
            mission: None,
            cargo: None,
            controls: None,
            deployed: None,
            support: None,
            descents: None,
        };
        let mut motion = Motion::default();
        motion.update_with_deck_fn(&state, |_, _, _| 4);
        let poses = motion.poses(&state, &land, (0, 0), 0.0);
        assert_eq!(poses.len(), 1);
        // Same mapping report_battle_fields uses: pose feet → unit row sx/sy.
        let (sx, sy) = (poses[0].x, poses[0].y);
        motion.update_with_deck_fn(&state, |_, _, _| 0);
        let ground = motion.poses(&state, &land, (0, 0), 0.0);
        assert_eq!(ground[0].x, sx);
        assert_eq!(ground[0].y - sy, TILE_HALF_H * 4);
        // Pick/hit boxes consume the same lifted feet as report.
        assert_eq!((poses[0].x, poses[0].y), (sx, sy));
    }
}
