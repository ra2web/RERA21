//! Web Worker adapter. DOM events and device audio stay on the page. Game
//! state, cursor integration, pointer picking and composition stay in Rust.
use crate::{
    BUILD_LABEL,
    canvas::Canvas,
    commands::Chord,
    config,
    game::Game,
    menu::font::Overlay,
    pointer,
    present::{self, CONTENT_HEIGHT as HEIGHT, CONTENT_WIDTH as WIDTH},
};
use rera21_client::{surface::Contact, touch::Phase};
use wasm_bindgen::prelude::*;
use web_time::Instant;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace=globalThis,js_name=visitWebsite,catch)]
    pub(crate) fn visit_website() -> Result<(), JsValue>;
    #[wasm_bindgen(js_namespace=globalThis,js_name=mixList,catch)]
    fn mix_list() -> Result<String, JsValue>;
    #[wasm_bindgen(js_namespace=globalThis,js_name=mixRead,catch)]
    fn mix_read(key: &str, offset: f64, len: usize) -> Result<Vec<u8>, JsValue>;
    #[wasm_bindgen(js_namespace=globalThis,js_name=audioSamples)]
    pub(crate) fn host_audio(data: &[f32], hz: u32);
    #[wasm_bindgen(js_namespace=globalThis,js_name=logFault)]
    fn fail(text: &str);
    #[wasm_bindgen(js_namespace=globalThis,js_name=fontData,catch)]
    fn font() -> Result<Vec<u8>, JsValue>;
    #[wasm_bindgen(js_namespace=globalThis,js_name=touchSettings)]
    pub(crate) fn touch_settings() -> Option<String>;
    #[wasm_bindgen(js_namespace=globalThis,js_name=storeTouchSettings)]
    pub(crate) fn store_touch_settings(json: &str);
}

pub(crate) fn host_files() -> Result<Vec<(String, u64)>, String> {
    let list = mix_list().map_err(|_| "Cannot read game file index")?;
    serde_json::from_str(&list).map_err(|e| e.to_string())
}
pub(crate) fn host_read(name: &str, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    mix_read(name, offset as f64, len).map_err(|_| format!("Read error {name} {offset}+{len}"))
}
pub(crate) fn host_font() -> Option<Vec<u8>> {
    font().ok().filter(|b| !b.is_empty())
}

/// Read on the coordinator after awaiting initThreadPool, before creating a client.
#[wasm_bindgen]
pub fn helpers() -> usize {
    rera21_parallel::helper_count()
}

/// Monotonic wrapping counter per Wasm instance, independent of battle state.
#[wasm_bindgen]
pub fn completed_tasks() -> u32 {
    rera21_parallel::completed_tasks()
}

/// Completed render partitions, counted independently of simulation tasks.
#[wasm_bindgen]
pub fn render_tasks() -> u32 {
    rera21_parallel::render_tasks()
}

#[wasm_bindgen]
pub struct Client {
    game: Game,
    surface: Canvas,
    overlay: Overlay,
    rgba: Canvas,
    last: Instant,
    hidden: Option<Instant>,
    shown: u32,
    point: Option<(f64, f64)>,
    battle_cursor: bool,
    painted: bool,
}
#[wasm_bindgen]
impl Client {
    #[wasm_bindgen(constructor)]
    pub fn new(profile: &str, direct: bool, locale: Option<String>) -> Result<Client, String> {
        std::panic::set_hook(Box::new(|e| fail(&e.to_string())));
        let mut args = vec!["--assets", "/game", "--profile", profile];
        if direct {
            args.push("--direct");
        }
        let mut cfg = config::parse_from(args.into_iter().map(String::from), None)?;
        cfg.lobby_launch.ui = locale.as_deref().into();
        let mut game = Game::new(cfg)?;
        game.display.use_virtual_screen();
        let mut surface = Canvas::new();
        game.set_surface(WIDTH, HEIGHT, &mut surface);
        Ok(Client {
            game,
            surface,
            overlay: Overlay::new(WIDTH, HEIGHT),
            rgba: Canvas::new(),
            last: Instant::now(),
            hidden: None,
            shown: 0,
            point: None,
            battle_cursor: false,
            painted: false,
        })
    }
    pub fn width(&self) -> u32 {
        WIDTH
    }
    pub fn height(&self) -> u32 {
        HEIGHT
    }
    pub fn label(&self) -> String {
        BUILD_LABEL.into()
    }
    pub fn quit(&self) -> bool {
        self.game.quit
    }
    /// Coordinates in the current canvas, so the host can request fullscreen
    /// directly from a trusted pointer or touch event without awaiting a worker.
    pub fn fullscreen_rect(&self) -> Option<Vec<i32>> {
        if self.hidden.is_some() {
            return None;
        }
        let (x, y, w, h) = self.game.browser_fullscreen_rect()?;
        Some(vec![x, y, w, h])
    }

    pub fn set_fullscreen(&mut self, active: bool, supported: bool) {
        self.game.set_browser_fullscreen(active, supported);
    }

    pub fn tick(&self) -> u32 {
        self.shown
    }
    pub fn report(&self) -> String {
        self.game.report()
    }
    pub fn painted(&self) -> bool {
        self.painted
    }
    pub fn eligible(&self) -> bool {
        self.battle_cursor
    }

