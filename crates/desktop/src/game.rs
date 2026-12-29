//! Native desktop match shell: menu ↔ battle, clocked steps, input routing, report.

mod camera;
mod chrono;
mod debrief;
mod hotkeys;
mod pace;
mod panels;
mod plan;
mod pointer;
mod results;
pub(crate) mod saves;
pub(crate) mod selection;
mod startup;
mod target_lines;
mod viewport;

use crate::art::Art;
use crate::asset_setup::{Outcome, Page};
use crate::canvas::Canvas;
use crate::config::{Config, Setup, country_count_for_profile, faction_for_country};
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
use pace::{LocalPace, MatchTime};
use pointer::{Capture, RightDrag};
use rera21_match::battle::{
    BattleResponse, BattleSession, Card, Current, QueueView, Request, UnitDto, fresh_skirmish_seed,
};
use startup::{Parts, Startup};
use std::collections::BTreeMap;
use std::time::Instant;
use target_lines::{DrawView, MoveStamp, TargetLines};
pub(crate) use viewport::Field;

pub(crate) const BATTLE_W: i32 = 1112;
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

/// The latest order given on the battlefield, for the report of a scripted run.
#[derive(Clone, Copy)]
struct FieldAction {
    tick: u32,
    kind: &'static str,
    target: Option<(i32, i32)>,
}

/// Orchestrates library, menu, battle session, HUD, motion, and the battle clock.
pub struct Game {
    pub(crate) display: crate::display::DisplayState,
    viewport: viewport::Viewport,
    pub quit: bool,
    pub(crate) asset_page: Option<Page>,
    audio: crate::audio::Audio,
    intro_pending: bool,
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
    last_field_action: Option<FieldAction>,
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
    /// What follows a mission, from its films to the next scenario.
    debrief: Option<debrief::Debrief>,
    /// When the result was announced, and when the battle then stopped.
    declared_at: Option<Instant>,
    over_at: Option<Instant>,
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
    pointer: (i32, i32),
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
    fn take_current(
        &mut self,
        tick: u32,
        camera: (i32, i32),
        pointer: (i32, i32),
    ) -> Option<BattleView> {
        let ready = self.ready.take()?;
        if (ready.tick, ready.camera, ready.pointer) == (tick, camera, pointer) {
            Some(ready)
        } else {
            self.intermediate = Some(ready);
            None
        }
    }

