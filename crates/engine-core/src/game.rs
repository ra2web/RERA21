//! Native desktop match shell: menu ↔ battle, clocked steps, input routing, report.

mod camera;
mod chrono;
mod debrief;
#[cfg(test)]
mod defeat_tests;
mod hotkeys;
#[cfg(not(target_arch = "wasm32"))]
mod lan_panel;
mod mobile;
#[cfg(not(target_arch = "wasm32"))]
mod network;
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
use crate::hud::{Hud, RadarSpot, SidebarReadout};
use crate::input::{Input, Mode, PaintedPick};
use crate::library::{Library, ProfileId};
use crate::menu::Menu;
use crate::menu::loading::LoadingScreen;
use crate::motion::{Motion, Pose};
use crate::scene;
use crate::terrain::Terrain;
use camera::CampaignCamera;
use chrono::ChronoScreen;
use pace::{LocalPace, MatchTime};
use pointer::{Capture, RightDrag};
use rera21_match::battle::support::SupportView;
use rera21_match::battle::{
    BattleResponse, BattleSession, Card, Current, QueueView, Request, UnitDto, fresh_skirmish_seed,
};
use startup::{Parts, Startup};
use std::collections::BTreeMap;
#[cfg(any(test, not(target_arch = "wasm32")))]
use target_lines::MoveStamp;
use target_lines::{DrawView, TargetLines};
pub(crate) use viewport::Field;
use web_time::Instant;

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
// Check deadlines only between complete local ticks, never inside simulation.
pub(crate) const INPUT_SLICE: web_time::Duration = web_time::Duration::from_millis(4);
use crate::config::MAX_SPEED;
pub(crate) const BAR_Y0: i32 = 928;

/// Where the active left-button gesture began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PressOrigin {
    Field,
    Hud,
    /// Docked command controls outside the tactical field.
    Bar,
}

/// The latest order given on the battlefield, for the report of a scripted run.
#[derive(Clone, Copy)]
struct FieldAction {
    tick: u32,
    kind: &'static str,
    target: Option<(i32, i32)>,
}

/// A support order uses the cell resolved by the radar, never a unit ID.
struct RadarPower<'a> {
    key: &'a str,
    cell: (i32, i32),
    icon: crate::cursor::Icon,
}

impl RadarPower<'_> {
    fn confirm(self, pressed: String) -> Option<Request> {
        let (x, y) = self.cell;
        (pressed == self.key).then_some(Request::Support { key: pressed, x, y })
    }
}

/// Orchestrates library, menu, battle session, HUD, motion, and the battle clock.
pub struct Game {
    #[cfg(not(target_arch = "wasm32"))]
    lan: Box<crate::lan::Link>,
    #[cfg(not(target_arch = "wasm32"))]
    lan_panel: lan_panel::Panel,
    pub(crate) display: crate::display::DisplayState,
    viewport: viewport::Viewport,
    contacts: mobile::Contacts,
    mobile: Option<Box<mobile::Controls>>,
    #[cfg(target_os = "ios")]
    input_source: tactum::InputSource,
    pub quit: bool,
    pub(crate) asset_page: Option<Box<Page>>,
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
    #[cfg(any(test, not(target_arch = "wasm32")))]
    move_inputs: Option<Box<MoveInputs>>,
    last_field_action: Option<FieldAction>,
    pointer_icon: crate::cursor::Icon,
    // Reuse the topmost opaque sprite hit from the frame the player just saw.
    body_hit: Option<(i32, i32, PaintedPick)>,
    views: BattleViews,
    cfg: Config,
    lib: Library,
    /// The active shell must remain absent during battle (including error routing).
    menu: Option<Box<Menu>>,
    /// Only a locally launched skirmish can return to the same mounted setup.
    parked_lobby: Option<Box<Menu>>,
    /// `None` until the first pointer event — avoids edge-pan from the (0,0) default.
    hover: Option<(i32, i32)>,
    message: Option<String>,
    session: Option<Box<BattleSession>>,
    land: Option<Box<Terrain>>,
    ground: crate::terrain::GroundFrame,
    state: Option<BattleResponse>,
    step_selection: Vec<u32>,
    art: Option<Box<Art>>,
    /// Map overlays / terrain objects; cleared on leave / reopen.
    decor: Option<Box<Decor>>,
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
    startup: Option<Box<Startup>>,
    /// Selected-unit Move/Attack overlays; cleared on leave / reopen.
    target_lines: TargetLines,
    /// Action 127 chrono screen overlay; released on leave / reopen / idle.
    chrono: ChronoScreen,
    /// Campaign cues 48 / 112; cleared on leave / reopen.
    script_cam: CampaignCamera,
    /// Lobby country picks (incl. random sentinel) restored after skirmish.
    lobby_countries: Option<Vec<u8>>,
    lobby_faction: Option<u8>,
    /// Lobby `setup.seed` (CLI / unset) restored after skirmish so rematch re-arms.
    lobby_seed: Option<Option<u32>>,
    /// The host lobby survives a chain of loads, including loads from battle.
    lobby_before_load: Option<Box<Config>>,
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
    list: scene::DrawList,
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
            self.retire_prepared(ready);
            None
        }
    }

    fn retire_prepared(&mut self, view: BattleView) {
        if let Some(older) = self.intermediate.replace(view) {
            self.list.samples.poses = older.poses;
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
            // Only release a picking snapshot after the replacement was shown.
            let retired = self.displayed.replace(scene);
            if let Some(old) = retired.or(self.intermediate.take()) {
                self.list.samples.poses = old.poses;
            }
            true
        } else {
            false
        }
    }
}

/// Information about the submitted scene, independent of the next tick.
pub(crate) struct BattleFrame {
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) new_move: bool,
}

#[cfg(any(test, not(target_arch = "wasm32")))]
#[derive(Clone, Copy)]
struct MoveInput {
    stamp: MoveStamp,
    released: Instant,
    painted: bool,
}

/// Fixed measurement storage for one line window. Overflow drops a stale
/// sample. A slot is never reused to time an unrelated visible command.
#[cfg(any(test, not(target_arch = "wasm32")))]
#[derive(Default)]
struct MoveInputs {
    slots: [Option<MoveInput>; target_lines::SHOW_TICKS as usize],
}