    /// Milliseconds until another timed slice, or a negative value when
    /// only a new frame may resume the simulation.
    pub fn pump(&mut self) -> f64 {
        // Stop if the presenter disappeared without sending a visibility event.
        // A slow but live display must not cap the number of turns per frame.
        let now = Instant::now();
        if self.hidden.is_some() || now.saturating_duration_since(self.last).as_secs() >= 1 {
            return -1.0;
        }
        self.game
            .pump_between_frames(now, self.shown)
            .map_or(-1.0, |next| {
                next.saturating_duration_since(Instant::now()).as_secs_f64() * 1000.0
            })
    }

    /// The view is valid until the next call into Wasm. Read the current
    /// memory buffer after painting because loading a map may grow it.
    pub fn paint(&mut self) -> usize {
        if self.hidden.is_none() {
            let now = Instant::now();
            let dt = now.saturating_duration_since(self.last).as_secs_f64() * 1000.;
            self.last = now;
            let g = &mut self.game;
            g.pump_clock(now, now, self.shown);
            g.set_surface(WIDTH, HEIGHT, &mut self.surface);
            self.surface.labels.begin();
            // Loading can finish during a paint. Use the scene actually drawn,
            // not just the state prepared for the next frame. Menus still
            // receive absolute input for hover but use the system pointer.
            self.battle_cursor = g.frame(dt, &mut self.surface).is_some()
                && pointer::available(g.running(), g.has_pointer());
            self.painted = self.battle_cursor
                && self
                    .point
                    .and_then(|(x, y)| present::logical(WIDTH, HEIGHT, x, y))
                    .is_some_and(|p| g.draw_pointer(&mut self.surface, p, dt));
            self.overlay.update(&self.surface.labels);
            present::composite_web(&self.surface, &self.overlay.pixels, &mut self.rgba);
            g.presented();
            self.shown = g.tick();
        }
        self.rgba.pixels.as_ptr() as usize
    }

    /// Browser pointer IDs are numbers. Widen them only after crossing Wasm.
    pub fn contact(&mut self, id: u32, phase: u8, x: f64, y: f64) {
        if self.hidden.is_some() {
            return;
        }
        let id = u64::from(id);
        let size = (WIDTH, HEIGHT);
        let project = |phase| Contact::from_surface(id, phase, (x, y), size, size);
        let contact = match phase {
            0 => project(Phase::Start),
            1 => project(Phase::Move),
            2 => project(Phase::End),
            _ => Contact::cancelled(id),
        };
        if contact.phase == Phase::Start {
            self.point = None;
            self.painted = false;
        }
        self.game.contact(contact.id, contact.phase, contact.pos);
    }

    pub fn use_mouse(&mut self) {
        self.game.use_mouse();
    }

    /// A direct launch or a focus reset may have no absolute mouse position.
    pub fn capture(&mut self) {
        if self.eligible() && self.point.is_none() {
            self.point = Some((f64::from(WIDTH) / 2., f64::from(HEIGHT) / 2.));
        }
    }

    /// Absolute coordinates and movement deltas use the same backing pixels.
    /// A button edge under lock uses the last virtual position, never the
    /// stationary DOM cursor. Bit 0=Shift, 1=Ctrl, 2=Alt.
    pub fn pointer(&mut self, action: &str, x: f64, y: f64, relative: bool, modifiers: u8) {
        if action == "leave" {
            self.leave();
            return;
        }
        if self.hidden.is_some() {
            return;
        }
        let at = if relative {
            let Some(at) = self.point else { return };
            at
        } else {
            (0., 0.)
        };
        if let Some(next) = pointer::advance((WIDTH, HEIGHT), (WIDTH, HEIGHT), 1., at, (x, y))
            && let Some((px, py)) = present::logical(WIDTH, HEIGHT, next.0, next.1)
        {
            self.point = Some(next);
            self.game.pointer_with_alt(
                action,
                px,
                py,
                modifiers & 1 != 0,
                modifiers & 2 != 0,
                modifiers & 4 != 0,
            );
        }
    }
    pub fn leave(&mut self) {
        self.game.leave_canvas();
        self.point = None;
        self.painted = false;
    }
    /// A browser can consume Escape without ever sending a keyboard event.
    /// Dispatch one shared Escape action. A special cursor (repair, sell,
    /// placement) is cancelled first, just as with the physical key.
    pub fn unlock(&mut self) {
        self.reset_input();
        if self.game.running() {
            self.game.key("Escape");
        }
    }
    pub fn reset_input(&mut self) {
        self.game.cancel_contacts();
        self.leave();
        self.game.clear_keys();
    }

    pub fn modifiers(&mut self, flags: u8) {
        if self.hidden.is_none() {
            self.game
                .pointer_modifiers(flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
        }
    }

    pub fn key(&mut self, code: &str, down: bool) {
        if self.hidden.is_some() {
            return;
        }
        if self.game.in_shell() {
            if down {
                self.game.key(code)
            }
        } else if let Some(k) = Chord::script(code) {
            self.game.key_event(k, down);
        }
    }
    pub fn text(&mut self, text: &str) {
        if self.hidden.is_none() {
            self.game.input_text(text)
        }
    }
    pub fn wheel(&mut self, lines: f32, zoom: bool) {
        if self.hidden.is_some() {
            return;
        }
        if zoom {
            self.game.zoom_wheel(lines)
        } else {
            self.game.wheel_lines(lines)
        }
    }
    pub fn focus(&mut self, active: bool) {
        if !self.game.set_host_available(active) {
            return;
        }
        self.last = Instant::now();
        if active {
            if let Some(at) = self.hidden.take() {
                self.game.resume_after_hide(at, self.last)
            }
        } else {
            self.hidden = Some(self.last);
            self.battle_cursor = false;
            self.reset_input();
        }
        self.game.discard_prepared_view();
        self.game.suspend_clock(self.last);
    }
}