    fn drawn_feet(&self) -> scene::DrawnFeet<'_> {
        let last = self
            .ready
            .as_ref()
            .or(self.intermediate.as_ref())
            .or(self.displayed.as_ref());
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
        self.slots[index] = Some(MoveInput {
            stamp,
            released,
            painted: false,
        });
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
        let profile = crate::library::ProfileId::parse(&cfg.profile).ok_or("Unknown profile")?;
        let interactive = cfg.interactive();
        let (lib, page) = if cfg.manage_mods {
            (Library::empty(profile), Some(Page::new_mods(&cfg, None)))
        } else if cfg.roots.is_empty() && !cfg.direct {
            (
                Library::empty(profile),
                Some(Page::startup(profile, interactive)),
            )
        } else {
            match crate::mod_session::mount(&cfg) {
                Ok(lib) => (lib, None),
                Err(e) if interactive && !cfg.direct && cfg.mod_id.is_some() => {
                    (Library::empty(profile), Some(Page::new_mods(&cfg, Some(e))))
                }
                Err(e) if interactive && !cfg.direct => (
                    Library::empty(profile),
                    Some(Page::new(profile, &[], true, Some(e))),
                ),
                Err(e) => return Err(e),
            }
        };
        Self::with_library(cfg, lib, page)
    }

    fn with_library(
        cfg: Config,
        mut lib: Library,
        asset_page: Option<Page>,
    ) -> Result<Self, String> {
        let audio = crate::audio::Audio::open(
            &mut lib,
            &cfg.profile,
            cfg.offscreen || asset_page.is_some(),
        );
        let direct = cfg.direct;
        // Direct mode never builds a Menu (avoids starting the backdrop decoder).
        let menu = if direct || asset_page.is_some() {
            None
        } else {
            Some(Menu::new(&lib, &cfg))
        };
        let mut clock = LocalPace::default();
        clock.set_local_speed(cfg.local_speed());
        let mut game = Self {
            display: crate::display::DisplayState::load(),
            viewport: viewport::Viewport::default(),
            quit: false,
            asset_page,
            intro_pending: menu.is_some(),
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
            debrief: None,
            declared_at: None,
            over_at: None,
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

    pub(crate) fn draw_title(
        &self,
        c: &mut Canvas,
        width: u32,
        notice: Option<crate::branding::CopyNotice>,
    ) {
        if let Some(menu) = &self.menu {
            menu.draw_title(&self.lib, c, width, notice);
        }
    }

    fn replace_game(&mut self, mut next: Self) {
        std::mem::swap(&mut self.display, &mut next.display);
        *self = next;
    }

    fn manage_assets(&mut self) {
        let profile = crate::library::ProfileId::parse(&self.cfg.profile).expect("loaded profile");
        let page = Page::new_assets(&self.cfg, None);
        // Release all mounted data, movie readers and playback before allowing removal.
        self.replace_game(
            Self::with_library(self.cfg.clone(), Library::empty(profile), Some(page))
                .expect("opening setup never starts a battle"),
        );
    }

    fn manage_mods(&mut self, error: Option<String>) {
        let profile = self.lib.profile();
        let page = Page::new_mods(&self.cfg, error);
        self.replace_game(
            Self::with_library(self.cfg.clone(), Library::empty(profile), Some(page))
                .expect("the MOD library is a menu screen"),
        );
    }

    pub(crate) fn dropped_file(&mut self, path: &std::path::Path) {
        if self.asset_page.is_none()
            && self
                .menu
                .as_ref()
                .is_some_and(|m| m.page() == "main" && !m.transitioning())
            && !self.is_loading()
        {
            self.manage_mods(None);
        }
        if let Some(page) = &mut self.asset_page {
            page.choose(path);
        }
    }

    fn asset_outcome(&mut self, outcome: Outcome) {
        let mut cfg = self.cfg.clone();
        let (profile, roots, digest, lib) = match outcome {
            Outcome::Quit => {
                self.quit = true;
                return;
            }
            Outcome::Return => {
                cfg.manage_mods = false;
                match Self::new(cfg) {
                    Ok(game) => self.replace_game(game),
                    Err(error) => self.manage_mods(Some(error)),
                }
                return;
            }
            Outcome::Start(profile, roots, lib) => (profile, roots, None, lib),
            Outcome::PlayMod(profile, roots, entry, lib) => {
                (profile, roots, entry.map(|e| e.digest), lib)
            }
        };
        // A switch also drops the old lobby, per-map caches and command journal.
        cfg.roots = roots;
        cfg.mod_id = digest;
        cfg.profile = profile.name().into();
        cfg.map = crate::config::default_map_for_profile(&cfg.profile).into();
        cfg.faction = 0;
        cfg.faction_pinned = false;
        cfg.campaign = false;
        cfg.mission_globals = 0;
        let seed = cfg.setup.seed;
        cfg.setup = Setup {
            seed,
            assists: crate::settings::load_assists(),
            ..Default::default()
        };
        let next = Self::with_library(cfg, *lib, None).expect("setup enters the menu");
        if let Err(error) = crate::mod_session::remember(profile, next.cfg.mod_id.clone()) {
            self.manage_mods(Some(error));
        } else {
            self.replace_game(next);
        }
    }

    /// Moving off the canvas cancels a gesture, preserving the current orders and selection.
    pub fn leave_canvas(&mut self) {
        if let Some(page) = &mut self.asset_page {
            page.cancel_press();
        }
        self.hud.cancel_panel_press();
        if let Some(results) = &mut self.results {
            results.cancel_press();
        }
        self.cancel_debrief_press();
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

    pub fn pointer_with_alt(
        &mut self,
        action: &str,
        x: i32,
        y: i32,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) {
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
                self.shell_pointer(
                    if action == "rightdown" {
                        "right"
                    } else {
                        action
                    },
                    x,
                    y,
                );
            }
            return;
        }

        if self.hud.menu {
            self.panel_pointer(action, x, y);
            return;
        }
        let zone = self.viewport.field.zone(x, y, self.hud.menu);
        let (fx, fy) = self.viewport.field.point((x, y));
        let block_field = self.hud.menu || self.hud.paused;
        self.input.hover = (fx, fy);
        if zone == PressOrigin::Hud
            && matches!(action, "down" | "up" | "rightdown" | "right")
            && let Some(state) = self.state.as_ref()
        {
            self.hud.sync_catalog_input(state);
        }
        if matches!(action, "down" | "rightdown" | "right") {
            if self.press_origin.is_some() {
                return;
            }
            self.mouse_scroll.stop();
            if matches!(zone, PressOrigin::Field | PressOrigin::Bar) {
                self.hud.clear_hover_tip_state();
            }
        }
        match action {
            "move" if !block_field && matches!(self.press_origin, Some(Capture::Field)) => {
                // Track the physical pointer even over chrome. Only the
                // marquee's endpoint is clipped to the tactical surface.
                self.input.motion(fx, fy);
            }
            "down" => {
                self.input.abort_press();
                self.press_origin = match zone {
                    PressOrigin::Field if block_field => None,
                    PressOrigin::Field => {
                        if let Some(node) = self.waypoint_at((fx, fy)) {
                            Some(Capture::Waypoint(node))
                        } else {
                            let icon = self.press_icon(fx, fy);
                            self.input.begin_press(fx, fy, icon);
                            Some(Capture::Field)
                        }
                    }
                    PressOrigin::Hud if self.radar_order(x, y).is_some() => Some(Capture::Radar),
                    PressOrigin::Hud if self.center_on_radar(x, y) => None,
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
                    let released = self.waypoint_at((fx, fy));
                    let revision = self.plan.revision();
                    self.join_or_select_node(pressed, released);
                    self.plan_feedback();
                    if revision != self.plan.revision() {
                        self.audio.general("addplanningmodecommandsound");
                    }
                }
                Some(Capture::Field) if !block_field => self.field_up(fx, fy, shift, ctrl),
                Some(Capture::Radar) if !block_field => {
                    if let Some((input, mut request)) = self.radar_order(x, y) {
                        self.nav.interrupt();
                        self.input = input;
                        self.plan.deselect();
                        let other = self
                            .session
                            .as_ref()
                            .and_then(|s| s.split_resource_click(&mut request));
                        self.dispatch(request);
                        if let Some(order) = other {
                            self.dispatch(order);
                        }
                    }
                }
                Some(Capture::Hud(press))
                    if !press.on_press()
                        && zone == PressOrigin::Hud
                        && self.hud.still_over_control(&press, x, y) =>
                {
                    self.hud_pointer(x, y)
                }
                Some(Capture::Bar((sx, sy)))
                    if zone == PressOrigin::Bar
                        && !block_field
                        && self
                            .bar
                            .as_ref()
                            .is_some_and(|bar| bar.same_control((sx, sy), (x, y))) =>
                {
                    self.bar_pointer(x, y, ctrl);
                }
                _ => self.input.abort_press(),
            },
            "rightdown" | "right" => {
                if zone == PressOrigin::Bar {
                    if let Some(crate::commands::Command::Team(_, n)) =
                        self.bar.as_ref().and_then(|bar| bar.hit(x, y))
                    {
                        self.input.groups[n as usize].clear();
                        self.nav.group = None;
                    }
                } else if zone == PressOrigin::Hud && !self.center_on_radar(x, y) {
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

    fn wheel(&mut self, up: bool) {
        if self.is_loading() {
            return;
        }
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
        if let Some(page) = &mut self.asset_page {
            if let Some(outcome) = page.frame(c) {
                self.asset_outcome(outcome);
            }
            return None;
        }
        if std::mem::take(&mut self.intro_pending) {
            self.audio.screen("intro");
        }
        if let Some(BattleResponse::State { mission, .. }) = self.state.as_ref() {
            self.hud.post_mission_texts(mission.as_deref());
        }
        if let Some((at, key, fallback)) = self.plan.take_prompt()
            && let Some(art) = self.art.as_ref()
        {
            self.hud.plan_notice(at, key, fallback, art.message_color());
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
                menu.draw_with_display(c, &self.cfg, self.hover.unwrap_or((0, 0)), &self.display);
                if leaving && !menu.transitioning() {
                    self.audio.general("guimoveinsound");
                }
                // Setup ExitOut finished: one-shot signal for queue_menu_load.
                menu.take_load_ready()
            } else {
                false
            };
            if load_ready {
                self.queue_menu_load();
                if self.is_loading() {
                    self.frame_loading(c);
                }
                return None;
            }
            if let Some(msg) = self.message.as_deref() {
                c.text(msg, 24, 920, 14, [255, 180, 120, 255]);
            }
            return None;
        }

        if self.draw_results(c) || self.draw_debrief(c) {
            return None;
        }

        let cam_dt = if dt_ms.is_finite() && dt_ms > 0.0 {
            dt_ms.min(100.0)
        } else {
            0.0
        };
        // Focus loss clears held keys and hover without stopping camera cues.
        if !self.hud.menu && !self.hud.paused && !self.closing() && cam_dt > 0.0 {
            self.apply_edge_scroll(cam_dt);
        }

        // Mission movement follows simulation steps even when paints are skipped.
        if !self.hud.menu {
            (self.cam, self.script_cam) = self.project_script_camera();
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
        if let (Some(state), Some(land)) = (&self.state, &self.land) {
            if let (Some(session), Some(art)) = (&self.session, &mut self.art) {
                self.audio
                    .super_layers(state, session, art, &self.lib, land, self.cam);
            }
            self.audio.ambient(state, land, self.cam);
            if let Some(session) = self.session.as_ref() {
                self.audio.charges(session, land, self.cam);
            }
        }
        let new_move = self.draw_battle(c);
        if !self.hud.menu
            && let Some(art) = &self.art
        {
            self.audio.animation_sounds(art.animation_sources());
        }
        if self
            .pending_order_tick
            .is_some_and(|issued| issued != self.tick())
        {
            self.pending_order_tick = None;
        }
        if let Some(start) = draw_start {
            self.timing_ms.1 = start.elapsed().as_secs_f64() * 1000.0;
        }
        Some(BattleFrame { new_move })
    }

    pub(crate) fn running(&self) -> bool {
        self.host_available
            && !self.hud.paused
            && !self.hud.menu
            && !self.skip_frame_dt
            && !self.is_loading()
            && self.session.is_some()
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

    pub(crate) fn presentation_period(
        &self,
        frame: std::time::Duration,
    ) -> Option<std::time::Duration> {
        self.clock
            .presentation_period(frame)
            .filter(|_| self.running())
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
    pub(crate) fn pump_clock(
        &mut self,
        now: Instant,
        paint: Instant,
        shown_tick: u32,
    ) -> Option<Instant> {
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
        !self.in_shell()
            && !self.is_loading()
            && self
                .art
                .as_ref()
                .is_some_and(|art| art.drew_effect(name, first))
    }

    /// Single-line acceptance JSON; built only here (never on the hot path).
    pub fn report(&self) -> String {
        let tick = self.tick();
        let speed = if self.in_shell() || self.is_loading() {
            self.cfg.local_speed()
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
        let loading_percent = self
            .startup
            .as_ref()
            .map(|s| s.percent)
            .or_else(|| self.saves.progress());
        let (beams, shot_beams) = report_beam_counts(self.art.as_ref(), self.state.as_ref());
        let mut vehicles = Vec::new();
        let mut surfaces = Vec::new();
        let mut mounts = Vec::new();
        let mut unlocked = Vec::new();
        let mut occupied = Vec::new();
        let mut parked = Vec::new();
        let mut orders = Vec::new();
        let mut charges = Vec::new();
        let mut deployed_ids = &[][..];
        let mut light_probe = None;
        if let (
            Some(s),
            Some(BattleResponse::State {
                units, deployed, ..
            }),
        ) = (&self.session, &self.state)
        {
            use rera21_match::battle::OrderTarget;
            deployed_ids = deployed.as_deref().unwrap_or_default();
            if let Some(u) = selected
                .first()
                .and_then(|id| units.iter().find(|u| u.id == *id))
            {
                let row = |dx, dy| {
                    std::array::from_fn::<_, 13, _>(|d| {
                        s.radiation_at(u.x + dx * d as i32, u.y + dy * d as i32)
                    })
                };
                light_probe = Some(serde_json::json!({"origin":[u.x,u.y],
                    "x":row(1,0), "y":row(0,1), "diagonal":row(1,1)}));
            }
            for &id in selected {
                match s.player_order_target(id) {
                    Some(OrderTarget::Approach { target }) => {
                        orders.push(serde_json::json!([id, "approach", target]))
                    }
                    Some(OrderTarget::AttackGround { x, y }) => {
                        orders.push(serde_json::json!([id, "attackGround", x, y]))
                    }
                    Some(OrderTarget::Move { x, y }) => {
                        orders.push(serde_json::json!([id, "move", x, y]))
                    }
                    Some(OrderTarget::Attack { target }) => {
                        orders.push(serde_json::json!([id, "attack", target]))
                    }
                    Some(OrderTarget::Repair { target }) => {
                        orders.push(serde_json::json!([id, "repair", target]))
                    }
                    None => {}
                }
            }
            for unit in units.iter() {
                if let Some(left) = s.charge_ticks(unit.id) {
                    charges.push((unit.id, left));
                }
            }
        }
        if let (
            Some(s),
            Some(BattleResponse::State {
                units,
                catalog,
                cargo,
                ..
            }),
        ) = (&self.session, &self.state)
        {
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
                if s.in_tank_berth(u.id) {
                    parked.push(u.id);
                }
                let mine = s.miner_view(u.id).map(|m| {
                    serde_json::json!({
                        "ore":m.ore,"gems":m.gems,"capacity":m.capacity,
                        "gathering":m.gathering,"unloading":m.unloading
                    })
                });
                vehicles.push(serde_json::json!({"id":u.id,"hull":s.body_yaw32(u.id),"turret":s.turret_yaw32(u.id),"mine":mine}));
            }
            unlocked.extend(catalog.iter().filter(|c| c.unlocked).map(|c| &c.type_id));
            if let Some(rows) = cargo {
                occupied.extend(rows.iter().map(|r| (r.carrier, r.passengers.len())));
            }
        }
        // Only inspect the filtered snapshot. Scripted captures share this path
        // with live rendering and never query hidden combatants.
        let (shots, impacts, altitude) = match self.state.as_ref() {
            Some(BattleResponse::State {
                shots,
                impacts,
                units,
                ..
            }) => {
                let heights = units
                    .iter()
                    .filter(|u| u.air_height != 0)
                    .map(|u| [u.id, u.air_height])
                    .collect::<Vec<_>>();
                (
                    shots.as_slice(),
                    impacts.as_deref().map_or(&[][..], Vec::as_slice),
                    heights,
                )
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
            "fieldAction":self.last_field_action.map(|a| (a.tick, a.kind, a.target)),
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
        value["viewport"] = self.viewport.report();
        value["parked"] = serde_json::json!(parked);
        if let Some(BattleResponse::State {
            descents, support, ..
        }) = self.state.as_ref()
        {
            value["descents"] = serde_json::json!(descents);
            value["support"] = serde_json::json!(support);
        }
        if !self.cfg.campaign && !self.cfg.setup.assists.disabled() {
            value["skirmishAssists"] = serde_json::json!(self.cfg.setup.assists);
        }
        if let Some(digest) = &self.cfg.mod_id {
            value["modDigest"] = serde_json::json!(digest);
        }
        value["inspected"] = serde_json::json!(self.input.inspected);
        value["groups"] = serde_json::json!(&self.input.groups);
        if let Some(BattleResponse::State {
            mission: Some(m), ..
        }) = &self.state
        {
            value["missionTexts"] = serde_json::json!(m.texts);
            value["syncStamp"] =
                serde_json::json!(self.session.as_ref().and_then(BattleSession::sync_stamp));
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
            let missiles: Vec<_> = session
                .visible_missiles()
                .iter()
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
        if self.asset_page.is_some() {
            return "game-data";
        }
        if self.results.is_some() {
            return "score";
        }
        if let Some(page) = self.debrief_page() {
            return page;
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
        if let Some(page) = &mut self.asset_page {
            return page.pointer(action, x, y);
        }
        let start = {
            let Some(menu) = self.menu.as_mut() else {
                return;
            };
            let phase = menu.transitioning();
            let page = menu.page();
            let dropdown = menu.dropdown();
            let flags = self.cfg.setup.flags;
            // Borrow Library only for gallery open / availability refresh.
            let start = menu.pointer_with_display(
                action,
                x,
                y,
                &mut self.cfg,
                &self.lib,
                &mut self.display,
            );
            if page == "setup" && action == "down" && flags != self.cfg.setup.flags {
                self.audio.general("guicheckboxsound");
            }
            self.audio.dropdown_change(dropdown, menu.dropdown());
            if action == "up"
                && (start || page != menu.page() || !phase && menu.transitioning() || menu.quit)
            {
                self.audio.general("guimainbuttonsound");
                if menu.transitioning() {
                    self.audio.general("guimoveoutsound");
                }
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
        if let Some(page) = &mut self.asset_page {
            return page.key(key);
        }
        let start = {
            let Some(menu) = self.menu.as_mut() else {
                return;
            };
            let dropdown = menu.dropdown();
            let start = menu.key_with_display(key, &mut self.cfg, &mut self.display);
            self.audio.dropdown_change(dropdown, menu.dropdown());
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
        if self
            .menu
            .as_mut()
            .is_some_and(|menu| menu.begin_briefing(&self.lib, &self.cfg))
        {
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
            mut land,
            mut session,
            state,
            mut decor,
            mut art,
            fog,
            motion,
            input,
            mut hud,
            bar,
        } = parts;
        hud.show_structure_announcements(&mut session);
        art.start_ore_twinkles(&self.lib, &mut session);
        session.drain_mineral_updates(|x, y, id, data| decor.apply_mineral_update(x, y, id, data));
        if let Some(view) = session.map_view().filter(|&view| view != land.view()) {
            land.reopen(view);
        }
        decor.sync_radar(&session, land.radar_mut());
        self.begin_view();
        let lim = self.viewport.field.limits(&land);
        let focus = home
            .and_then(|id| land.map.waypoints.get(&id))
            .and_then(|&at| camera::focus(&land, at, (0, 0), 0))
            .or_else(|| player_home_world(&session))
            .or_else(|| opening_unit(&state).map(|u| land.world(u.x, u.y)))
            .unwrap_or_default();
        let cam = clamp_cam(lim, field_centered_camera(focus));
        decor.set_depth_origin(cam);
        self.clock.set_local_speed(self.cfg.local_speed());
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
        self.nav = Default::default();
        self.input = input;
        if let Some(state) = &self.state {
            self.audio
                .battle(&self.lib, hud.rules_ini(), self.cfg.faction, state);
        }
        self.mouse_scroll =
            pointer::Scroll::new(self.lib.profile_settings().as_ref(), hud.rules_ini());
        self.hud = hud;
        self.hud.set_panel_lines(self.show_action_lines);
        self.art = Some(art);
        self.bar = Some(bar);
        self.bind_field();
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
                        self.sync_field(c);
                        self.draw_battle(c);
                    }
                    Err(err) => self.abandon_load(err, c),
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
            Err(err) => self.abandon_load(err, c),
        }
    }

    fn draw_shell_message(&mut self, c: &mut Canvas) {
        c.clear([12, 14, 22, 255]);
        if let Some(menu) = self.menu.as_mut() {
            menu.draw_with_display(c, &self.cfg, self.hover.unwrap_or((0, 0)), &self.display);
        }
        if let Some(msg) = self.message.as_deref() {
            c.text(msg, 24, 920, 14, [255, 180, 120, 255]);
        }
    }

    /// Release everything that belongs to one battle.
    fn clear_battle(&mut self) {
        self.saves = Default::default();
        self.results = None;
        self.debrief = None;
        self.declared_at = None;
        self.over_at = None;
        self.session = None;
        self.land = None;
        self.ground = Default::default();
        self.state = None;
        self.art = None;
        self.decor = None;
        self.fog = Fog::default();
        self.clear_keys();
        self.nav = Default::default();
        self.input = Input::default();
        self.motion = Motion::default();
        self.hud = Hud::default();
        self.bar = None;
        self.cam = (0_i32, 0_i32);
        self.cam_lim = ((0_i32, 0_i32), (0_i32, 0_i32));
        self.clock.set_local_speed(self.cfg.local_speed());
        self.clock.reset();
        self.match_time = MatchTime::default();
        self.pending_order_tick = None;
        self.startup = None;
        self.target_lines = TargetLines::default();
        self.chrono.release();
        self.script_cam.clear();
        self.message = None;
        self.press_origin = None;
        self.hover = None;
        self.body_hit = None;
        self.views = BattleViews::default();
        self.skip_frame_dt = true;
        self.pause_held = false;
    }

    fn leave_battle(&mut self) {
        self.clear_battle();
        // Restore Random sentinel / fixed lobby picks before Menu rebuild.
        self.restore_lobby_countries();
        self.cfg.mission_globals = 0;
        self.open_menu();
    }

    fn open_menu(&mut self) {
        // Lobby chrome is always Allied; --direct never rebuilds a Menu.
        let _ = self.lib.select_side(0);
        self.audio.shell_cues(&self.lib);
        self.audio.screen("intro");
        self.menu = if self.direct {
            None
        } else {
            Some(Menu::new(&self.lib, &self.cfg))
        };
    }

    /// A mission that follows another one loads without a menu to fall back on.
    fn abandon_load(&mut self, err: String, c: &mut Canvas) {
        self.startup = None;
        self.cfg.mission_globals = 0;
        self.restore_lobby_countries();
        if self.menu.is_none() {
            self.open_menu();
        }
        self.message = Some(err);
        // Fail back to menu + error on the same frame.
        self.draw_shell_message(c);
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

    fn project_script_camera(&self) -> ((i32, i32), CampaignCamera) {
        let mut next = self.script_cam;
        let Some(BattleResponse::State {
            tick,
            mission: Some(mission),
            ..
        }) = &self.state
        else {
            return (self.cam, next);
        };
        let (Some(land), Some(session)) = (&self.land, &self.session) else {
            return (self.cam, next);
        };
        let cam = next.apply(
            self.cam,
            self.cam_lim,
            *tick,
            &mission.cues,
            |at, offset| {
                let deck = session.bridge_height(at.0, at.1).unwrap_or_default();
                camera::focus(land, at, offset, deck)
            },
        );
        (cam, next)
    }

    fn adjust_speed(&mut self, delta: i32) {
        let cur = self.clock.speed() as i32;
        let next = (cur + delta).clamp(0, MAX_SPEED as i32) as u32;
        self.clock.set_local_speed(next);
        self.cfg.set_local_speed(next);
    }

    fn camera_locked(&self) -> bool {
        matches!(&self.state, Some(BattleResponse::State { mission: Some(m), .. }) if m.input_locked)
    }

    fn pan_cam(&mut self, dx: i32, dy: i32) {
        if self.in_shell() || self.hud.menu || self.camera_locked() {
            return;
        }
        self.nav.follow = None;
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
        if self.camera_locked() {
            self.mouse_scroll.stop();
            return;
        }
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
        let Some(bar) = self.bar.as_mut() else { return };
        if let Some(expanded) = bar.toggle_thumb((x, y)) {
            self.audio.general(if expanded {
                "guiopensound"
            } else {
                "guiclosesound"
            });
            return;
        }
        let Some(cmd) = bar.hit(x, y) else {
            return;
        };
        use crate::commands::{Command, Team};
        let mut cmd = cmd.button(ctrl);
        if let Command::Team(Team::Select, slot) = cmd {
            let Some(state) = self.state.as_ref() else {
                return;
            };
            cmd = Command::Team(self.input.group_button(slot, state), slot);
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
            (x, y),
            state,
            &view.poses,
            session,
            land,
            self.painted_at(x, y),
            view.camera,
        );
        self.field_icon(target, view.camera)
    }

    /// Order that a click on the small map gives, with the input state after it.
    fn radar_order(&self, x: i32, y: i32) -> Option<(Input, Request)> {
        if self.hud.paused {
            return None;
        }
        let (land, state) = (self.land.as_ref()?, self.state.as_ref()?);
        let spot = self.hud.radar_spot(land, x, y)?;
        let cell = Some(spot.cell).filter(|&(x, y)| land.in_playable(x, y));
        let mut input = self.input.clone();
        let request = input.order_on_map(spot.unit, cell, state, self.session.as_ref()?)?;
        Some((input, request))
    }

    fn center_on_radar(&mut self, x: i32, y: i32) -> bool {
        let Some(land) = self.land.as_ref() else {
            return false;
        };
        let Some(spot) = self.hud.radar_spot(land, x, y) else {
            return false;
        };
        if !self.camera_locked() {
            self.nav.follow = None;
            self.cam = clamp_cam(self.cam_lim, crate::hud::camera_over(land, spot.cell));
        }
        true
    }

    fn radar_icon(&self, x: i32, y: i32) -> crate::cursor::Icon {
        use crate::cursor::Icon;
        if self
            .land
            .as_ref()
            .and_then(|land| self.hud.radar_spot(land, x, y))
            .is_none()
        {
            return Icon::Arrow;
        }
        let Some((_, request)) = self.radar_order(x, y) else {
            return Icon::SmallArrow;
        };
        let icon = match request {
            Request::Move { ref ids, x, y } | Request::AttackMove { ref ids, x, y }
                if self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.deployment_blocks_pointer(ids, x, y)) =>
            {
                Icon::Blocked
            }
            Request::Move { .. } => Icon::Move,
            Request::Gather { .. } => Icon::Gather,
            Request::Support { .. } => match &self.state {
                Some(BattleResponse::State {
                    support: Some(list),
                    ..
                }) => {
                    let Mode::Support(key) = &self.input.mode else {
                        return Icon::SmallArrow;
                    };
                    let kind = list
                        .iter()
                        .find(|power| power.key == *key)
                        .map(|power| power.kind);
                    power_icon(kind)
                }
                _ => Icon::Support,
            },
            Request::Garrison { .. }
            | Request::Capture { .. }
            | Request::Infiltrate { .. }
            | Request::EnterFacility { .. }
            | Request::Board { .. }
            | Request::Dock { .. } => Icon::Enter,
            Request::Attack { ref ids, target } | Request::ForceAttack { ref ids, target }
                if self
                    .session
                    .as_ref()
                    .and_then(|s| s.attack_pointer(ids, target))
                    == Some(rera21_match::battle::MemberAction::Airstrike) =>
            {
                Icon::Airstrike
            }
            Request::GroupTarget { ref ids, target }
                if self
                    .session
                    .as_ref()
                    .and_then(|s| s.group_pointer(ids, target))
                    == Some(rera21_match::battle::MemberAction::Airstrike) =>
            {
                Icon::Airstrike
            }
            _ => Icon::Attack,
        };
        icon.small()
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
        if self.hud.take_queue_rejection(self.session.as_ref()) {
            // Rejected clicks have no build request or acceptance receipt.
            self.audio.general("guibuildsound");
            self.audio.general("scoldsound");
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
        if self.camera_locked() {
            self.cam = cam_before;
        }
        // A mission can leave the view outside the open area until it moves.
        if self.cam != cam_before {
            self.cam = clamp_cam(self.cam_lim, self.cam);
        }
        if speed != self.clock.speed() {
            self.clock.set_local_speed(speed);
            self.cfg.set_local_speed(speed);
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
            || !self.viewport.field.in_raster(point)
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
        let cam = displayed.map_or(self.viewport.field.camera(self.cam), |view| view.camera);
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
                initial =
                    self.motion
                        .poses_with_session(state, land, cam, self.clock.alpha(), session);
                &initial
            };
            // Ground orders stay on playable cells; unit/building picks use feet
            // via Input::release (roof in view with foundation in B still hits).
            let sprite_hit = self.painted_at(x, y);
            let surface = if !self.viewport.field.in_raster((px, py)) {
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
            let intent = self.input.release(
                x, y, shift, ctrl, state, poses, surface, session, sprite_hit,
            );
            if self.cfg.frames.is_some() {
                let kind = match &intent {
                    Some(Request::Place { .. }) => "place",
                    Some(Request::Move { .. }) => "move",
                    Some(
                        Request::Attack { .. }
                        | Request::AttackTerrain { .. }
                        | Request::ForceAttack { .. }
                        | Request::AttackGround { .. },
                    ) => "attack",
                    Some(Request::Gather { .. }) => "gather",
                    Some(Request::Dock { .. }) => "dock",
                    Some(Request::PlantCharge { .. }) => "charge",
                    Some(Request::DisarmCharge { .. }) => "disarm",
                    Some(Request::Infiltrate { .. }) => "infiltrate",
                    Some(Request::EnterFacility { .. }) => "enter-facility",
                    Some(Request::Demolish { .. }) => "demolish",
                    Some(Request::EngineerRepair { .. }) => "engineer-repair",
                    Some(Request::RepairTarget { .. }) => "repair-target",
                    Some(Request::Board { .. }) => "board",
                    Some(Request::GroupTarget { .. }) => "group-target",
                    Some(Request::Garrison { .. }) => "garrison",
                    Some(Request::Capture { .. }) => "capture",
                    Some(Request::Deploy { .. }) => "deploy",
                    Some(Request::Unload { .. }) => "unload",
                    Some(_) => "other",
                    None => "no-order",
                };
                let target = match &intent {
                    Some(Request::Place { x, y, .. }) => Some((*x, *y)),
                    _ => cell,
                };
                self.last_field_action = Some(FieldAction {
                    tick: self.tick(),
                    kind,
                    target,
                });
            }
            intent
        };
        if req.is_none() {
            self.expand_waypoint_group();
        }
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

    fn dispatch_at(&mut self, mut request: Request, input_at: Option<Instant>) {
        // Filter before queuing, recording a replay, drawing paths or playing
        // acknowledgements. Keep the actual selection intact for the next D.
        if let Request::Move { ids, .. } | Request::AttackMove { ids, .. } = &mut request
            && let Some(session) = self.session.as_ref()
        {
            session.retain_ground_movers(ids);
            if ids.is_empty() {
                return;
            }
        }
        let tick = self.tick();
        let request = if self.plan.active && !matches!(request, Request::Step { .. }) {
            let revision = self.plan.revision();
            match self
                .plan
                .record(request, self.session.as_ref(), self.hud.ui_now())
            {
                Ok(()) => {
                    self.plan_feedback();
                    if self.plan.revision() != revision {
                        for _ in 0..self.plan.added_cues() {
                            self.audio.general("addplanningmodecommandsound");
                        }
                    }
                    return;
                }
                Err(request) => request,
            }
        } else {
            request
        };
        let stepping = matches!(request, Request::Step { .. });
        let attacking = matches!(
            request,
            Request::Attack { .. }
                | Request::AttackTerrain { .. }
                | Request::ForceAttack { .. }
                | Request::AttackGround { .. }
                | Request::AttackMove { .. }
        );
        let placing = matches!(request, Request::Place { .. });
        if let Request::Support { key, x, y } = &request
            && self
                .session
                .as_ref()
                .is_some_and(|s| s.can_place_chrono_source(key, [*x, *y]))
        {
            if let Some(art) = &mut self.art {
                art.begin_chrono_source([*x, *y], tick);
            }
            self.input.mode = Mode::ChronoTarget {
                key: key.clone(),
                source: [*x, *y],
                tick,
            };
            return;
        }
        let supporting = matches!(
            request,
            Request::Support { .. } | Request::ChronoShift { .. }
        );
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
            Request::Demolish { id, .. }
            | Request::Capture { id, .. }
            | Request::PlantCharge { id, .. }
            | Request::Infiltrate { id, .. }
            | Request::EngineerRepair { id, .. } => Some(vec![*id]),
            _ => None,
        };
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let sound = self.audio.receipt(&request, self.state.as_ref(), session);
        self.saves
            .record(tick, &request, self.cfg.campaign, session);
        let announced = debrief::announced(session);
        let resp = session.dispatch(request);
        if let BattleResponse::State { tick: now, .. } = &resp {
            self.saves.checkpoint(tick, *now, session);
        }
        let news = debrief::announced(session).filter(|_| debrief::announced(session) != announced);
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
                    if session.observing_skirmish_defeat()
                        && let Some(bar) = &mut self.bar
                    {
                        bar.disable();
                    }
                    for cue in session.drain_infiltration_cues() {
                        self.audio.infiltration(cue, &mut self.hud, observer);
                    }
                    for (cue, source) in session.drain_facility_cues() {
                        self.audio
                            .facility(cue, source, &mut self.hud, observer, land, self.cam);
                    }
                    for (cue, source) in session.drain_deployment_cues() {
                        self.audio.deployment(cue, source, land, self.cam);
                    }
                    for hit in session.drain_damage_cues() {
                        if hit.side == 0 {
                            self.hud.flash_dot(hit.target, hit.tick);
                        }
                        self.audio
                            .damage(hit, &mut self.hud, observer, land, self.cam);
                    }
                    self.audio.updates(
                        &mut self.hud,
                        &resp,
                        self.state.as_ref(),
                        session,
                        land,
                        self.cam,
                    );
                    for cue in session.drain_power_cues() {
                        self.audio.power_notice(cue, observer, land, self.cam);
                    }
                    for event in session.drain_deck_events() {
                        self.audio.deck(event, &resp, land, self.cam);
                    }
                    self.hud.show_structure_announcements(session);
                    for cue in session.drain_sensor_cues() {
                        self.hud.battle_alert(
                            crate::hud::BattleAlert::Sensed,
                            cue.x,
                            cue.y,
                            cue.tick,
                        );
                    }
                    for cue in session.drain_bridge_repairs() {
                        let announce = self.hud.bridge_repair_alert(cue);
                        self.audio
                            .bridge_repaired(cue.hut, announce, land, self.cam);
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
                self.motion
                    .note_doorway_births(session.drain_doorway_births());
                self.motion.update_with_session(&resp, session);
                // Fast-forward may replace state several times before draw — retain beams now.
                if let (Some(art), Some(land)) = (self.art.as_mut(), self.land.as_ref()) {
                    art.animation_speed = self.clock.speed();
                    if stepping {
                        let batch = session.round_batch();
                        self.audio
                            .shots(self.state.as_ref(), &batch, land, self.cam);
                        scene::accept_effects(
                            art,
                            &self.lib,
                            land,
                            &resp,
                            self.state.as_ref(),
                            batch,
                        );
                        art.sync_attachments(&self.lib, &resp, session);
                    } else {
                        scene::retain_combat_beams(art, land, &resp);
                    }
                    for wake in session.drain_wakes() {
                        art.note_wake(&self.lib, wake);
                    }
                    for (event, tid, loss) in session.drain_combat_effects() {
                        if let rera21_match::battle::CombatVisualKind::BunkerWalls {
                            raised: true,
                            vehicle,
                        } = event.kind
                        {
                            self.input.park_vehicle(vehicle);
                        }
                        if let rera21_match::battle::CombatVisualKind::Power(phase) = event.kind {
                            self.hud.power_notice(phase, art);
                        }
                        if event.kind == rera21_match::battle::CombatVisualKind::Restored {
                            self.motion.note_restored(event.target, event.tick);
                        }
                        self.audio.loss(
                            &mut self.hud,
                            event,
                            tid.as_deref(),
                            loss.as_ref(),
                            land,
                            self.cam,
                        );
                        art.note_combat_effect(
                            &self.lib,
                            event,
                            tid.as_deref(),
                            loss.as_ref(),
                            Some(land),
                        );
                    }
                    if stepping {
                        for effect in session.drain_fragment_effects() {
                            self.audio.fragment_effect(&effect, land, self.cam);
                            art.note_fragment_effect(&self.lib, land, effect);
                        }
                        self.audio.sync_wrecks(session, land, self.cam);
                        art.sync_fragments(|id| session.fragment_sample(id));
                        art.sync_impact_clocks(|id| session.impact_age(id));
                        self.audio
                            .sync_impact_sounds(|id| session.impact_age(id), land, self.cam);
                    }
                }
                if matches!(
                    &resp,
                    BattleResponse::State {
                        winner: Some(_),
                        ..
                    }
                ) {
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
                if moving && let Some(session) = self.session.as_ref() {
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
                // Local harvest frame deltas → decor (click / step success; no full rescan).
                if let (Some(session), Some(decor)) = (self.session.as_mut(), self.decor.as_mut()) {
                    session.drain_mineral_updates(|x, y, id, data| {
                        decor.apply_mineral_update(x, y, id, data);
                    });
                    if let Some(land) = self.land.as_mut() {
                        // A mission can move the open part of the map.
                        if let Some(view) = session.map_view().filter(|&view| view != land.view()) {
                            land.reopen(view);
                            // The view stays where it is until it is moved.
                            self.cam_lim = self.viewport.field.limits(land);
                        }
                        decor.sync_radar(session, land.radar_mut());
                    }
                }
                if let Some(result) = news {
                    self.begin_announcement(result);
                }
                if self.mission_over() {
                    self.over_at.get_or_insert(self.hud.ui_now());
                }
            }
            BattleResponse::Error { error } => {
                if placing {
                    self.audio.eva("eva_cannotdeployhere");
                }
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

    pub fn draw_pointer(&mut self, c: &mut Canvas, pos: (i32, i32), elapsed_ms: f64) -> bool {
        let icon = if self.in_shell() || self.is_loading() || self.hud.menu || self.hud.paused {
            crate::cursor::Icon::Arrow
        } else {
            self.pointer_icon
        };
        let Some(pointer) = self.pointer.as_mut() else {
            return false;
        };
        pointer.draw(c, pos, icon, elapsed_ms);
        true
    }

    fn field_icon(&self, hovered: Option<u32>, cam: (i32, i32)) -> crate::cursor::Icon {
        use crate::cursor::Icon;
        let (Some((x, y)), Some(land), Some(BattleResponse::State { units, cargo, .. })) =
            (self.hover, self.land.as_ref(), self.state.as_ref())
        else {
            return Icon::Arrow;
        };
        if self.input.drag.is_some() {
            return Icon::Arrow;
        }
        if matches!(&self.press_origin, Some(Capture::Right(drag)) if drag.engaged) {
            return Icon::Pan;
        }
        if self.press_origin.is_none()
            && let Some((dx, dy)) = self.mouse_scroll.edge((x, y))
        {
            let dir = match (dx, dy) {
                (0, -1) => 0,
                (1, -1) => 1,
                (1, 0) => 2,
                (1, 1) => 3,
                (0, 1) => 4,
                (-1, 1) => 5,
                (-1, 0) => 6,
                _ => 7,
            };
            let stopped = clamp_cam(self.cam_lim, (self.cam.0 + dx, self.cam.1 + dy)) == self.cam;
            return Icon::Scroll(dir, stopped);
        }
        if !self.viewport.field.contains((x, y)) {
            return self.radar_icon(x, y);
        }
        let (x, y) = self.viewport.field.point((x, y));
        // Keep only the button-down artwork. Painting still picks the current
        // body for hover feedback and publishes it for release.
        if let Some(icon) = self.input.held_icon() {
            return icon;
        }
        let target = hovered.and_then(|id| {
            units
                .binary_search_by_key(&id, |u| u.id)
                .ok()
                .map(|i| &units[i])
        });
        let building = target.is_some_and(|u| u.side == 0 && u.kind == 2);
        match &self.input.mode {
            crate::input::Mode::Place(_) => return Icon::Arrow,
            crate::input::Mode::Repair => {
                return Icon::Repair(
                    building
                        && hovered.is_some_and(|id| {
                            self.session
                                .as_ref()
                                .is_some_and(|s| s.can_repair_structure(id))
                        }),
                );
            }
            crate::input::Mode::Sell => {
                let wall = self.session.as_ref().is_some_and(|session| {
                    let (wx, wy) = screen_to_world(cam, x, y);
                    land.pick_surface(wx, wy, session).is_some_and(|(cx, cy)| {
                        land.in_playable(cx, cy) && session.can_sell_wall(cx, cy)
                    })
                });
                let sellable = building
                    && hovered.is_some_and(|id| {
                        self.session
                            .as_ref()
                            .is_some_and(|session| session.can_sell_structure(id))
                    });
                return Icon::Sell(sellable || wall);
            }
            crate::input::Mode::AttackMove => {
                if target.is_none()
                    && let Some(session) = self.session.as_ref()
                {
                    let (wx, wy) = screen_to_world(cam, x, y);
                    if land.pick_surface(wx, wy, session).is_some_and(|(cx, cy)| {
                        session.deployment_blocks_pointer(&self.input.selected, cx, cy)
                    }) {
                        return Icon::Blocked;
                    }
                }
                return Icon::AttackMove;
            }
            Mode::ChronoTarget { .. } => return Icon::Chrono,
            Mode::Support(key) => {
                let Some(BattleResponse::State {
                    support: Some(list),
                    ..
                }) = self.state.as_ref()
                else {
                    return Icon::Arrow;
                };
                return match list
                    .iter()
                    .find(|power| power.key == *key)
                    .map(|power| power.kind)
                {
                    Some("shield") => {
                        let (wx, wy) = screen_to_world(cam, x, y);
                        Icon::Shield(self.session.as_ref().is_some_and(|s| {
                            land.pick_surface(wx, wy, s)
                                .is_some_and(|(cx, cy)| s.can_target_shield(cx, cy))
                        }))
                    }
                    kind => power_icon(kind),
                };
            }
            crate::input::Mode::Normal => {}
        }
        let Some(session) = self.session.as_ref() else {
            return Icon::Arrow;
        };
        if self.input.has_pointer_override() {
            let cell = || {
                let (wx, wy) = screen_to_world(cam, x, y);
                land.pick_surface(wx, wy, session)
                    .filter(|&(cx, cy)| land.in_playable(cx, cy))
            };
            if let Some(action) = self.input.pointer_override(target, session, units, cell()) {
                use crate::input::PointerOverride::{Advance, Move};
                if let Move(cx, cy) | Advance(cx, cy) = action
                    && session.deployment_blocks_pointer(&self.input.selected, cx, cy)
                {
                    return Icon::Blocked;
                }
                return action.icon();
            }
        }
        if let Some(t) = target {
            let icon = self
                .input
                .target_action(t, session, cargo.as_deref())
                .icon();
            return match icon {
                Icon::Attack => Icon::attack(session.attack_in_reach(&self.input.selected, t.id)),
                other => other,
            };
        }
        if let [id] = self.input.selected.as_slice()
            && session.in_tank_berth(*id)
        {
            return Icon::Blocked;
        }
        if !scene::selection_has_mobile(&self.input.selected, units) {
            let [id] = self.input.selected.as_slice() else {
                return Icon::Arrow;
            };
            if session.building_ground(*id).is_none() {
                return Icon::Arrow;
            }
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
        if self
            .art
            .as_ref()
            .is_some_and(|art| art.over_sinking_body(cam, (x, y)))
        {
            return Icon::Blocked;
        }
        let (wx, wy) = screen_to_world(cam, x, y);
        let cell = self
            .crate_destination(land, session, cam, (x, y))
            .or_else(|| land.pick_surface(wx, wy, session));
        match cell {
            Some((cx, cy)) if land.in_playable(cx, cy) => {
                if let Some(in_reach) = session.terrain_attack_reach(&self.input.selected, cx, cy) {
                    Icon::attack(in_reach)
                } else if let Some(action) = self.input.scenery_action(session, cx, cy, false) {
                    action.icon()
                } else if session.gather_pointer(&self.input.selected, cx, cy) {
                    Icon::Gather
                } else if session.deployment_blocks_pointer(&self.input.selected, cx, cy) {
                    Icon::Blocked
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
            self.body_hit = self
                .hover
                .filter(|&pt| self.input.drag.is_none() && self.viewport.field.contains(pt))
                .map(|pt| {
                    let (x, y) = self.viewport.field.point(pt);
                    (
                        x,
                        y,
                        PaintedPick(self.views.displayed.as_ref().and_then(|v| v.hovered)),
                    )
                });
            if let Some(session) = self.session.as_mut() {
                session.finish_feedback_frame();
            }
        }
    }

    /// Only compose the world during an intermediate turn. Input, HUD,
    /// camera integration and acknowledgements belong to the shown frame.
    pub(crate) fn prepare_world(&mut self, c: &mut Canvas) {
        // Project the scripted view without consuming cues or changing picking.
        // A different camera after input still invalidates this frame.
        let cam = if self.hud.menu {
            self.cam
        } else {
            self.project_script_camera().0
        };
        let mut buffer = self.viewport.buffer();
        self.views.ready = self.paint_world(
            buffer.as_mut().unwrap_or(c),
            self.viewport.field.camera(cam),
        );
        self.viewport.restore(buffer);
    }

    fn paint_world(&mut self, c: &mut Canvas, cam: (i32, i32)) -> Option<BattleView> {
        if self.state.is_none() || self.land.is_none() || self.art.is_none() || self.decor.is_none()
        {
            c.clear([0, 0, 0, 255]);
            return None;
        }
        let alpha = self.clock.alpha();
        let poses = {
            let state = self.state.as_ref().unwrap();
            let land = self.land.as_ref().unwrap();
            match self.session.as_ref() {
                Some(session) => self
                    .motion
                    .poses_with_session(state, land, cam, alpha, session),
                None => self.motion.poses(state, land, cam, alpha),
            }
        };
        let decor = self.decor.as_mut().unwrap();
        let land = self.land.as_ref().unwrap();
        decor.prepare_lights(land, self.state.as_ref().unwrap());
        decor.animation_speed = self.clock.speed();
        self.ground
            .paint(c, land, cam, decor.frame_light(self.session.as_ref()));
        self.art
            .as_mut()
            .unwrap()
            .set_show_hidden(self.hud.show_hidden());
        self.art.as_mut().unwrap().animation_speed = self.clock.speed();
        self.fog.set_raster(c);
        self.input.hover = self.viewport.field.hover(self.hover);
        let hovered = scene::draw(
            c,
            &self.lib,
            self.art.as_mut().unwrap(),
            &mut self.fog,
            &scene::Scene {
                land: self.land.as_ref().unwrap(),
                surface: &self.ground.surface,
                decor: self.decor.as_ref().unwrap(),
                state: self.state.as_ref().unwrap(),
                session: self.session.as_ref(),
                input: &self.input,
                cam,
                poses: &poses,
                drawn: self.views.drawn_feet(),
                shrouded: &[],
            },
            self.range_clock
                .frame(self.hud.ui_now(), self.show_action_lines),
        );
        Some(BattleView {
            tick: self.tick(),
            pointer: self.input.hover,
            camera: cam,
            poses,
            hovered,
        })
    }

    fn draw_battle(&mut self, c: &mut Canvas) -> bool {
        let elapsed = self.sync_match_time();
        if self.hud.menu {
            c.clear([0, 0, 0, 255]);
            if let Some(bar) = self.bar.as_ref() {
                bar.draw_message_strip(c);
            }
            self.hud.draw_panel(
                c,
                &self.lib,
                self.input.hover,
                self.clock.speed(),
                self.session.as_ref(),
            );
            return false;
        }
        let observer = self
            .session
            .as_ref()
            .is_some_and(BattleSession::local_is_observer);
        let cam = self.cam;
        let speed = self.clock.speed();
        let mut buffer = self.viewport.buffer();
        let (view, hovered, new_move) = {
            let cam = self.viewport.field.camera(cam);
            let c = buffer.as_mut().unwrap_or(&mut *c);
            let Some(view) = self
                .views
                .take_current(self.tick(), cam, self.viewport.field.hover(self.hover))
                .or_else(|| self.paint_world(c, cam))
            else {
                return false;
            };
            let poses = &view.poses;
            let hovered = view.hovered;
            self.pointer_icon = self.field_icon(hovered, cam);
            let new_move = if let (
                Some(land),
                Some(session),
                Some(BattleResponse::State {
                    units,
                    winner,
                    tick,
                    ..
                }),
            ) = (
                self.land.as_ref(),
                self.session.as_ref(),
                self.state.as_ref(),
            ) {
                if self.plan.draw(
                    c,
                    land,
                    &view,
                    &self.input,
                    self.pointer
                        .as_ref()
                        .and_then(crate::cursor::Pointer::waypoint_marker),
                ) {
                    self.pointer_icon = crate::cursor::Icon::Waypoint;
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
                && let (Some(session), Some(BattleResponse::State { power, units, .. }), Some(art)) = (
                    self.session.as_ref(),
                    self.state.as_ref(),
                    self.art.as_ref(),
                )
                && let Ok(index) = units.binary_search_by_key(id, |unit| unit.id)
                && let Some(ink) = art.group_color(Some(session), &units[index])
            {
                self.hud
                    .draw_structure_readout(c, session, *id, poses, power, ink);
            }
            // Action 127 chrono screen: battlefield view only, before bar / sidebar HUD.
            let chrono_phase = self.session.as_ref().and_then(|s| s.chrono_screen_phase());
            self.chrono.apply(c, chrono_phase);
            (view, hovered, new_move)
        };
        self.viewport.finish(buffer, c);

        // Bottom bar above the scene, under the menu overlay drawn by Hud.
        if let Some(bar) = self.bar.as_ref() {
            let pressed = match self.press_origin.as_ref() {
                Some(Capture::Bar((x, y)))
                    if self
                        .hover
                        .is_some_and(|(hx, hy)| bar.same_control((*x, *y), (hx, hy))) =>
                {
                    (*x, *y)
                }
                _ => (-1, -1),
            };
            bar.draw_commands(c, pressed, self.plan.active);
        }
        self.hud.set_radar_signal(
            self.session
                .as_ref()
                .and_then(BattleSession::local_radar_online),
        );
        let field_target = self.hover.and_then(|(x, y)| {
            if self.viewport.field.zone(x, y, self.hud.menu) == PressOrigin::Field
                && self.input.drag.is_none()
                && self.press_origin.is_none()
                && matches!(self.input.mode, crate::input::Mode::Normal)
                && !matches!(self.pointer_icon, crate::cursor::Icon::Scroll(..))
            {
                hovered
            } else {
                None
            }
        });
        let world_hover = self.input.hover;
        self.input.hover = self.hover.unwrap_or((-1, -1));
        let radar_change = self.hud.draw_battle(
            c,
            &self.lib,
            self.state.as_ref().unwrap(),
            &self.input,
            speed,
            self.land.as_ref().unwrap(),
            cam,
            self.bar
                .as_ref()
                .and_then(|bar| bar.tip_at(self.input.hover.0, self.input.hover.1)),
            field_target,
            SidebarReadout::for_seat(observer, self.show_clock, elapsed),
            self.session.as_ref().zip(self.art.as_ref()),
        );
        self.input.hover = world_hover;
        if !self.hud.menu
            && let Some(rising) = self
                .session
                .as_mut()
                .and_then(BattleSession::take_credit_tick)
            && !observer
        {
            self.audio.credit_tick(rising);
        }
        if let Some(online) = radar_change {
            self.audio.radar_change(online);
        }
        if let Some(msg) = self.message.as_deref() {
            crate::menu::font::label_wrap(
                c,
                msg,
                16,
                16,
                self.viewport.field.width - 32,
                BATTLE_H - 48,
                14,
                [255, 160, 96, 255],
            );
        }
        self.hud.draw_notices(c);
        if let Some(result) = self.verdict() {
            self.hud.draw_outcome(
                c,
                result,
                self.cfg.campaign,
                self.viewport.field.width,
                BAR_Y0,
            );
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
        let field = self.viewport.field;
        let cam = field.camera(self.cam);
        let poses: Vec<Pose> = match (
            self.state.as_ref(),
            self.land.as_ref(),
            self.session.as_ref(),
        ) {
            (Some(state), Some(land), Some(session)) => {
                self.motion
                    .poses_with_session(state, land, cam, self.clock.alpha(), session)
            }
            (Some(state), Some(land), None) => {
                self.motion.poses(state, land, cam, self.clock.alpha())
            }
            _ => Vec::new(),
        };
        // The pose pass keeps snapshot order and omits destroyed units.
        let mut poses = poses.iter().peekable();
        let mut rows = Vec::with_capacity(units.len());
        for unit in units.iter() {
            let (sx, sy) = poses
                .next_if(|p| p.id == unit.id)
                .map_or((0, 0), |p| field.screen((p.x, p.y)));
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

#[cfg(test)]
fn pointer_zone(x: i32, y: i32, menu: bool) -> PressOrigin {
    Field::default().zone(x, y, menu)
}
impl Field {
    fn zone(&self, x: i32, y: i32, menu: bool) -> PressOrigin {
        if menu || x >= self.width {
            PressOrigin::Hud
        } else if (BAR_Y0..BATTLE_H).contains(&y) {
            PressOrigin::Bar
        } else {
            PressOrigin::Field
        }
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
        Mode::ChronoTarget { key, source, .. } => {
            serde_json::json!({ "support": key, "source": source })
        }
        Mode::AttackMove => serde_json::json!("attack_move"),
    }
}

/// Clamp camera so the full battlefield view stays inside map projection bounds.
///
/// Limits are precomputed once per battle so edge pan never walks tiles.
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
    input.sync_launch_selection(units, cargo.as_deref(), |id| {
        session.reselect_after_launch(id)
    });
}

/// Historical full-map camera AABB helper retained for regression tests.
/// Live battles use terrain bounds and the appropriate viewport for each mode.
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
    (
        x + (CAM_ORIGIN_X - BATTLE_W / 2),
        y + (CAM_ORIGIN_Y - BAR_Y0 / 2),
    )
}

fn power_icon(kind: Option<&str>) -> crate::cursor::Icon {
    use crate::cursor::Icon;
    match kind {
        Some("chrono") => Icon::Chrono,
        Some("nuke") => Icon::Nuke,
        Some("storm") => Icon::Storm,
        Some("iron") => Icon::Curtain,
        Some("dominator") => Icon::Dominator,
        Some("mutate") => Icon::Mutate,
        Some("reveal") => Icon::Reveal,
        Some("spyplane") => Icon::SpyPlane,
        _ => Icon::Support,
    }
}

fn player_home_world(session: &BattleSession) -> Option<(i32, i32)> {
    let [x, y, z] = session.player_home_position()?;
    Some(crate::motion::project_leptons(x.into(), y.into(), z.into()))
}

/// Only an opening without a waypoint or base may focus an arbitrary unit.
fn opening_unit(state: &BattleResponse) -> Option<&UnitDto> {
    let BattleResponse::State { units, .. } = state else {
        return None;
    };
    units.iter().find(|u| u.side == 0 && u.hp > 0 && !u.sortie)
}

fn turn_budget(free: bool, available: u32) -> u32 {
    if free { available.min(1) } else { available }
}

// Keep normal surface deadlines for all speeds. If a late frame would
// miss the entire line, present its last visible step before advancing.
fn steps_before_feedback(age: u32) -> u32 {
    (target_lines::SHOW_TICKS - 1)
        .saturating_sub(age)
        .min(MAX_STEP_BATCH)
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
mod tests;