#[cfg(any(test, not(target_arch = "wasm32")))]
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
    #[cfg(any(test, target_arch = "wasm32"))]
    pub fn new(cfg: Config) -> Result<Self, String> {
        Self::new_boxed(cfg).map(|game| *game)
    }

    /// Open assets directly on the heap so large fields never sit on the 1 MB iOS stack.
    pub fn new_boxed(cfg: Config) -> Result<Box<Self>, String> {
        let profile = crate::library::ProfileId::parse(&cfg.profile).ok_or("Unknown profile")?;
        let interactive = cfg.interactive();
        let (lib, page) = if cfg.manage_mods {
            (
                Library::empty(profile),
                Some(Box::new(Page::new_mods(&cfg, None))),
            )
        } else if cfg.roots.is_empty() && !cfg.direct {
            (
                Library::empty(profile),
                Some(Box::new(Page::startup(profile, interactive))),
            )
        } else {
            // The browser owns file selection. Propagate mount failures to the
            // worker before it can announce a playable client or persist a pack.
            let can_recover = interactive && !cfg.direct && !cfg!(target_arch = "wasm32");
            match crate::mod_session::mount(&cfg) {
                Ok(lib) => (lib, None),
                Err(e) if can_recover && cfg.mod_id.is_some() => (
                    Library::empty(profile),
                    Some(Box::new(Page::new_mods(&cfg, Some(e)))),
                ),
                Err(e) if can_recover => (
                    Library::empty(profile),
                    Some(Box::new(Page::new(profile, &[], true, Some(e)))),
                ),
                Err(e) => return Err(e),
            }
        };
        Self::with_library(cfg, lib, page)
    }

    fn with_library(
        cfg: Config,
        mut lib: Library,
        asset_page: Option<Box<Page>>,
    ) -> Result<Box<Self>, String> {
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
            Some(Box::new(Menu::new(&lib, &cfg)))
        };
        let mut clock = LocalPace::default();
        clock.set_local_speed(cfg.local_speed());
        #[cfg(target_os = "ios")]
        let hardware = crate::host_hooks::hardware_input_present();
        #[cfg(not(target_os = "ios"))]
        let hardware = false;
        let mut game = Box::new(Self {
            #[cfg(not(target_arch = "wasm32"))]
            lan: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            lan_panel: Default::default(),
            display: crate::display::DisplayState::load(),
            viewport: viewport::Viewport::default(),
            contacts: mobile::Contacts::new(hardware),
            #[cfg(target_os = "ios")]
            mobile: (!hardware).then(Box::default),
            #[cfg(target_os = "android")]
            mobile: Some(Box::default()),
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            mobile: None,
            #[cfg(target_os = "ios")]
            input_source: if hardware {
                tactum::InputSource::Pointer
            } else {
                tactum::InputSource::Touch
            },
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
            #[cfg(any(test, not(target_arch = "wasm32")))]
            move_inputs: cfg.frames.map(|_| Box::<MoveInputs>::default()),
            pointer_icon: Default::default(),
            body_hit: None,
            views: BattleViews::default(),
            cfg,
            show_action_lines: lib.unit_action_lines(),
            lib,
            menu,
            parked_lobby: None,
            hover: None,
            message: None,
            session: None,
            land: None,
            ground: Default::default(),
            state: None,
            step_selection: Vec::new(),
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
            lobby_before_load: None,
        });
        if game.direct {
            game.begin_battle()
                .map_err(|e| format!("direct start failed: {e}"))?;
        }
        Ok(game)
    }

    #[cfg(not(target_arch = "wasm32"))]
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

    fn replace_game(&mut self, mut next: Box<Self>) {
        std::mem::swap(&mut self.display, &mut next.display);
        if self.mobile.is_some() && !next.contacts.hardware {
            self.cancel_contacts();
            next.mobile = self.mobile.take();
        }
        *self = *next;
    }

    fn manage_assets(&mut self) {
        let profile = crate::library::ProfileId::parse(&self.cfg.profile).expect("loaded profile");
        let page = Box::new(Page::new_assets(&self.cfg, None));
        // Release all mounted data, movie readers and playback before allowing removal.
        self.replace_game(
            Self::with_library(self.cfg.clone(), Library::empty(profile), Some(page))
                .expect("opening setup never starts a battle"),
        );
    }

    fn manage_mods(&mut self, error: Option<String>) {
        let profile = self.lib.profile();
        let page = Box::new(Page::new_mods(&self.cfg, error));
        self.replace_game(
            Self::with_library(self.cfg.clone(), Library::empty(profile), Some(page))
                .expect("the MOD library is a menu screen"),
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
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
                match Self::new_boxed(cfg) {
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
        cfg.switch_lobby(
            profile.name(),
            digest,
            crate::settings::directory().as_deref(),
        );
        cfg.setup.assists = crate::settings::load_assists();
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

    #[cfg(target_os = "ios")]
    pub(crate) fn pointer_active(&self) -> bool {
        self.input_source == tactum::InputSource::Pointer
    }

    #[cfg(target_os = "ios")]
    pub(crate) fn cancel_pointer(&mut self) {
        if self.pointer_active() {
            self.leave_canvas();
        }
    }

    #[cfg(target_os = "ios")]
    pub(crate) fn set_input_source(&mut self, source: tactum::InputSource) {
        if self.input_source != source {
            self.cancel_contacts();
            self.input_source = source;
        }
        if source == tactum::InputSource::Touch {
            self.mouse_scroll.stop();
        }
    }

    /// A scripted right click is a complete down/up pair. Live input sends
    /// those edges separately so a held drag can pan without deselecting.
    #[cfg(any(test, not(target_arch = "wasm32")))]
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
        #[cfg(not(target_arch = "wasm32"))]
        if self.lan_panel_pointer(action) {
            return;
        }
        let zone = self.viewport.field.zone(x, y, self.hud.menu);
        let (fx, fy) = self.viewport.field.point((x, y));
        let block_field = self.hud.paused || self.mission_locked();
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
                    PressOrigin::Hud => self.begin_hud_press(x, y),
                    PressOrigin::Bar if block_field => None,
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
                Some(Capture::RadarPower(key)) if !block_field => {
                    if let Some(spot) = self.radar_spot(x, y)
                        && let Some(power) = self.radar_power(spot)
                        && let Some(request) = power.confirm(key)
                    {
                        self.nav.interrupt();
                        self.plan.deselect();
                        self.dispatch(request);
                    }
                }
                Some(Capture::Radar) if !block_field => {
                    if let Some(spot) = self.radar_spot(x, y)
                        && let Some((input, mut request)) = self.radar_order(spot)
                    {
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
                    if !block_field
                        && let Some(crate::commands::Command::Team(_, n)) =
                            self.bar.as_ref().and_then(|bar| bar.hit(x, y))
                    {
                        self.input.groups[n as usize].clear();
                        self.nav.group = None;
                    }
                } else if zone == PressOrigin::Hud && !self.mission_locked() {
                    if let Some(spot) = self.radar_spot(x, y) {
                        self.center_radar_spot(spot);
                    } else if let Some(request) = self
                        .state
                        .as_ref()
                        .and_then(|state| self.hud.right_click(x, y, state, shift, &mut self.input))
                    {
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

    fn wheel(&mut self, lines: f32) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.lan_panel_hit().is_some() {
            return;
        }
        if let Some(results) = &mut self.results {
            results.wheel(lines);
            return;
        }
        let up = lines > 0.;
        if self.is_loading() {
            return;
        }
        if self.in_shell() {
            if self.asset_page.is_none()
                && !self.intro_pending
                && self.menu.as_mut().is_some_and(|menu| menu.map_wheel(lines))
            {
                return;
            }
            self.shell_key(if up { "ArrowUp" } else { "ArrowDown" });
        } else if self.hud.menu {
            self.hud.panel_wheel(up);
        } else if !self.hud.paused && !self.mission_locked() {
            self.hud.scroll_wheel(lines);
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

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn set_capture_time(&mut self, time: web_time::Instant) {
        self.hud.set_capture_time(time);
        if let Some(menu) = self.menu.as_mut() {
            menu.set_capture_time(time);
        }
    }

    /// Render current orders before advancing the battle. Use the same phase
    /// every frame so a command cannot repeat one pose and skip the next.
    #[must_use]
    pub(crate) fn frame(&mut self, dt_ms: f64, c: &mut Canvas) -> Option<BattleFrame> {
        self.touch_frame();
        #[cfg(not(target_arch = "wasm32"))]
        self.lan_frame();
        if let Some(page) = &mut self.asset_page {
            if let Some(outcome) = page.frame(c) {
                self.asset_outcome(outcome);
            }
            return None;
        }
        if std::mem::take(&mut self.intro_pending) {
            self.audio.screen("intro");
            if let Some(menu) = self.menu.as_mut() {
                menu.begin_nav_in();
            }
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
        let in_shell = self.in_shell();
        if !in_shell {
            self.audio.advance(dt_ms);
        }
        let audio_dt = dt_ms;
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

        if in_shell {
            c.clear([12, 14, 22, 255]);
            let load_ready = if let Some(menu) = self.menu.as_mut() {
                if menu.quit {
                    self.quit = true;
                }
                menu.draw_with_display(c, &self.cfg, self.hover.unwrap_or((0, 0)), &self.display);
                menu.finish_event(&self.audio)
            } else {
                false
            };
            self.audio.advance(audio_dt);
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

        let draw_start = self.cfg.frames.map(|_| web_time::Instant::now());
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
        let _new_move = self.draw_battle(c);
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
        Some(BattleFrame {
            #[cfg(any(test, not(target_arch = "wasm32")))]
            new_move: _new_move,
        })
    }

    fn battle_enabled(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.lan.active() {
            return self.lan.playing();
        }
        !self.hud.paused && !self.hud.menu
    }
    pub(crate) fn running(&self) -> bool {
        self.host_available
            && self.battle_enabled()
            && !self.skip_frame_dt
            && !self.is_loading()
            && self.session.is_some()
            && matches!(self.state, Some(BattleResponse::State { winner: None, .. }))
    }

    /// A pending join and a room waiting for players need socket service
    /// before there is a battle clock. Discovery alone has no waiting peer.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn needs_lan_frames(&self) -> bool {
        cfg!(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        )) && (self.lan.view.busy || self.lan.view.room.is_some())
            && !self.settled_skirmish()
    }

    /// Advance a covered desktop peer without composing menus or the world.
    /// Loading still uses the regular staged path, including its delivery gate.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn hidden_lan_frame(&mut self, c: &mut Canvas) {
        self.lan_frame();
        if self.startup.is_some() {
            c.labels.begin();
            self.frame_loading(c);
            self.finish_hidden_frame();
        } else if self.lan.active() {
            self.skip_frame_dt = false;
            self.pending_order_tick = None;
            self.discard_prepared_view();
            if let Some(session) = self.session.as_mut() {
                session.finish_feedback_frame();
            }
        }
    }

    /// A pause, game over and system suspension can overlap. Focus and
    /// occlusion affect input or presentation, not the elapsed play time.
    fn sync_match_time(&mut self) -> u32 {
        let active = self.running();
        self.match_time.sample(self.hud.ui_now(), active)
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub(crate) fn set_audio_active(&mut self, active: bool) {
        self.audio.set_active(active);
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
        self.resume_score_after_hide(hidden_at, now);
        if let Some(menu) = self.menu.as_mut() {
            menu.resume_after_hide(hidden_at, now);
        }
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn presentation_period(
        &self,
        frame: web_time::Duration,
    ) -> Option<web_time::Duration> {
        self.clock
            .presentation_period(frame)
            .filter(|_| self.running())
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn free_running(&self) -> bool {
        self.clock.free_running() && self.running()
    }

    // A new order needs a simulation step before the surface can show its
    // new endpoint. It does not move the normal presentation deadline.
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn order_needs_step(&self) -> bool {
        self.pending_order_tick == Some(self.tick()) && self.free_running()
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn order_needs_paint(&self) -> bool {
        self.pending_order_tick.is_some() && self.step_budget() == 0 && self.running()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn can_catch_up_before_paint(&self, shown_tick: u32) -> bool {
        self.clock.between_frames()
            && self.cfg.setup.lan_humans == 0
            && self.pending_order_tick.is_none()
            && self.tick() == shown_tick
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
        let mut batch = self.step_budget();
        let timed = self.clock.between_frames() && self.cfg.setup.lan_humans == 0;
        let free = self.clock.free_running();
        let advanced = self.tick().wrapping_sub(shown_tick);
        if now >= paint {
            // When a new endpoint is already ready, give it to the surface.
            // A pending order still needs its first turn before presentation.
            if advanced != 0 && (free || timed) && self.pending_order_tick != Some(self.tick()) {
                return None;
            }
            if timed {
                batch = batch.min(1);
            }
        }
        if batch == 0 {
            return None;
        }
        let (steps, next) = self.clock.poll(now, turn_budget(free, batch));
        if steps == 0 {
            return Some(next);
        }
        if !timed {
            self.run_steps(steps);
            return Some(next);
        }
        // The wall clock only decides when to return to the event loop.
        // Repay unused reservations before polling, even after a speed change.
        let before = self.tick();
        self.run_local_batch(steps, Some(paint.min(now + INPUT_SLICE)));
        let remaining = steps.saturating_sub(self.tick().wrapping_sub(before));
        if remaining > 0 && self.running() {
            self.clock.defer(remaining);
            return Some(now);
        }
        Some(next)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn pump_between_frames(&mut self, now: Instant, shown: u32) -> Option<Instant> {
        if !self.clock.between_frames() {
            return None;
        }
        self.pump_clock(now, now + INPUT_SLICE, shown)
    }

    /// Explicit, frame-indexed playback for deterministic capture scripts.
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn capture_step(&mut self) {
        if self.running() {
            self.run_steps(1);
        }
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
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

    #[cfg(any(test, not(target_arch = "wasm32")))]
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
        let transitioning = self.intro_pending
            || self.menu.as_deref().is_some_and(Menu::transitioning)
            || self.score_transitioning();
        let loading_percent = self
            .startup
            .as_ref()
            .map(|s| s.percent)
            .or_else(|| self.saves.progress());
        let (beams, shot_beams) = report_beam_counts(self.art.as_deref(), self.state.as_ref());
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
            "drawnEffects": self.art.as_deref().map(Art::effect_report),
            "impactLights": self.art.as_deref().map(Art::painted_impact_lights),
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
                serde_json::json!(self.session.as_deref().and_then(BattleSession::sync_stamp));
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

/// Only player orders create local effects. A request can return unchanged
/// state when all recipients refuse it, so moves and attacks also need a receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OrderCue {
    Move(i32, i32),
    Attack(u32),
    Enter(u32),
    None,
}

impl OrderCue {
    fn from_request(request: &Request, session: &BattleSession) -> Self {
        match *request {
            Request::Move { ref ids, .. } if matches!(ids.as_slice(), [id] if session.building_ground(*id).is_some()) => {
                Self::None
            }
            Request::Move { x, y, .. } | Request::AttackMove { x, y, .. } => Self::Move(x, y),
            Request::Attack { target, .. }
            | Request::ForceAttack { target, .. }
            | Request::GroupTarget { target, .. }
            | Request::Escort { target, .. } => Self::Attack(target),
            Request::Garrison { target, .. }
            | Request::Board { target, .. }
            | Request::EnterFacility { target, .. } => Self::Enter(target),
            _ => Self::None,
        }
    }
}

impl Game {
    pub(crate) fn in_shell(&self) -> bool {
        self.session.is_none() && !self.is_loading()
    }

    fn is_loading(&self) -> bool {
        self.startup.is_some() || self.saves.loading()
    }

    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub(crate) fn main_menu_mut(&mut self) -> Option<&mut Menu> {
        if self.intro_pending || self.report_page() != "main" {
            return None;
        }
        self.menu.as_deref_mut()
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

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn set_browser_fullscreen(&mut self, active: bool, supported: bool) {
        self.display.observe_browser_fullscreen(active, supported);
        self.hud
            .set_browser_fullscreen(self.display.browser_fullscreen());
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn browser_fullscreen_rect(&self) -> Option<crate::menu::dialogs::Rect> {
        if !self.host_available || self.quit || self.is_loading() || self.asset_page.is_some() {
            return None;
        }
        self.display.browser_fullscreen()?;
        if self.in_shell() {
            if self.intro_pending {
                return None;
            }
            self.menu.as_ref()?.browser_fullscreen_rect()
        } else if self.hud.menu
            && self.results.is_none()
            && self.debrief.is_none()
            && !self.closing()
        {
            self.hud.browser_fullscreen_rect()
        } else {
            None
        }
    }

    fn shell_pointer(&mut self, action: &str, x: i32, y: i32) {
        if let Some(page) = &mut self.asset_page {
            return page.pointer(action, x, y);
        }
        if self.intro_pending {
            return;
        }
        let start = {
            let Some(menu) = self.menu.as_mut() else {
                return;
            };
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
            let ready = menu.finish_event(&self.audio);
            if menu.quit {
                self.quit = true;
                return;
            }
            // Instant start (no sheets) or ExitOut already complete.
            start || ready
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
        if self.intro_pending {
            return;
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
            menu.finish_event(&self.audio) || start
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
                self.restore_lobby();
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
        let saved = self
            .cfg
            .setup
            .rows
            .iter()
            .map(|seat| seat.country)
            .collect();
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

    /// Only a successfully loaded match suspends the current lobby. Keep the
    /// first host configuration if another save replaces this match later.
    fn enter_loaded_match(&mut self, cfg: Config) {
        if self.lobby_before_load.is_none() {
            self.restore_lobby();
            self.lobby_before_load = Some(Box::new(std::mem::replace(&mut self.cfg, cfg)));
        } else {
            self.cfg = cfg;
        }
    }

    fn restore_lobby(&mut self) {
        let countries = self.lobby_countries.take();
        let faction = self.lobby_faction.take();
        let seed = self.lobby_seed.take();
        if let Some(host) = self.lobby_before_load.take() {
            self.cfg = *host;
            return;
        }
        if let Some(saved) = countries {
            for (seat, country) in self.cfg.setup.rows.iter_mut().zip(saved) {
                seat.country = country;
            }
        }
        if let Some(faction) = faction {
            self.cfg.faction = faction;
        }
        if let Some(seed) = seed {
            self.cfg.setup.seed = seed;
        }
    }

    fn deliver_parts(&mut self, parts: Box<Parts>) {
        self.saves = saves::Saves::new(&self.lib, &self.cfg);
        let Parts {
            lan_digest: _,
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
        } = *parts;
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
        #[cfg(any(test, not(target_arch = "wasm32")))]
        if let Some(inputs) = self.move_inputs.as_mut() {
            inputs.slots.fill(None);
        }
        self.chrono.release();
        self.script_cam.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.lan_panel =
                lan_panel::Panel::new(self.menu.as_deref().is_some_and(Menu::lan_english));
        }
        // Setup has already stopped its movie. Retain the mounted lobby and
        // map catalog so returning from the standings needs no second scan.
        self.parked_lobby = self.menu.take().filter(|m| {
            self.cfg.setup.lan_humans == 0 && !self.cfg.campaign && m.page() == "setup"
        });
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
            #[cfg(not(target_arch = "wasm32"))]
            if self.lan.active() {
                match self.lan_ready() {
                    Ok(false) => return self.draw_loading(c),
                    Ok(true) => {}
                    Err(e) => return self.abandon_load(e, c),
                }
            }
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

        self.draw_loading(c);

        let Some(startup) = self.startup.as_mut() else {
            return;
        };
        match startup::advance(startup, &mut self.lib, &mut self.cfg, Instant::now()) {
            Err(err) => self.abandon_load(err, c),
            #[cfg(not(target_arch = "wasm32"))]
            Ok(_) if self.lan.active() && startup.percent < startup::PCT_DONE => {
                if let Err(err) = self.lan.report_progress(startup.percent) {
                    self.abandon_load(err, c);
                }
            }
            Ok(_) => {}
        }
    }

    fn draw_loading(&self, c: &mut Canvas) {
        if let Some(startup) = self.startup.as_ref() {
            c.clear([12, 14, 22, 255]);
            #[cfg(not(target_arch = "wasm32"))]
            if self.lan.active() {
                return startup
                    .screen
                    .draw_lan(c, startup.percent, self.lan.load_progress());
            }
            startup.draw(c);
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
        if let Some(startup) = self.startup.take() {
            startup.abort_into(&mut self.lib);
        }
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
        #[cfg(not(target_arch = "wasm32"))]
        {
            *self.lan = Default::default();
        }
        self.clear_battle();
        // Restore Random sentinel / fixed lobby picks before Menu rebuild.
        self.restore_lobby();
        self.cfg.mission_globals = 0;
        self.open_menu();
    }

    fn open_menu(&mut self) {
        // Lobby chrome is always Allied; --direct never rebuilds a Menu.
        let _ = self.lib.select_side(0);
        self.audio.shell_cues(&self.lib);
        if !self.direct {
            self.menu = Some(match self.parked_lobby.take() {
                Some(menu) => menu,
                None => Box::new(Menu::new(&self.lib, &self.cfg)),
            });
        }
        self.intro_pending = self.menu.is_some();
    }

    /// A mission that follows another one loads without a menu to fall back on.
    fn abandon_load(&mut self, err: String, c: &mut Canvas) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.lan.active() {
            self.lan_failed(err);
            self.draw_shell_message(c);
            return;
        }
        if let Some(startup) = self.startup.take() {
            startup.abort_into(&mut self.lib);
        }
        self.restore_lobby();
        self.cfg.mission_globals = 0;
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
        if !self.mission_locked() && self.input.mode != Mode::Normal {
            self.input.mode = Mode::Normal;
            return;
        }
        self.open_battle_menu();
    }

    /// Open the in-battle overlay; remember pause so leave can restore it.
    pub(crate) fn open_battle_menu(&mut self) {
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
        if let Some(world) = self.session.as_deref().and_then(player_home_world) {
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
        if self.cfg.setup.lan_humans != 0 {
            return;
        }
        let cur = self.clock.speed() as i32;
        let next = (cur + delta).clamp(0, MAX_SPEED as i32) as u32;
        self.clock.set_local_speed(next);
        self.cfg.set_local_speed(next);
    }

    fn mission_locked(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(crate::hud::mission_input_locked)
    }

    fn battle_hover(&self) -> Option<(i32, i32)> {
        #[cfg(not(target_arch = "wasm32"))]
        if self.lan_panel_hit().is_some() {
            return None;
        }
        self.hover.filter(|_| !self.mission_locked())
    }

    fn pan_cam(&mut self, dx: i32, dy: i32) {
        if self.in_shell() || self.hud.menu || self.mission_locked() {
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
        if self.mission_locked() {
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
            // Touch hover previews a gesture. Only a mouse/trackpad can pan by hovering.
            None if self.mobile.is_some() => return,
            None => {
                #[cfg(target_os = "ios")]
                if self.input_source == tactum::InputSource::Touch {
                    return;
                }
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
        self.contacts.touch.cancel_field_press();
        #[cfg(not(target_arch = "wasm32"))]
        self.lan_panel.cancel_confirmation();
        self.press_origin = None;
        self.mouse_scroll.stop();
        self.input.abort_press();
    }

    fn painted_at(&self, x: i32, y: i32) -> Option<PaintedPick> {
        self.body_hit
            .filter(|&(hx, hy, _)| hx == x && hy == y)
            .map(|(_, _, hit)| hit)
            .or_else(|| {
                let view = self.views.displayed.as_ref()?;
                self.fog
                    .obscures_pick(view.camera, (x, y))
                    .then_some(PaintedPick(None))
            })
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

    fn begin_hud_press(&mut self, x: i32, y: i32) -> Option<Capture> {
        let locked = self.mission_locked();
        if !locked && let Some(spot) = self.radar_spot(x, y) {
            if let Some(power) = self.radar_power(spot) {
                return Some(Capture::RadarPower(power.key.to_owned()));
            }
            if self.radar_order(spot).is_some() {
                return Some(Capture::Radar);
            }
            self.center_radar_spot(spot);
            return None;
        }
        let press = self.hud.begin_control(x, y, locked)?;
        if press.on_press() {
            self.hud_pointer(x, y);
        }
        Some(Capture::Hud(press))
    }

    fn radar_spot(&self, x: i32, y: i32) -> Option<RadarSpot> {
        if matches!(self.state.as_ref(), Some(BattleResponse::State { mission: Some(m), .. }) if m.radar_offline)
        {
            return None;
        }
        self.hud.radar_spot(self.land.as_ref()?, x, y)
    }

    /// Hover, press and release use the same live charge and playable area.
    fn radar_power(&self, spot: RadarSpot) -> Option<RadarPower<'_>> {
        let Mode::Support(key) = &self.input.mode else {
            return None;
        };
        if self.hud.paused || self.mission_locked() {
            return None;
        }
        let land = self.land.as_ref()?;
        let cell = spot.cell;
        if !land.in_playable(cell.0, cell.1) {
            return None;
        }
        let power = ready_support(self.state.as_ref()?, key)?;
        let icon = radar_power_icon(self.lib.profile(), power.kind)?;
        // The last painted hit region may outlive a power loss between inputs.
        if self.session.as_ref()?.local_radar_online() == Some(false) {
            return None;
        }
        Some(RadarPower { key, cell, icon })
    }

    /// Unit order that a click on the small map gives, with the input state after it.
    fn radar_order(&self, spot: RadarSpot) -> Option<(Input, Request)> {
        if self.hud.paused
            || self.mission_locked()
            || self.input.selected.is_empty()
            || !matches!(self.input.mode, Mode::Normal | Mode::AttackMove)
        {
            return None;
        }
        let (land, state) = (self.land.as_ref()?, self.state.as_ref()?);
        let cell = Some(spot.cell).filter(|&(x, y)| land.in_playable(x, y));
        let mut input = self.input.clone();
        let request = input.unit_order_on_map(spot.unit, cell, state, self.session.as_ref()?)?;
        Some((input, request))
    }

    fn center_radar_spot(&mut self, spot: RadarSpot) {
        if !self.mission_locked()
            && let Some(land) = &self.land
        {
            self.nav.follow = None;
            self.cam = clamp_cam(self.cam_lim, crate::hud::camera_over(land, spot.cell));
        }
    }

    fn radar_icon(&self, x: i32, y: i32) -> crate::cursor::Icon {
        use crate::cursor::Icon;
        let Some(spot) = self.radar_spot(x, y) else {
            return Icon::Arrow;
        };
        if let Some(power) = self.radar_power(spot) {
            return power.icon;
        }
        let Some((_, request)) = self.radar_order(spot) else {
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
        if let Some(prompt) = self.hud.take_target_prompt() {
            if let Some(controls) = self.mobile.as_mut() {
                controls.disarm();
            }
            self.audio.target_prompt(prompt);
        }
        if self.hud.take_queue_rejection(self.session.as_deref()) {
            // Rejected clicks have no build request or acceptance receipt.
            self.audio.general("guibuildsound");
            self.audio.general("scoldsound");
        }
        if let Some(key) = self.hud.take_button_sound() {
            self.audio.general(key);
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
        if self.mission_locked() {
            self.cam = cam_before;
        }
        // A mission can leave the view outside the open area until it moves.
        if self.cam != cam_before {
            self.cam = clamp_cam(self.cam_lim, self.cam);
        }
        if self.cfg.setup.lan_humans == 0 && speed != self.clock.speed() {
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
        let input_at = self.cfg.frames.map(|_| web_time::Instant::now());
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
                && !matches!(
                    self.input.mode,
                    Mode::Support(_) | Mode::ChronoTarget { .. }
                )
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
            self.audio
                .selection(self.input.selection_speaker.as_slice());
            // Explicit click / marquee, including a repeat of the same selection.
            self.target_lines.restart(self.tick());
        }
    }

    fn run_steps(&mut self, steps: u32) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.lan.active() {
            self.lan_steps(steps);
            return;
        }
        // Re-read selection each batch so mid-burst deaths drop from Step orders.
        for n in step_batches(steps) {
            if self.hud.paused || self.hud.menu || self.session.is_none() {
                break;
            }
            self.run_local_batch(n, None);
        }
    }

    fn run_local_batch(&mut self, ticks: u32, deadline: Option<Instant>) {
        let mut selected = std::mem::take(&mut self.step_selection);
        selected.clone_from(&self.input.selected);
        self.apply_order_until(Request::Step { ticks, selected }, None, deadline);
    }

    fn dispatch(&mut self, request: Request) {
        self.dispatch_at(request, None);
    }

    fn dispatch_at(&mut self, mut request: Request, _input_at: Option<Instant>) {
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
                .record(request, self.session.as_deref(), self.hud.ui_now())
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
        #[cfg(not(target_arch = "wasm32"))]
        if self.lan.active() {
            self.lan_submit(crate::lan::Input::Order(request));
            return;
        }
        self.apply_order(request, _input_at);
    }

    fn apply_order(&mut self, request: Request, input_at: Option<Instant>) {
        self.apply_order_until(request, input_at, None);
    }

    fn apply_order_until(
        &mut self,
        request: Request,
        _input_at: Option<Instant>,
        deadline: Option<Instant>,
    ) {
        let tick = self.tick();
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
        let clear_trail = match &request {
            Request::Stop { ids }
            | Request::GroupTarget { ids, .. }
            | Request::Garrison { ids, .. }
            | Request::EnterFacility { ids, .. }
            | Request::RepairTarget { ids, .. }
            | Request::DisarmCharge { ids, .. }
            | Request::Dock { ids, .. }
            | Request::Board { ids, .. }
            | Request::GuardArea { ids, .. }
            | Request::Escort { ids, .. }
            | Request::Guard { ids }
            | Request::Attack { ids, .. }
            | Request::ForceAttack { ids, .. }
            | Request::AttackGround { ids, .. }
            | Request::AttackTerrain { ids, .. }
            | Request::AttackMove { ids, .. } => Some(ids.as_slice()),
            Request::Demolish { id, .. }
            | Request::Capture { id, .. }
            | Request::PlantCharge { id, .. }
            | Request::Infiltrate { id, .. }
            | Request::EngineerRepair { id, .. } => Some(std::slice::from_ref(id)),
            _ => None,
        };
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let clear_trail = if let Some(ids) = clear_trail {
            self.target_lines.stage_clear(ids);
            true
        } else {
            false
        };
        let sound = self.audio.receipt(&request, self.state.as_ref(), session);
        if self.cfg.setup.lan_humans == 0 {
            self.saves
                .record(tick, &request, self.cfg.campaign, session);
        }
        let announced = debrief::announced(session);
        let cue = OrderCue::from_request(&request, session);
        let resp = match request {
            Request::Step { ticks, selected } => {
                let response = session.step_while(ticks, &selected, || {
                    deadline.is_none_or(|end| Instant::now() < end)
                });
                self.step_selection = selected;
                response
            }
            other if self.cfg.setup.lan_humans != 0 => {
                session.dispatch_human(session.local_side(), other)
            }
            other => session.dispatch(other),
        };
        if self.cfg.setup.lan_humans == 0
            && let BattleResponse::State { tick: now, .. } = &resp
        {
            self.saves.checkpoint(tick, *now, session);
        }
        // A single step batch can both declare and finish a skirmish. In that
        // case the live decision has already moved into the completed state.
        let news = match &resp {
            BattleResponse::State {
                winner: Some(result),
                ..
            } if stepping && !self.cfg.campaign && self.declared_at.is_none() => Some(*result),
            _ => debrief::announced(session).filter(|&result| Some(result) != announced),
        };
        match resp {
            BattleResponse::State { .. } => {
                if !stepping {
                    let receipts = session.drain_feedback();
                    self.audio.accepted(sound, &receipts);
                    match cue {
                        OrderCue::Move(x, y)
                            if !receipts.is_empty() && session.explored_cell(x, y) =>
                        {
                            if let Some(art) = &mut self.art {
                                art.note_move(
                                    &self.lib,
                                    (x, y),
                                    session.bridge_height(x, y).unwrap_or(0),
                                    tick,
                                );
                            }
                        }
                        OrderCue::Attack(target) if receipts.iter().any(|f| f.target == target) => {
                            self.motion.flash_object(target, tick);
                        }
                        OrderCue::Enter(target) => self.motion.flash_object(target, tick),
                        _ => {}
                    }
                }
                for event in session.drain_life_events() {
                    self.audio.life_event(&mut self.hud, event);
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
                    self.audio
                        .updates(&resp, self.state.as_ref(), session, land, self.cam);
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
                    // These blasts can reach lit pixels. They carry no notices or sounds.
                    for (event, tid, loss) in session.drain_masked_explosions() {
                        art.note_masked_explosion(
                            &self.lib,
                            event,
                            tid.as_deref(),
                            loss.as_ref(),
                            Some(land),
                        );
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
                            self.motion.flash_object(event.target, event.tick);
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
                // Audio, motion and effects above compare both generations.
                let was_input_locked = self
                    .state
                    .as_ref()
                    .is_some_and(crate::hud::mission_input_locked);
                if let Some(previous) = self.state.replace(resp) {
                    session.recycle_response(previous);
                }
                if self.mission_locked() && !was_input_locked && !self.closing() {
                    self.abort_field_gesture();
                    self.clear_keys();
                    self.hud.clear_hover_tip_state();
                    self.body_hit = None;
                    if self.lib.profile() == ProfileId::Yuri {
                        self.input.end_sidebar_targeting();
                    }
                }
                self.message = None;
                if clear_trail {
                    self.target_lines.commit_clear();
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
                    #[cfg(any(test, not(target_arch = "wasm32")))]
                    if let (Some(inputs), Some(stamp), Some(released)) =
                        (self.move_inputs.as_mut(), stamp, _input_at)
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
                if self.mission_over() || self.settled_skirmish() {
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

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn has_pointer(&self) -> bool {
        self.pointer.is_some()
    }

    pub fn draw_pointer(&mut self, c: &mut Canvas, pos: (i32, i32), elapsed_ms: f64) -> bool {
        // Mission lock hides the pointer (OS cursor stays hidden via `true`).
        // Endgame / pause / menu keep an arrow; closing() already owns endgame input.
        if self.mission_locked() && !self.hud.menu && !self.hud.paused && !self.closing() {
            return true;
        }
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
            (self.battle_hover(), self.land.as_ref(), self.state.as_ref())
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
                let Some(power) = self.state.as_ref().and_then(|s| ready_support(s, key)) else {
                    return Icon::Arrow;
                };
                return match power.kind {
                    "shield" => {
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
        if session.grounded_emplacement(&self.input.selected) {
            return Icon::Arrow;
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
            self.views.retire_prepared(view);
        }
    }

    /// Consume transient feedback at the usual frame boundary, without
    /// publishing unshown poses for mouse picking after the window returns.
    #[cfg(any(test, not(target_arch = "wasm32")))]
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
                .battle_hover()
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
    #[cfg(any(test, not(target_arch = "wasm32")))]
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

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn render_profile(&mut self) -> Option<&mut scene::Profile> {
        self.views.list.profile.as_deref_mut()
    }

    fn paint_world(&mut self, c: &mut Canvas, cam: (i32, i32)) -> Option<BattleView> {
        if self.state.is_none() || self.land.is_none() || self.art.is_none() || self.decor.is_none()
        {
            c.clear([0, 0, 0, 255]);
            return None;
        }
        let alpha = self.clock.alpha();
        let mut list = std::mem::take(&mut self.views.list);
        list.alpha = alpha;
        let start = self.cfg.frames.map(|_| Instant::now());
        self.motion.sample_frame(
            self.state.as_ref().unwrap(),
            self.land.as_ref().unwrap(),
            cam,
            alpha,
            self.session.as_deref(),
            (&mut list.samples, Some(c.field_width())),
        );
        let poses = std::mem::take(&mut list.samples.poses);
        if let Some(start) = start {
            let p = list.profile.get_or_insert_with(Default::default);
            p.poses += start.elapsed();
            p.paints += 1;
            p.sampled += poses.len() as u64;
            p.candidates += list.samples.candidates.len() as u64;
        }
        if let (Some(land), Some(session)) = (&mut self.land, self.session.as_ref()) {
            self.ground.sync_banks(land, session);
        }
        let decor = self.decor.as_mut().unwrap();
        let land = self.land.as_ref().unwrap();
        scene::Profile::timed(list.profile.as_mut().map(|p| &mut p.ground), || {
            decor.prepare_lights(land, self.state.as_ref().unwrap());
            decor.animation_speed = self.clock.speed();
            self.ground
                .paint(c, land, cam, decor.frame_light(self.session.as_deref()));
        });
        self.art
            .as_mut()
            .unwrap()
            .set_show_hidden(self.hud.show_hidden());
        self.art.as_mut().unwrap().animation_speed = self.clock.speed();
        self.fog.set_raster(c);
        self.input.hover = self.viewport.field.hover(self.battle_hover());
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
                session: self.session.as_deref(),
                input: &self.input,
                cam,
                poses: &poses,
                drawn: self.views.drawn_feet(),
                shrouded: &[],
            },
            self.range_clock
                .frame(self.hud.ui_now(), self.show_action_lines),
            &mut list,
        );
        self.views.list = list;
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
                bar.draw_message_strip(c, self.hud.panel_inset());
            }
            self.hud.draw_panel(
                c,
                &self.lib,
                self.input.hover,
                self.clock.speed(),
                self.session.as_deref(),
            );
            return false;
        }
        let observer = self
            .session
            .as_deref()
            .is_some_and(BattleSession::local_is_observer);
        let cam = self.cam;
        let speed = self.clock.speed();
        let mut buffer = self.viewport.buffer();
        let (view, hovered, new_move) = {
            let cam = self.viewport.field.camera(cam);
            let c = buffer.as_mut().unwrap_or(&mut *c);
            let Some(view) = self
                .views
                .take_current(
                    self.tick(),
                    cam,
                    self.viewport.field.hover(self.battle_hover()),
                )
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
                        art: self.art.as_deref(),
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
                    |_stamp| {
                        #[cfg(any(test, not(target_arch = "wasm32")))]
                        if let Some(inputs) = self.move_inputs.as_mut() {
                            inputs.mark_painted(_stamp);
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
        let scale = self.views.list.profile.as_mut().map(|p| &mut p.scale);
        scene::Profile::timed(scale, || self.viewport.finish(buffer, c));

        // Bottom bar above the scene, under the menu overlay drawn by Hud.
        if self.mobile.is_none()
            && let Some(bar) = self.bar.as_ref()
        {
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
        // Keep the last live radar state while the final announcement plays.
        // Settlement releases observer vision without a power change in battle.
        if !self.settled_skirmish() {
            self.hud.set_radar_signal(
                self.session
                    .as_deref()
                    .and_then(BattleSession::local_radar_online),
            );
        }
        let field_target = self.battle_hover().and_then(|(x, y)| {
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
        self.input.hover = self.battle_hover().unwrap_or((-1, -1));
        let touch_labels = self.mobile.is_some() && !self.hud.menu && c.labels.active;
        if touch_labels {
            c.labels.active = false;
        }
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
            self.session.as_deref().zip(self.art.as_deref()),
        );
        if touch_labels {
            c.labels.active = true;
        }
        self.input.hover = world_hover;
        self.draw_controls(c);
        if !self.hud.menu
            && let Some(rising) = self
                .session
                .as_deref_mut()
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
                self.viewport.field.left + 16,
                16,
                self.viewport.field.width - self.viewport.field.left - 32,
                BATTLE_H - 48,
                14,
                [255, 160, 96, 255],
            );
        }
        self.hud.draw_notices(c);
        #[cfg(not(target_arch = "wasm32"))]
        self.draw_lan_panel(c);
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
        if !setup.occupied(row) {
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
        } else if (self.height..BATTLE_H).contains(&y) || (0..self.left).contains(&x) {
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

fn ready_support<'a>(state: &'a BattleResponse, key: &str) -> Option<&'a SupportView> {
    let BattleResponse::State {
        support: Some(items),
        ..
    } = state
    else {
        return None;
    };
    items
        .iter()
        .find(|s| s.key == key && s.ready && !s.paused && s.remaining == 0)
}

/// Drop stale Support targeting when the armed key is missing, unready, paused, or charging.
/// Compares in place — no per-frame key clone into a new Mode.
fn sync_support_mode_after_state(input: &mut Input, resp: &BattleResponse) {
    let (Mode::Support(key) | Mode::ChronoTarget { key, .. }) = &input.mode else {
        return;
    };
    if ready_support(resp, key).is_none() {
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

/// The base radar uses the battlefield power cursors. The expansion
/// provides alternate artwork and a different set of permitted actions.
fn radar_power_icon(profile: ProfileId, kind: &str) -> Option<crate::cursor::Icon> {
    use crate::cursor::Icon;
    let icon = power_icon(kind);
    match (profile, icon) {
        (ProfileId::Ra2, Icon::Support | Icon::Nuke | Icon::Storm | Icon::Curtain) => Some(icon),
        (
            ProfileId::Yuri,
            Icon::Support
            | Icon::Nuke
            | Icon::Storm
            | Icon::Dominator
            | Icon::SpyPlane
            | Icon::Reveal,
        ) => Some(icon.small()),
        _ => None,
    }
}

fn power_icon(kind: &str) -> crate::cursor::Icon {
    use crate::cursor::Icon;
    match kind {
        "paradrop" => Icon::Support,
        "chrono" => Icon::Chrono,
        "nuke" => Icon::Nuke,
        "storm" => Icon::Storm,
        "iron" => Icon::Curtain,
        "dominator" => Icon::Dominator,
        "mutate" => Icon::Mutate,
        "reveal" => Icon::Reveal,
        "spyplane" => Icon::SpyPlane,
        _ => Icon::Arrow,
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
