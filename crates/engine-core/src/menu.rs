//! Native shell menu: 800×600 logical UI scaled 8:5 onto the 1280×960 canvas.

pub(crate) mod campaign_catalog;
mod campaign_page;
pub(crate) mod debrief;
pub(crate) mod dialogs;
mod display_page;
pub(crate) mod font;
pub(crate) mod gallery;
use crate::audio::Settings;
use crate::game::saves::SaveInfo;
use dialogs::{Channel, Pick, SHELL_BARS, SHELL_LIST, ShellAssets, Slots, Storage};
mod lan;
pub(crate) mod loading;
mod maps;
mod movie;
pub(crate) mod results;
mod setup;
pub(crate) use maps::{battlefield_label, load_csf};
pub(crate) use setup::{COUNTRY_NAMES, FLAG_FILES, load_pcx};
mod skin;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod title;

use crate::canvas::{Canvas, as_pixels_mut};
use crate::config::{Config, LobbyScope, Setup};
use crate::display::DisplayState;
use crate::library::Library;
use crate::settings::Skirmish;
use gallery::Gallery;
use maps::Catalog;
use movie::Movie;
pub(crate) use movie::{Clip as MovieClip, chinese_ui as movie_chinese_ui};
use setup::Panel;
use skin::{BTN_ROWS, RailNav, Skin};
use web_time::Instant;

pub(crate) const LOGIC_W: i32 = 800;
pub(crate) const LOGIC_H: i32 = 600;
const PHYS_W: i32 = 1280;
const PHYS_H: i32 = 960;

const RAIL_X0: i32 = 644;
const RAIL_X1: i32 = 789;
const RAIL_Y0: i32 = 199;
const RAIL_ROW_H: i32 = 42;
// The web host has no multiplayer entry. Keep the upper buttons contiguous.
const MAIN_OPTIONS: usize = if cfg!(target_arch = "wasm32") { 1 } else { 2 };
const MAIN_GAME_DATA: usize = MAIN_OPTIONS + 1;
const MAIN_MODS: usize = MAIN_OPTIONS + 2;
const MAIN_WEBSITE: usize = MAIN_MODS + 1;
const MAIN_UPDATE: usize = MAIN_WEBSITE + 1;
const MAIN_FULLSCREEN: usize = BTN_ROWS - 2;
/// Row-8 center y = 199 + 8×42 + 21. Tests only.
#[cfg(test)]
const RAIL_LAST_CENTER_Y: i32 = 556;

/// Setup nameplate band: `sdmpbtn` at (644,157) 156×84.
const PLATE_X0: i32 = 644;
/// Inclusive band right edge; tests paint/count the full plate width.
#[cfg(test)]
const PLATE_X1: i32 = 799;
const PLATE_Y0: i32 = 157;
/// Inclusive band bottom; tests assert two nameplate lines fit inside.
#[cfg(test)]
const PLATE_Y1: i32 = 240;
const PLATE_W: i32 = skin::PLATE_W;

use crate::config::MAX_SPEED;
const YELLOW: [u8; 4] = dialogs::INK;

/// Independent shell UI clock: 30 animation frames per second.
const UI_FPS: u128 = 30;
/// Slide sheet plays indices 0..=5 (six frames) after the per-row delay.
const SLIDE_FRAMES: u32 = 6;
/// The stagger covers nine rail slots and three auxiliary controls.
const NAV_TICKS: u32 = BTN_ROWS as u32 + 3 + SLIDE_FRAMES;

#[derive(Default)]
struct ShellCues {
    button: bool,
    motion: Option<&'static str>,
    emblem: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NavPhase {
    Idle,
    /// Retract current rail; background stays on the old page.
    Out,
    /// Expand the new page after the background swap.
    In,
    /// Setup start: retract-only exit before load; never runs [`NavPhase::In`].
    ExitOut,
}

/// Non-blocking page-change animation driven by [`Menu::ui_now_ms`].
#[derive(Clone, Debug)]
struct NavAnim {
    phase: NavPhase,
    pending: Option<&'static str>,
    /// `ui_now_ms` at the start of the current phase.
    phase_origin_ms: u128,
    show_labels: bool,
    out_preview: bool,
    /// Preview chrome is animating (hide map thumb + title while running).
    preview_busy: bool,
    /// One-shot: ExitOut finished; [`Menu::take_load_ready`] consumes before load.
    load_ready: bool,
}

impl NavAnim {
    fn idle() -> Self {
        Self {
            phase: NavPhase::Idle,
            pending: None,
            phase_origin_ms: 0,
            show_labels: true,
            out_preview: false,
            preview_busy: false,
            load_ready: false,
        }
    }
}

pub(crate) enum MenuAction {
    Visit(crate::website::Page),
    Lan(crate::lan::Action),
    GameData,
    Mods,
    SavePlayerName(String),
    SaveAssists,
    List,
    Load(String),
    Sound,
    Preview(Settings),
    Persist,
}

/// Interactive lobby before a match starts.
pub struct Menu {
    pub quit: bool,
    #[cfg(target_arch = "wasm32")]
    browser_fullscreen_supported: bool,
    page: &'static str,
    lan: lan::Lobby,
    skin: Skin,
    movie: Movie,
    movie_zh: bool,
    briefing: Option<movie::Clip>,
    briefing_pending: bool,
    panel: Panel,
    maps: Catalog,
    campaigns: campaign_page::Page,
    saves: Slots,
    save_press: Option<Pick>,
    sound: Settings,
    sound_press: Option<Channel>,
    assist_press: Option<Assist>,
    setup_press: Option<(Setup, u32)>,
    display_page: display_page::Page,
    control_art: ShellAssets,
    pending_action: Option<MenuAction>,
    // Editing the lobby may also commit a player name on focus loss.
    pending_skirmish: Option<Skirmish>,
    error: Option<String>,
    update_notice: Option<String>,
    gallery: Gallery,
    logic: Canvas,
    hover: (i32, i32),
    /// Rail row captured on pointer-down; release must hit the same row.
    press_row: Option<usize>,
    /// True while a press began on the right rail (blocks left-panel penetration).
    press_rail: bool,
    /// Wall-clock origin for the independent 30fps UI animation clock.
    ui_origin: Instant,
    capture_time: Option<Instant>,
    /// Explicit bias added by [`Self::advance_ui_clock`] (tests); does not touch `Instant`.
    ui_bias_ms: u128,
    nav: NavAnim,
    cues: ShellCues,
}

/// Seat indices bind to the same rules section as the starting units, even
/// when a rules file lists its countries in a different order.
pub(crate) fn country_name<'a>(
    rules: &rera21_assets::ini::Ini,
    csf: &'a std::collections::HashMap<String, String>,
    index: usize,
) -> &'a str {
    let Some(&section) = loading::COUNTRY_KEYS.get(index) else {
        return "???";
    };
    let label = |key: &str| {
        csf.get(&key.trim().to_ascii_lowercase())
            .map(|text| text.trim())
            .filter(|text| !text.is_empty())
    };
    rules
        .get(section, "UIName")
        .and_then(label)
        .or_else(|| label(&format!("Name:{section}")))
        .unwrap_or(COUNTRY_NAMES[index])
}

impl Menu {
    /// Build skin, movie, setup panel, gallery, and map catalog from `lib` / `cfg`.
    pub fn new(lib: &Library, cfg: &Config) -> Self {
        let csf = load_csf(lib, &cfg.profile);
        let movie_zh = cfg.lobby_launch.ui.chinese_or(movie::chinese_ui(|key| {
            csf.get(key).map_or("", String::as_str)
        }));
        let panel = Panel::with_csf(lib, &csf);
        let maps = Catalog::with_csf(lib, cfg, csf);
        Self {
            quit: false,
            #[cfg(target_arch = "wasm32")]
            browser_fullscreen_supported: false,
            page: "main",
            lan: lan::Lobby::new(&maps),
            skin: Skin::new(lib),
            movie: Movie::new(lib),
            movie_zh,
            briefing: None,
            briefing_pending: false,
            panel,
            campaigns: campaign_page::Page::new(lib, &cfg.profile, &maps),
            maps,
            saves: Slots::default(),
            save_press: None,
            sound: Settings::default(),
            sound_press: None,
            assist_press: None,
            setup_press: None,
            display_page: display_page::Page::default(),
            control_art: ShellAssets::load(lib),
            pending_action: None,
            pending_skirmish: None,
            error: None,
            update_notice: None,
            gallery: Gallery::new(lib, &cfg.profile),
            logic: Canvas {
                labels: Default::default(),
                w: LOGIC_W as usize,
                h: LOGIC_H as usize,
                pixels: vec![0; (LOGIC_W as usize) * (LOGIC_H as usize) * 4],
            },
            hover: (0, 0),
            press_row: None,
            press_rail: false,
            ui_origin: Instant::now(),
            capture_time: None,
            ui_bias_ms: 0,
            nav: NavAnim::idle(),
            cues: ShellCues::default(),
        }
    }

    pub(crate) fn player_name_area(&self) -> Option<dialogs::Rect> {
        let area = if self.page == "lan" {
            self.lan.area(&self.panel)
        } else if self.page == "maps" {
            self.maps.field_area()
        } else {
            self.panel.name.as_ref().map(|_| setup::NAME_RECT)
        };
        area.map(|(x, y, w, h)| {
            (
                x * PHYS_W / LOGIC_W,
                y * PHYS_H / LOGIC_H,
                w * PHYS_W / LOGIC_W,
                h * PHYS_H / LOGIC_H,
            )
        })
    }

    pub(crate) fn input_player_name(&mut self, text: &str) {
        if self.page == "lan" {
            if let Some(field) = self.lan.editor(&mut self.panel) {
                field.insert(text);
            }
        } else if self.page == "maps" {
            self.maps.input_text(text);
        } else if let Some(name) = &mut self.panel.name {
            name.insert(text);
        }
    }

    pub(crate) fn refresh_player_name(&mut self, lib: &Library) {
        self.panel.local_name = lib.local_player_name().to_owned();
    }

    fn commit_player_name(&mut self) {
        if let Some(name) = self.panel.name.take()
            && name.text() != self.panel.local_name
        {
            self.panel.local_name = name.text().to_owned();
            self.pending_action = Some(MenuAction::SavePlayerName(self.panel.local_name.clone()));
        }
    }

    pub(crate) fn take_action(&mut self) -> Option<MenuAction> {
        self.pending_action.take()
    }
    pub(crate) fn take_skirmish(&mut self) -> Option<Skirmish> {
        self.pending_skirmish.take()
    }
    pub(crate) fn load_slots(&mut self, rows: Result<Vec<SaveInfo>, String>) {
        self.error = None;
        let rows = rows.unwrap_or_else(|err| {
            self.error = Some(err);
            Vec::new()
        });
        self.saves.open(Storage::Load, rows, "", "");
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub(crate) fn offer_update(&mut self, version: &str) {
        self.update_notice.get_or_insert_with(|| {
            let title = self.lan.t("新版本可用", "Update available");
            let action = self.lan.t(
                "点击「下载新版」前往官网下载。",
                "Choose Get Update to visit the download page.",
            );
            format!("{title}  v{version}    {action}")
        });
    }

    pub(crate) fn website_error(&mut self) {
        self.show_error(
            self.lan
                .t(
                    "无法打开浏览器，请访问 rera21.org",
                    "Open rera21.org in your browser.",
                )
                .into(),
        );
    }

    pub(crate) fn show_error(&mut self, err: String) {
        self.error = Some(err);
    }
    pub(crate) fn sound_settings(&mut self, sound: Settings) {
        self.sound = sound;
    }
    fn request_load(&mut self) {
        if let Some(id) = self.saves.id() {
            self.pending_action = Some(MenuAction::Load(id.to_owned()));
        }
    }

    /// The visible shell page, including the original page during its exit slide.
    pub fn page(&self) -> &'static str {
        self.page
    }

    pub(crate) fn dropdown(&self) -> Option<impl Copy + Eq + use<>> {
        self.panel.open
    }

    /// True while a navigation slide (retract or expand) is still running.
    pub fn transitioning(&self) -> bool {
        self.nav.phase != NavPhase::Idle
    }

    pub(crate) fn begin_briefing(&mut self, lib: &Library, cfg: &Config) -> bool {
        if cfg.campaign && std::mem::take(&mut self.briefing_pending) {
            self.briefing = campaign_catalog::clip(lib, &cfg.map);
        }
        self.briefing.is_some()
    }

    pub(crate) fn in_briefing(&self) -> bool {
        self.briefing.is_some()
    }

    // Drain after both input and paint. A transition can start in either path.
    pub(crate) fn finish_event(&mut self, audio: &crate::audio::Audio) -> bool {
        let cues = std::mem::take(&mut self.cues);
        if cues.button {
            audio.general("guimainbuttonsound");
        }
        if let Some(key) = cues.emblem {
            audio.campaign_emblem(key);
        }
        if let Some(key) = cues.motion {
            audio.general(key);
        }
        self.take_load_ready(audio.emblem_playing())
    }

    fn take_load_ready(&mut self, emblem_playing: bool) -> bool {
        if !self.nav.load_ready {
            return false;
        }
        // Keep the rail folded until the selection voice finishes. A stalled
        // audio device must never prevent the briefing from starting.
        if self.briefing_pending
            && emblem_playing
            && self.ui_now_ms().saturating_sub(self.nav.phase_origin_ms) < 3000
        {
            return false;
        }
        self.nav.load_ready = false;
        self.nav.show_labels = true;
        true
    }

    /// Advance the independent UI animation clock without touching wall `Instant`.
    ///
    /// Tests call this to finish retract/expand before the next page click.
    #[cfg(test)]
    pub fn advance_ui_clock(&mut self, ms: u128) {
        self.ui_bias_ms = self.ui_bias_ms.saturating_add(ms);
        self.tick_nav();
    }

    #[cfg(test)]
    pub fn draw(&mut self, c: &mut Canvas, cfg: &Config, hover: (i32, i32)) {
        self.draw_with_display(c, cfg, hover, &DisplayState::default());
    }

    /// Paint the shell into the physical 1280×960 canvas. `hover` is physical pixels.
    pub(crate) fn draw_with_display(
        &mut self,
        c: &mut Canvas,
        cfg: &Config,
        hover: (i32, i32),
        display: &DisplayState,
    ) {
        self.tick_nav();
        let now = self.ui_now_ms();
        if let Some(clip) = self.briefing.as_mut() {
            c.clear([0, 0, 0, 255]);
            if !clip.draw(c, now, self.movie_zh) {
                self.briefing = None;
                self.nav.load_ready = true;
            }
            return;
        }
        // Full-screen presentation: clip or scrolling credits; skip lobby chrome.
        if self.gallery.playing() {
            for px in as_pixels_mut(&mut c.pixels) {
                px.copy_from_slice(&[0, 0, 0, 255]);
            }
            let _ = self.gallery.draw(c, self.ui_now_ms(), self.movie_zh);
            return;
        }

        let logic_hover = if self.transitioning() || self.nav.load_ready {
            (-1, -1)
        } else {
            to_logic(hover.0, hover.1)
        };
        self.hover = logic_hover;
        let pressed = self.press_row.is_some() && !self.transitioning();
        std::mem::swap(&mut self.logic.labels, &mut c.labels);
        self.logic.labels.clear();
        clear_logic(&mut self.logic);
        // The destination body is revealed with the controls. During the
        // retract the existing page remains visible behind the empty slots.
        let entering = self.nav.phase == NavPhase::In;
        let show_body = !entering;
        self.skin
            .base(&mut self.logic, if entering { "main" } else { self.page });

        if show_body {
            match self.page {
                // Gallery reuses the main-menu backdrop movie; clip/credits stop it first.
                "main" | "single" | "multiplayer" | "gallery" => {
                    let capture = cfg.offscreen && self.capture_time.is_some();
                    if self.nav.show_labels {
                        self.movie.draw(&mut self.logic, now, capture);
                    } else {
                        self.movie.draw_current(&mut self.logic);
                    }
                }
                "lan" => {
                    self.lan
                        .draw(&mut self.logic, &self.control_art, &self.panel, logic_hover)
                }
                "setup" => {
                    let players = self.setup_players();
                    if let Some(room) = &self.panel.room {
                        let hover = if self.panel.open.is_none() && self.panel.drag.is_none() {
                            logic_hover
                        } else {
                            (-1, -1)
                        };
                        self.lan.draw_room(&mut self.logic, room, hover, now);
                    }
                    self.panel.draw(&mut self.logic, cfg, players, logic_hover);
                }
                "campaign" => {
                    let now = self.ui_now_ms();
                    self.campaigns.draw(
                        &mut self.logic,
                        &self.maps,
                        logic_hover,
                        now,
                        cfg.difficulty,
                        self.control_art.grip.as_ref(),
                    );
                    if let Some(key) = self.campaigns.take_hover_sound(now) {
                        self.cues.emblem = Some(key);
                    }
                }
                "maps" => {
                    self.maps.draw(&mut self.logic, logic_hover, now);
                }
                _ => {}
            }
        }

        #[cfg(target_arch = "wasm32")]
        {
            self.browser_fullscreen_supported = display.browser_fullscreen().is_some();
        }
        let mut rows = self.rail_rows(cfg, &self.maps, display.applied().fullscreen);
        if self.page == "campaign" && self.campaigns.levels {
            rows[0].1 = self.maps.ui.text("選擇陣營", "Select Side");
        }
        let hint = if self.nav.show_labels {
            if self.page == "campaign"
                && let Some(text) = self.campaigns.hint(logic_hover, &self.maps)
            {
                text.to_owned()
            } else {
                self.lan
                    .hint(self.page, logic_hover, self.panel.room.as_ref())
                    .unwrap_or_else(|| {
                        hover_hint(self.page, logic_hover, cfg, &rows, &self.maps, &self.lan)
                    })
            }
        } else {
            String::new()
        };

        let rail_nav = self.rail_nav();
        self.skin.rail(
            &mut self.logic,
            self.page,
            match self.page {
                "main" => self.lan.t(page_title("main"), "Main Menu"),
                "single" => self.lan.t(page_title("single"), "Single Player"),
                "gallery" => self.lan.t(page_title("gallery"), "Movies & Credits"),
                "multiplayer" => self.lan.t("联机", "Multiplayer"),
                "lan" => self.lan.t("局域网联机", "LAN"),
                "setup" if self.panel.room.is_some() => self.lan.t("联机房间", "LAN Game"),
                "load" => {
                    self.maps
                        .control("gui:loadmissionmenu", page_title(self.page), "Load Mission")
                }
                "campaign" => self.maps.control("gui:campaignmenu", "戰役", "Campaign"),
                "options" => self.maps.control(
                    "gui:optionsmenu",
                    self.lan.t(page_title("options"), "Options"),
                    "Options",
                ),
                "setup" => self.maps.ui.text(page_title("setup"), "Skirmish"),
                "maps" => self.maps.ui.text(page_title("maps"), "Select Map"),
                "display" => self.maps.ui.text(page_title("display"), "Display"),
                _ => page_title(self.page),
            },
            &rows,
            logic_hover,
            pressed,
            self.error.as_deref().unwrap_or_else(|| {
                if self.page == "main" && hint.is_empty() {
                    self.update_notice.as_deref().unwrap_or_default()
                } else {
                    &hint
                }
            }),
            rail_nav,
        );

        let show_preview =
            page_has_preview(self.page) && (entering || rail_nav.preview_anim_frame.is_none());
        if show_preview {
            let browsing = self.page == "maps";
            if let Some(img) = self.maps.preview(browsing) {
                self.skin.preview(&mut self.logic, img);
            }
        }

        if self.page == "setup" && self.nav.show_labels && !self.transitioning() {
            // Mode from catalog commit (default 作戰); not the rail page title 遭遇戰模式.
            draw_nameplate(
                &mut self.logic,
                self.maps.selected_mode_label(),
                self.maps.display_label(false),
            );
        }

        if self.page == "options" && show_body {
            draw_options_body(
                &mut self.logic,
                cfg,
                self.sound,
                &self.control_art,
                &self.maps,
                &self.panel,
                logic_hover,
            );
        }
        if self.page == "display" && show_body {
            self.display_page
                .draw(&mut self.logic, display, logic_hover, self.maps.ui);
        }
        if self.page == "load" && show_body {
            self.saves.draw(
                &mut self.logic,
                SHELL_LIST,
                [self.control_art.up.as_ref(), self.control_art.down.as_ref()],
            );
        }

        // Gallery list: main backdrop + rail only (no left status / filename table).

        if self.page == "main" && rail_nav.show_title && !crate::BUILD_LABEL.is_empty() {
            Skin::build_label(&mut self.logic);
        }
        present_logic(&self.logic, c);
        std::mem::swap(&mut self.logic.labels, &mut c.labels);
    }

    #[cfg(test)]
    pub fn pointer(
        &mut self,
        action: &str,
        x: i32,
        y: i32,
        cfg: &mut Config,
        lib: &Library,
    ) -> bool {
        self.pointer_with_display(action, x, y, cfg, lib, &mut DisplayState::default())
    }

    /// Pointer in physical 1280×960 pixels. Returns `true` when the match should start.
    /// `lib` is borrowed only for gallery clip open / availability refresh.
    pub(crate) fn pointer_with_display(
        &mut self,
        action: &str,
        x: i32,
        y: i32,
        cfg: &mut Config,
        lib: &Library,
        display: &mut DisplayState,
    ) -> bool {
        self.tick_nav();
        if self.briefing.is_some() {
            if matches!(action, "down" | "right") {
                self.briefing = None;
                return true;
            }
            return false;
        }
        if self.gallery.playing() {
            // Any click aborts the one-shot clip and returns to the gallery list.
            if action == "up" || action == "down" || action == "right" {
                self.gallery.abort();
                self.press_row = None;
                self.press_rail = false;
            }
            return false;
        }

        let (lx, ly) = to_logic(x, y);
        self.hover = (lx, ly);

        if self.transitioning() || self.nav.load_ready {
            // Clicks restore only after the new page has finished expanding.
            // ExitOut / load_ready also block repeat start until the shell consumes.
            if action == "up" || action == "right" {
                self.press_row = None;
                self.press_rail = false;
            }
            return false;
        }

        if self.page == "lan" {
            self.lan_pointer(action, (lx, ly), cfg);
        } else if self.page == "setup"
            && self.panel.room.is_some()
            && self.panel.open.is_none()
            && self.panel.drag.is_none()
            && self.lan.copy_pointer(action, (lx, ly), self.ui_now_ms())
        {
            // Copying must never start a seat edit or reset guest readiness.
            if action == "down" {
                self.cues.button = true;
            }
            return false;
        }
        if self.page == "campaign" {
            let now = self.ui_now_ms();
            let pick = self
                .campaigns
                .pointer(action, (lx, ly), &mut cfg.difficulty, now);
            if action == "down" && self.campaigns.emblem_click_sound() {
                self.cues.button = true;
            }
            if let Some(index) = pick {
                self.maps.select_index(index);
                self.press_rail = false;
                self.press_row = None;
                if !self.maps.commit(cfg) {
                    return false;
                }
                self.cues.emblem = self.campaigns.take_selection_sound();
                return self.try_start(cfg, true);
            }
        }
        if self.page == "display" {
            self.display_page.pointer(action, (lx, ly), display);
        }
        if self.page == "options" {
            if action == "down" {
                self.assist_press = Assist::hit((lx, ly));
                self.sound_press = SHELL_BARS
                    .iter()
                    .find(|(_, rect)| dialogs::contains((lx, ly), *rect))
                    .map(|(c, _)| *c);
                if self.sound_press.is_some() || self.assist_press.is_some() {
                    self.press_rail = false;
                    self.press_row = None;
                }
            }
            if let Some(pressed) = self.assist_press {
                if action == "up" && Some(pressed) == Assist::hit((lx, ly)) {
                    pressed.toggle(cfg);
                    self.pending_action = Some(MenuAction::SaveAssists);
                }
                if matches!(action, "up" | "right") {
                    self.assist_press = None;
                }
                return false;
            }
            if let Some(channel) = self.sound_press {
                if matches!(action, "move" | "down" | "up")
                    && let Some((_, bar)) = SHELL_BARS.into_iter().find(|(c, _)| *c == channel)
                    && channel.update(&mut self.sound, lx, bar)
                {
                    self.pending_action = Some(MenuAction::Preview(self.sound));
                }
                if action == "right" || action == "up" {
                    self.sound_press = None;
                }
                return false;
            }
        }
        if self.page == "load" {
            if matches!(action, "move" | "up")
                && let Some(dialogs::Pick::Thumb(anchor)) = self.save_press
            {
                self.saves.drag(anchor, ly, SHELL_LIST);
                if action == "up" {
                    self.save_press = None;
                }
                return false;
            }
            let target = self
                .saves
                .list
                .hit((lx, ly), self.saves.count(), SHELL_LIST);
            match action {
                "down" => self.save_press = target,
                "up" => {
                    if let Some(pick) = self.save_press.take()
                        && target == Some(pick)
                    {
                        self.error = None;
                        if self.saves.pick(
                            pick,
                            SHELL_LIST,
                            Some(self.capture_time.unwrap_or_else(Instant::now)),
                        ) {
                            self.request_load();
                        }
                    }
                }
                "right" => self.save_press = None,
                _ => {}
            }
        }

        match action {
            "move" => {
                if self.page == "maps" {
                    self.maps.list.motion((lx, ly));
                }
                if self.page == "setup" && !self.press_rail && !in_rail(lx, ly) {
                    let players = self.setup_players();
                    let _ = self.panel.pointer("move", lx, ly, cfg, players);
                }
                false
            }
            "down" => {
                if self.page != "lan" && !dialogs::contains((lx, ly), setup::NAME_RECT) {
                    self.commit_player_name();
                }
                if in_rail(lx, ly) {
                    self.press_rail = true;
                    // A newly available action cannot inherit a press on an empty row.
                    self.press_row = rail_row_at(lx, ly).filter(|&row| self.row_enabled(row, cfg));
                    self.cues.button = self.press_row.is_some();
                    self.panel.close();
                } else {
                    self.press_rail = false;
                    self.press_row = None;
                    if self.page == "setup" {
                        let players = self.setup_players();
                        self.setup_press = Some((cfg.setup.clone(), cfg.speed));
                        let _ = self.panel.pointer("down", lx, ly, cfg, players);
                    } else if self.page == "maps" {
                        self.maps.press((lx, ly), self.ui_now_ms());
                    }
                }
                false
            }
            "up" => {
                let mut start = false;
                if self.press_rail {
                    if let (Some(down_row), Some(up_row)) = (self.press_row, rail_row_at(lx, ly))
                        && down_row == up_row
                    {
                        start = self.activate_row(down_row, cfg, lib, display);
                    }
                } else if self.page == "setup" {
                    let players = self.setup_players();
                    let _ = self.panel.pointer("up", lx, ly, cfg, players);
                    // Save a completed edit once, even after a long slider drag.
                    if let Some((setup, speed)) = self.setup_press.take()
                        && (setup != cfg.setup || speed != cfg.speed)
                    {
                        if self.panel.room.is_some() {
                            self.configure_room(cfg);
                        } else {
                            self.remember_skirmish(cfg);
                        }
                    }
                } else if self.page == "maps" {
                    self.maps.list.release((lx, ly));
                }
                self.press_row = None;
                self.press_rail = false;
                start
            }
            "right" => {
                self.maps.list.cancel();
                self.setup_press = None;
                self.press_row = None;
                self.press_rail = false;
                self.panel.name = None;
                if self.page == "setup" && !in_rail(lx, ly) {
                    let players = self.setup_players();
                    let _ = self.panel.pointer("right", lx, ly, cfg, players);
                }
                false
            }
            _ => false,
        }
    }

    #[cfg(test)]
    pub fn key(&mut self, key: &str, cfg: &mut Config) -> bool {
        self.key_with_display(key, cfg, &mut DisplayState::default())
    }

    pub(crate) fn map_wheel(&mut self, lines: f32) -> bool {
        if self.page == "setup" && !self.transitioning() && !self.nav.load_ready {
            return self.panel.wheel(lines, self.setup_players());
        }
        if self.page == "lan" && !self.transitioning() {
            self.lan.scroll(lines);
            return true;
        }
        if self.page != "maps" {
            return false;
        }
        if !self.transitioning() && !self.nav.load_ready {
            if self.maps.manager.open {
                self.maps.manager.scroll(-lines.signum() as isize);
            } else if !self.maps.is_random() {
                self.maps.list.wheel(lines);
            }
        }
        true
    }

    /// Keyboard (`Escape` / `Enter` / arrows…). Returns `true` when the match should start.
    pub(crate) fn key_with_display(
        &mut self,
        key: &str,
        cfg: &mut Config,
        display: &mut DisplayState,
    ) -> bool {
        self.tick_nav();
        if self.briefing.is_some() {
            if matches!(key, "Escape" | "Enter" | "NumpadEnter" | " " | "Space") {
                self.briefing = None;
                return true;
            }
            return false;
        }
        if self.gallery.playing() {
            // Space pauses credits; Escape / Enter abort without leaving the gallery page.
            if key == " " || key == "Space" {
                self.gallery.toggle_pause(self.ui_now_ms());
            } else if key == "Escape" || key == "Enter" || key == "NumpadEnter" {
                self.gallery.abort();
            }
            return false;
        }
        if self.transitioning() || self.nav.load_ready {
            return false;
        }
        if self.page == "lan" {
            self.lan_key(key, cfg);
            return false;
        }
        if self.page == "maps" && self.maps.field_key(key) {
            return false;
        }
        if self.page == "display" {
            match key {
                "Escape" => self.finish_display(display, false),
                "Enter" | "NumpadEnter" => self.finish_display(display, true),
                _ => self.display_page.key(key, display),
            }
            return false;
        }
        if key == "Escape" && self.panel.open.take().is_some() {
            return false;
        }
        if let Some(name) = &mut self.panel.name {
            match key {
                "Enter" | "NumpadEnter" | "Tab" => self.commit_player_name(),
                "Escape" => self.panel.name = None,
                _ => {
                    name.key(key);
                }
            }
            return false;
        }
        if self.page == "setup" && self.panel.roster_key(key, self.setup_players()) {
            return false;
        }
        if self.page == "campaign" && matches!(key, "ArrowLeft" | "ArrowRight") {
            self.campaigns
                .adjust(&mut cfg.difficulty, key == "ArrowRight");
            return false;
        }
        if self.page == "load" && !matches!(key, "Escape" | "Enter" | "NumpadEnter") {
            self.saves.key(key, SHELL_LIST);
            return false;
        }
        match key {
            "Escape" => {
                self.panel.close();
                self.navigate_back(cfg);
                false
            }
            "Enter" | "NumpadEnter" => self.confirm_page(cfg),
            "ArrowUp" => {
                if self.page == "maps" {
                    self.maps.list.key(-1);
                } else if self.page == "options" {
                    cfg.speed = cfg.speed.saturating_add(1).min(MAX_SPEED);
                }
                false
            }
            "ArrowDown" => {
                if self.page == "maps" {
                    self.maps.list.key(1);
                } else if self.page == "options" {
                    cfg.speed = cfg.speed.saturating_sub(1);
                }
                false
            }
            _ => false,
        }
    }

    fn finish_display(&mut self, display: &mut DisplayState, apply: bool) {
        if apply {
            display.apply();
        } else {
            display.cancel();
        }
        self.set_page("options");
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn browser_fullscreen_rect(&self) -> Option<dialogs::Rect> {
        if self.page != "main"
            || self.quit
            || self.briefing.is_some()
            || self.gallery.playing()
            || self.transitioning()
            || self.nav.load_ready
            || !self.nav.show_labels
        {
            return None;
        }
        #[cfg(target_arch = "wasm32")]
        if !self.browser_fullscreen_supported {
            return None;
        }
        Some(logic_screen_rect((
            RAIL_X0,
            RAIL_Y0 + MAIN_FULLSCREEN as i32 * RAIL_ROW_H,
            RAIL_X1 - RAIL_X0 + 1,
            RAIL_ROW_H,
        )))
    }

    fn row_enabled(&self, row: usize, cfg: &Config) -> bool {
        self.rail_rows(cfg, &self.maps, false)
            .into_iter()
            .any(|(r, _, enabled)| r == row && enabled)
    }

    fn activate_row(
        &mut self,
        row: usize,
        cfg: &mut Config,
        lib: &Library,
        display: &mut DisplayState,
    ) -> bool {
        if !self.row_enabled(row, cfg) {
            return false;
        }
        match self.page {
            "main" => match row {
                0 => {
                    self.set_page("single");
                    false
                }
                #[cfg(not(target_arch = "wasm32"))]
                1 => {
                    self.set_page("multiplayer");
                    false
                }
                MAIN_OPTIONS => {
                    self.set_page("options");
                    false
                }
                MAIN_GAME_DATA => {
                    self.pending_action = Some(MenuAction::GameData);
                    false
                }
                MAIN_WEBSITE | MAIN_UPDATE => {
                    let destination = if row == MAIN_UPDATE {
                        crate::website::Page::Downloads
                    } else {
                        crate::website::Page::Home
                    };
                    self.pending_action = Some(MenuAction::Visit(destination));
                    false
                }
                MAIN_MODS => {
                    self.pending_action = Some(MenuAction::Mods);
                    false
                }
                #[cfg(not(any(target_arch = "wasm32", target_os = "ios", target_os = "android")))]
                MAIN_FULLSCREEN => {
                    display.shortcut();
                    false
                }
                8 => {
                    self.quit = true;
                    self.movie.stop();
                    self.gallery.abort();
                    false
                }
                _ => false,
            },
            "single" => match row {
                0 => {
                    self.maps.open(cfg, true);
                    self.set_page("campaign");
                    false
                }
                1 => {
                    self.set_page("load");
                    false
                }
                2 => {
                    // Skirmish lobby always reads the skirmish committed pick.
                    self.enter_setup(cfg);
                    false
                }
                3 => {
                    self.gallery.refresh(lib);
                    self.set_page("gallery");
                    false
                }
                8 => {
                    self.maps.leave_campaign_browse();
                    self.set_page("main");
                    false
                }
                _ => false,
            },
            "load" => {
                if row == 0 {
                    self.request_load();
                } else if row == 8 {
                    self.set_page("single");
                }
                false
            }
            "multiplayer" | "lan" => {
                self.lan_row(row, cfg);
                false
            }
            "setup" => match row {
                1 => self.confirm_page(cfg),
                2 => {
                    self.panel.close();
                    self.maps.open(cfg, false);
                    self.set_page("maps");
                    false
                }
                3 => {
                    self.lan_action(crate::lan::Action::Coop);
                    false
                }
                8 => {
                    self.navigate_back(cfg);
                    false
                }
                _ => false,
            },
            "maps" => match row {
                0 if self.maps.manager.open => {
                    self.maps.manager.select();
                    false
                }
                2 => {
                    self.maps.list.cancel();
                    self.maps.manager.show();
                    false
                }
                3 | 4 => {
                    self.maps
                        .manager
                        .save(lib, &self.maps.candidate_name, row == 4);
                    false
                }
                8 if self.maps.manager.open => {
                    self.maps.manager.close();
                    false
                }
                0 => {
                    self.confirm_map(cfg);
                    false
                }
                1 => {
                    self.maps
                        .random_action(rera21_match::battle::fresh_skirmish_seed);
                    false
                }
                8 => {
                    self.set_page("setup");
                    false
                }
                _ => false,
            },
            "campaign" => {
                match row {
                    0 => self.campaigns.switch(!self.campaigns.levels),
                    8 => self.navigate_back(cfg),
                    _ => {}
                }
                false
            }
            "options" => match row {
                0 => {
                    cfg.speed = cfg.speed.saturating_sub(1);
                    false
                }
                1 => {
                    if cfg.speed < MAX_SPEED {
                        cfg.speed += 1;
                    }
                    false
                }
                2 => {
                    self.display_page = display_page::Page::default();
                    self.set_page("display");
                    false
                }
                8 => {
                    self.set_page("main");
                    false
                }
                _ => false,
            },
            "display" => {
                match row {
                    0 => self.finish_display(display, true),
                    1 => self.display_page.reset_zoom(display),
                    8 => self.finish_display(display, false),
                    _ => {}
                }
                false
            }
            "gallery" => match row {
                0..=2 => {
                    // Feature clip / credits must not share a decoder with the backdrop.
                    self.movie.stop();
                    let _ = self.gallery.activate(lib, row, self.ui_now_ms());
                    false
                }
                8 => {
                    self.navigate_back(cfg);
                    false
                }
                _ => false,
            },
            _ => false,
        }
    }

    pub(crate) fn resume_skirmish(&mut self, cfg: &mut Config) {
        self.prepare_setup(cfg);
        self.nav = NavAnim::idle();
        self.apply_page("setup");
    }

    fn enter_setup(&mut self, cfg: &mut Config) {
        self.prepare_setup(cfg);
        self.set_page("setup");
    }

    fn prepare_setup(&mut self, cfg: &mut Config) {
        self.maps.leave_campaign_browse();
        if cfg.setup.skirmish_map.is_some() {
            maps::normalize_setup(cfg, self.maps.players(false));
            cfg.map = self.maps.name(false).to_owned();
            cfg.campaign = false;
        }
        self.panel.prepare(cfg, self.maps.committed_dialog());
    }

    fn confirm_map(&mut self, cfg: &mut Config) {
        if self.panel.room.is_some() {
            self.confirm_room_map(cfg);
            return;
        }
        let committed = self.maps.commit(cfg);
        self.enter_setup(cfg);
        if committed {
            self.remember_skirmish(cfg);
        }
    }

    fn remember_skirmish(&mut self, cfg: &mut Config) {
        let scope = cfg.lobby_scope();
        if scope == LobbyScope::Disabled || self.maps.name(false).is_empty() {
            return;
        }
        let map = self.maps.skirmish_map();
        if scope == LobbyScope::Session {
            cfg.setup.skirmish_map = Some(map);
            return;
        }
        cfg.setup.skirmish_map = Some(map.clone());
        self.pending_skirmish = Some(Skirmish {
            map,
            rows: cfg.setup.rows.clone(),
            credits: cfg.setup.credits,
            unit_count: cfg.setup.unit_count,
            flags: cfg.setup.flags,
            speed: cfg.speed,
        });
    }

    fn confirm_page(&mut self, cfg: &mut Config) -> bool {
        match self.page {
            "load" => {
                self.request_load();
                false
            }
            "multiplayer" => {
                self.lan_row(0, cfg);
                false
            }
            "setup" if self.panel.room.is_some() => {
                if self.panel.open.take().is_none()
                    && self.setup_press.is_none()
                    && self.row_enabled(1, cfg)
                {
                    self.confirm_room();
                }
                false
            }
            "setup" => self.try_start(cfg, false),
            "maps" => {
                if self.row_enabled(0, cfg) {
                    self.confirm_map(cfg);
                }
                false
            }
            "campaign" => {
                self.campaigns.switch(true);
                false
            }
            "main" => {
                self.set_page("single");
                false
            }
            "single" => {
                self.enter_setup(cfg);
                false
            }
            "options" | "gallery" => {
                self.navigate_back(cfg);
                false
            }
            _ => false,
        }
    }

    fn navigate_back(&mut self, cfg: &mut Config) {
        match self.page {
            "single" | "options" | "multiplayer" => self.set_page("main"),
            "setup" if self.panel.room.is_some() => self.leave_room(cfg),
            "setup" => {
                self.panel.close();
                self.set_page("single");
            }
            "load" | "gallery" => self.set_page("single"),
            "maps" => self.set_page("setup"),
            "campaign" if self.campaigns.levels => self.campaigns.switch(false),
            "campaign" => {
                self.maps.leave_campaign_browse();
                self.set_page("single");
            }
            _ => {}
        }
    }

    fn set_page(&mut self, page: &'static str) {
        if page == self.page && self.nav.pending.is_none() {
            return;
        }
        if self.transitioning() || self.nav.load_ready {
            return;
        }
        self.error = None;
        self.maps.list.cancel();
        self.sound_press = None;
        self.assist_press = None;
        self.save_press = None;
        self.pending_action = match page {
            "single" => Some(MenuAction::List),
            "display" => None,
            "options" if self.page == "display" => None,
            "options" => Some(MenuAction::Sound),
            _ if self.page == "options" => Some(MenuAction::Persist),
            _ => None,
        };
        // Missing slide sheets → instant swap (safe fallback, non-blocking).
        if !self.skin.can_nav_anim() {
            self.apply_page(page);
            return;
        }
        self.begin_nav_out(Some(page));
    }

    fn begin_nav_out(&mut self, pending: Option<&'static str>) {
        self.campaigns.cancel_hover();
        self.cues.motion = Some("guimoveoutsound");
        let out_preview = page_has_preview(self.page);
        let close_preview = out_preview && !pending.is_some_and(page_has_preview);
        self.nav = NavAnim {
            phase: if pending.is_some() {
                NavPhase::Out
            } else {
                NavPhase::ExitOut
            },
            pending,
            phase_origin_ms: self.ui_now_ms(),
            show_labels: false,
            out_preview,
            preview_busy: close_preview && self.skin.can_preview_anim(),
            ..NavAnim::idle()
        };
        self.press_row = None;
        self.press_rail = false;
        self.panel.close();
    }

    /// Start on the first presented frame, after loading the shell or changing its page.
    pub(crate) fn begin_nav_in(&mut self) {
        if !self.skin.can_nav_anim() {
            return;
        }
        let out_preview = self.nav.phase == NavPhase::Out && self.nav.out_preview;
        let in_preview = page_has_preview(self.page);
        self.nav = NavAnim {
            phase: NavPhase::In,
            phase_origin_ms: self.ui_now_ms(),
            show_labels: false,
            out_preview,
            preview_busy: !out_preview && in_preview && self.skin.can_preview_anim(),
            ..NavAnim::idle()
        };
        self.cues.motion = Some("guimoveinsound");
    }

    fn apply_page(&mut self, page: &'static str) {
        let movie_page = |p: &str| matches!(p, "main" | "single" | "multiplayer" | "gallery");
        let was_movie = movie_page(self.page);
        let now_movie = movie_page(page);
        if was_movie && !now_movie {
            self.movie.stop();
        }
        if self.page == "gallery" && page != "gallery" {
            self.gallery.abort();
        }
        self.campaigns.switch(false);
        self.lan.cancel_press();
        self.page = page;
        self.press_row = None;
        self.press_rail = false;
    }

    fn try_start(&mut self, cfg: &mut Config, campaign: bool) -> bool {
        // Campaign starts from the browsing candidate; skirmish from committed.
        // Directories stay separate so a prior campaign pick cannot leak into
        // the skirmish lobby after returning to the main menu.
        if self.transitioning() || self.nav.load_ready {
            return false;
        }
        let name = if campaign {
            self.maps.name(true)
        } else {
            self.maps.name(false)
        };
        if name.is_empty() {
            return false;
        }
        cfg.map = name.to_string();
        cfg.campaign = campaign;
        self.briefing_pending = campaign;
        sync_faction_from_setup(cfg);
        if !campaign {
            self.remember_skirmish(cfg);
        }
        self.movie.stop();
        // Missing slide sheets → safe direct entry (same fallback as page changes).
        if !self.skin.can_nav_anim() {
            return true;
        }
        self.begin_nav_out(None);
        false
    }

    pub(crate) fn cancel_press(&mut self) {
        self.lan.cancel_press();
        self.setup_press = None;
        self.display_page.cancel_press();
        self.maps.list.cancel();
        self.assist_press = None;
        self.campaigns.cancel_press();
        self.campaigns.cancel_hover();
        self.save_press = None;
        self.sound_press = None;
        self.press_row = None;
        self.press_rail = false;
        self.panel.drag = None;
    }

    /// Navigation, credits and both video players use visible menu time.
    pub(crate) fn resume_after_hide(&mut self, hidden_at: Instant, now: Instant) {
        if self.capture_time.is_none() {
            self.ui_origin += now.saturating_duration_since(hidden_at.max(self.ui_origin));
        }
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn set_capture_time(&mut self, now: Instant) {
        if self.capture_time.replace(now).is_none() {
            self.ui_origin = now;
        }
    }

    fn ui_now_ms(&self) -> u128 {
        self.capture_time
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(self.ui_origin)
            .as_millis()
            .saturating_add(self.ui_bias_ms)
    }

    fn tick_nav(&mut self) {
        if self.nav.phase == NavPhase::Idle {
            return;
        }
        let ticks = ui_ticks(self.ui_now_ms().saturating_sub(self.nav.phase_origin_ms));
        if ticks < NAV_TICKS {
            return;
        }
        match self.nav.phase {
            NavPhase::Out => {
                let pending = self.nav.pending.take().unwrap_or(self.page);
                self.apply_page(pending);
                self.begin_nav_in();
            }
            NavPhase::ExitOut => {
                self.nav.phase = NavPhase::Idle;
                self.nav.phase_origin_ms = self.ui_now_ms();
                self.nav.preview_busy = false;
                self.nav.load_ready = true;
            }
            NavPhase::In => {
                self.nav.phase = NavPhase::Idle;
                self.nav.show_labels = true;
                self.nav.preview_busy = false;
                self.nav.pending = None;
            }
            NavPhase::Idle => {}
        }
    }

    fn rail_nav(&self) -> RailNav {
        let preview_open = page_has_preview(self.page);
        let elapsed_ms = self.ui_now_ms();
        if self.nav.phase == NavPhase::Idle && !self.nav.load_ready {
            return RailNav {
                elapsed_ms,
                lan_room: self.panel.room.is_some(),
                show_labels: self.nav.show_labels,
                show_title: self.nav.show_labels,
                sdtp_open: preview_open,
                ..RailNav::default()
            };
        }
        let ticks = if self.nav.load_ready {
            NAV_TICKS
        } else {
            ui_ticks(elapsed_ms.saturating_sub(self.nav.phase_origin_ms))
        };
        let leaving = self.nav.phase != NavPhase::In;
        let mut nav = RailNav {
            elapsed_ms,
            slide: Some(Slide { ticks, leaving }),
            show_labels: false,
            show_title: leaving && !self.nav.preview_busy,
            sdtp_open: preview_open,
            ..RailNav::default()
        };
        if self.page == "setup" && self.skin.can_mp_anim() {
            nav.mp_frame = Some(mp_frame(ticks, leaving));
        }

        if self.nav.preview_busy {
            let closing = leaving && self.nav.out_preview;
            // The shutter follows the row stagger, after the nameplate.
            let shutter = ticks.saturating_sub(BTN_ROWS as u32 + 1);
            nav.preview_anim_frame = Some(preview_frame(shutter, closing));
            // Hold prior sdtp frame until the sdwrntmp sheet finishes.
            nav.sdtp_open = self.nav.out_preview;
        }
        nav
    }
}

fn page_has_preview(page: &str) -> bool {
    page == "setup" || page == "maps"
}

fn ui_ticks(elapsed_ms: u128) -> u32 {
    (elapsed_ms.saturating_mul(UI_FPS) / 1000) as u32
}

#[derive(Clone, Copy, Debug)]
struct Slide {
    ticks: u32,
    leaving: bool,
}

impl Slide {
    const CLOSED: Self = Self {
        ticks: NAV_TICKS,
        leaving: true,
    };
}

/// Occupied retract 5→10 / expand 10→5; empty retract 11→16 / expand 16→11.
fn slot_frame(ticks: u32, delay: u32, leaving: bool, occupied: bool) -> usize {
    let open = usize::from(occupied);
    let closed = if occupied { 10 } else { 16 };
    if ticks < delay {
        return if leaving { open } else { closed };
    }
    let step = ticks - delay;
    if step >= SLIDE_FRAMES {
        return if leaving { closed } else { open };
    }
    if leaving {
        if occupied {
            5 + step as usize
        } else {
            11 + step as usize
        }
    } else if occupied {
        10 - step as usize
    } else {
        16 - step as usize
    }
}

/// sdmpbtn: retract 1→6, expand reverse 6→1 (idle rests on frame 0).
fn mp_frame(ticks: u32, leaving: bool) -> usize {
    if ticks >= SLIDE_FRAMES {
        return if leaving { 6 } else { 0 };
    }
    if leaving {
        1 + ticks as usize
    } else {
        6 - ticks as usize
    }
}

/// Preview chrome: close 0→5, open 5→0.
fn preview_frame(ticks: u32, closing: bool) -> usize {
    let step = ticks.min(SLIDE_FRAMES - 1) as usize;
    if closing { step } else { 5 - step }
}

fn page_title(page: &str) -> &'static str {
    match page {
        "main" => "主選單",
        "single" => "單人遊戲",
        "setup" => "遭遇戰模式",
        "maps" => "自訂戰役",
        "campaign" => "新戰役",
        "options" => "選項",
        "display" => "顯示設定",
        "load" => "載入任務",
        "gallery" => "動畫及製作人員",
        _ => "",
    }
}

impl Menu {
    // Only the catalog lends text to the returned rows. Keep that borrow separate
    // so painting the rail can still mutate the skin and canvas.
    fn rail_rows<'a>(
        &self,
        cfg: &Config,
        maps: &'a Catalog,
        fullscreen: bool,
    ) -> Vec<(usize, &'a str, bool)> {
        let page = self.page;
        let lan = &self.lan;
        if page == "setup"
            && let Some(room) = &self.panel.room
        {
            return lan.room_rows(room);
        }
        match page {
            "main" => {
                let mut rows = vec![
                    (0, lan.t(page_title("single"), "Single Player"), true),
                    #[cfg(not(target_arch = "wasm32"))]
                    (1, lan.t("联机", "Multiplayer"), true),
                    (MAIN_OPTIONS, lan.t(page_title("options"), "Options"), true),
                    (MAIN_GAME_DATA, lan.t("遊戲資源", "Game Resources"), true),
                    (MAIN_MODS, lan.t("MOD 管理", "Mod Manager"), true),
                    (MAIN_WEBSITE, lan.t("访问官网", "Visit Website"), true),
                ];
                if self.update_notice.is_some() {
                    rows.push((MAIN_UPDATE, lan.t("下载新版", "Get Update"), true));
                }
                #[cfg(target_arch = "wasm32")]
                let can_toggle = self.browser_fullscreen_supported;
                #[cfg(not(target_arch = "wasm32"))]
                let can_toggle = !cfg!(any(target_os = "ios", target_os = "android"));
                if can_toggle {
                    let label = if fullscreen {
                        lan.t("退出全屏", "Exit Fullscreen")
                    } else {
                        lan.t("全屏", "Fullscreen")
                    };
                    rows.push((MAIN_FULLSCREEN, label, true));
                }
                rows.push((8, lan.t("退出遊戲", "Exit Game"), true));
                rows
            }
            "single" => vec![
                (0, lan.t("新戰役", "New Campaign"), true),
                (
                    1,
                    maps.control(
                        "gui:loadsavedgame",
                        lan.t("載入儲存遊戲", "Load Saved Game"),
                        "Load Saved Game",
                    ),
                    self.saves.can_run(),
                ),
                (2, lan.t("遭遇戰", "Skirmish"), true),
                (3, lan.t(page_title("gallery"), "Movies & Credits"), true),
                (8, lan.t(page_title("main"), "Main Menu"), true),
            ],
            "multiplayer" | "lan" => lan.rows(page, !maps.name(false).is_empty()),
            "setup" => vec![
                (1, maps.ui.text("開始遊戲", "Start Game"), true),
                (2, maps.ui.text("自訂戰役", "Select Map"), true),
                (8, maps.ui.text("上一頁", "Back"), true),
            ],
            "maps" if maps.manager.open => vec![
                (
                    0,
                    if maps.manager.installed() {
                        maps.ui.text("選取地圖", "Select Map")
                    } else {
                        maps.ui.text("匯入並選取", "Import & Select")
                    },
                    maps.manager.can_select(),
                ),
                (8, maps.ui.text("返回", "Back"), true),
            ],
            "maps" => {
                let idle = !maps.manager.busy() && maps.field_area().is_none();
                let random = if maps.is_random() {
                    maps.ui.text("更換種子", "New Seed")
                } else {
                    maps.ui.text("隨機地圖", "Random Map")
                };
                let mut actions = vec![
                    (
                        0,
                        maps.ui.text("使用地圖", "Use Map"),
                        idle && !maps.name(true).is_empty(),
                    ),
                    (1, random, idle),
                    (2, maps.ui.text("地圖管理", "Manage Maps"), idle),
                ];
                if maps.is_random() {
                    actions.extend([
                        (3, maps.ui.text("存入地圖庫", "Save Map"), idle),
                        (4, maps.ui.text("匯出地圖", "Export Map"), idle),
                    ]);
                }
                actions.push((8, maps.ui.text("取消", "Cancel"), true));
                actions
            }
            "campaign" => vec![
                (0, maps.ui.text("選關", "Missions"), true),
                (8, maps.control("gui:back", "上一頁", "Back"), true),
            ],
            "load" => vec![
                (
                    0,
                    maps.control("gui:load", "載入", "Load"),
                    self.saves.can_run(),
                ),
                (8, maps.control("gui:back", "上一頁", "Back"), true),
            ],
            "options" => vec![
                (0, maps.ui.text("減慢速度", "Slower"), cfg.speed > 0),
                (1, maps.ui.text("加快速度", "Faster"), cfg.speed < MAX_SPEED),
                (2, maps.ui.text("顯示設定", "Display"), true),
                (8, lan.t(page_title("main"), "Main Menu"), true),
            ],
            "display" => vec![
                (0, maps.ui.text("套用", "Apply"), true),
                (1, maps.ui.text("重設縮放", "Reset Zoom"), true),
                (8, maps.ui.text("取消", "Cancel"), true),
            ],
            "gallery" => self.gallery.rail_rows(|zh, en| lan.t(zh, en)),
            _ => Vec::new(),
        }
    }
}

fn hover_hint(
    page: &str,
    hover: (i32, i32),
    cfg: &Config,
    rows: &[(usize, &str, bool)],
    maps: &Catalog,
    lan: &lan::Lobby,
) -> String {
    let Some(row) = rail_row_at(hover.0, hover.1) else {
        return if page == "options" {
            if let Some((ch, _)) = SHELL_BARS
                .into_iter()
                .find(|(_, rect)| dialogs::contains(hover, *rect))
            {
                match ch {
                    Channel::Music => maps.control(
                        "stt:mainoptslidermusic",
                        "調整音樂音量大小。",
                        "Adjust the music volume.",
                    ),
                    Channel::Effects => maps.control(
                        "stt:mainoptslidersound",
                        "調整音效音量大小。",
                        "Adjust the effects volume.",
                    ),
                    Channel::Voice => maps.control(
                        "stt:mainoptslidervoice",
                        "調整語音音量大小。",
                        "Adjust the voice volume.",
                    ),
                }
                .into()
            } else {
                format!(
                    "{}{}",
                    maps.ui.text("遊戲速度：", "Game Speed: "),
                    maps.ui.speed_label(cfg.speed)
                )
            }
        } else if page == "display" {
            display_page::hint(hover, maps.ui).into()
        } else if page == "load" && dialogs::contains(hover, SHELL_LIST) {
            maps.control("stt:loadlist", "列出可供載入的遊戲。", "List saved games.")
                .into()
        } else if page == "gallery" {
            lan.t(
                "選擇動畫或製作人員名單，或返回單人遊戲",
                "Choose a movie or credits, or return to Single Player.",
            )
            .into()
        } else {
            String::new()
        };
    };
    let Some((_, label, enabled)) = rows.iter().find(|(r, _, _)| *r == row) else {
        return String::new();
    };
    if !enabled {
        return if page == "single" || page == "load" {
            lan.t("尚無儲存遊戲", "No saved games.").into()
        } else if page == "gallery" {
            format!("{label}{}", lan.t("（缺少資源）", " (missing files)"))
        } else {
            format!("{label}{}", maps.ui.text("（暫不支援）", " (unavailable)"))
        };
    }
    match (page, row) {
        ("main", 0) => lan.t("進入單人遊戲選單", "Open Single Player.").into(),
        ("main", MAIN_OPTIONS) => lan
            .t(
                "調整顯示、遊戲速度、音量與遭遇戰輔助",
                "Adjust display, game speed, sound and skirmish assists.",
            )
            .into(),
        ("main", MAIN_GAME_DATA) => lan
            .t(
                "選擇、匯入及管理本機遊戲資源",
                "Select, import and manage local game resources.",
            )
            .into(),
        ("main", MAIN_MODS) => lan
            .t("匯入、切換或停用 MOD", "Import, switch or disable mods.")
            .into(),
        ("main", MAIN_WEBSITE) => lan
            .t(
                "在浏览器中访问 rera21.org",
                "Visit rera21.org in your browser.",
            )
            .into(),
        ("main", MAIN_UPDATE) => String::new(),
        ("main", MAIN_FULLSCREEN) => lan
            .t(
                "切換全屏與視窗模式（F11 或 Alt+Enter）",
                "Toggle fullscreen (F11 or Alt+Enter).",
            )
            .into(),
        ("main", 8) => lan.t("結束並關閉遊戲", "Quit the game.").into(),
        ("single", 0) => lan
            .t("瀏覽戰役任務列表", "Browse campaign missions.")
            .into(),
        ("single", 1) => maps
            .control(
                "stt:singlebuttonloadsavedgame",
                lan.t("載入之前儲存的遊戲。", "Load a saved game."),
                "Load a saved game.",
            )
            .into(),
        ("load", 0) => maps
            .control(
                "stt:loadbuttonload",
                "載入選定的已儲存遊戲。",
                "Load the selected game.",
            )
            .into(),
        ("load", 8) => maps
            .control(
                "stt:loadbuttonback",
                "回到前一個選單。",
                "Return to the previous menu.",
            )
            .into(),
        ("single", 2) => lan.t("進入遭遇戰設定", "Set up a skirmish.").into(),
        ("single", 3) => lan
            .t(
                "播放預告、片頭或滾動名單",
                "Watch the trailer, intro or credits.",
            )
            .into(),
        ("single" | "options", 8) => lan.t("返回主選單", "Return to the main menu.").into(),
        ("setup", 1) => maps
            .ui
            .text("使用目前地圖開始戰鬥", "Start a battle on this map.")
            .into(),
        ("setup", 2) => maps.ui.text("選擇或更換地圖", "Choose a map.").into(),
        ("setup", 8) => maps
            .ui
            .text("返回單人遊戲", "Return to Single Player.")
            .into(),
        ("maps", 0) => maps
            .ui
            .text("套用目前選取的地圖", "Use the selected map.")
            .into(),
        ("maps", 1) if maps.is_random() => maps
            .ui
            .text(
                "保留地圖設定並更換種子",
                "Keep the settings and generate a new seed.",
            )
            .into(),
        ("maps", 1) => maps
            .ui
            .text(
                "編輯隨機地圖的環境、席位和種子",
                "Choose terrain, player count and seed.",
            )
            .into(),
        ("maps", 2) => maps
            .ui
            .text(
                "管理本機地圖、搜尋資料夾或瀏覽地圖伺服器",
                "Manage maps and browse available sources.",
            )
            .into(),
        ("maps", 3) => maps
            .ui
            .text(
                "將目前地圖存入本機地圖庫",
                "Save the current map to your library.",
            )
            .into(),
        ("maps", 4) => maps
            .ui
            .text("選擇檔案位置並匯出地圖", "Choose where to export this map.")
            .into(),
        ("maps", 8) => maps
            .ui
            .text("取消並保留原地圖", "Keep the original map.")
            .into(),
        ("campaign", 0) => maps
            .ui
            .text("切換陣營與關卡選擇", "Switch between sides and missions.")
            .into(),
        ("campaign", 8) => maps
            .ui
            .text("返回單人遊戲", "Return to Single Player.")
            .into(),
        ("options", row @ (0 | 1)) if maps.ui.english_or(false) => {
            let direction = if row == 0 { "Decrease" } else { "Increase" };
            format!(
                "{direction} game speed (currently {}).",
                maps.ui.speed_label(cfg.speed)
            )
        }
        ("options", 0) => format!(
            "目前速度 {}，再減慢一檔",
            crate::config::speed_label(cfg.speed)
        ),
        ("options", 1) => format!(
            "目前速度 {}，再加快一檔",
            crate::config::speed_label(cfg.speed)
        ),
        ("options", 2) => maps
            .ui
            .text(
                "設定螢幕、解析度與戰場縮放",
                "Adjust the display and battlefield zoom.",
            )
            .into(),
        ("display", 0) => maps
            .ui
            .text("儲存並套用顯示設定", "Save and apply the display settings.")
            .into(),
        ("display", 1) => maps
            .ui
            .text(
                "將戰場初始倍率重設為 100%，按套用後生效",
                "Reset the initial zoom to 100% when you apply.",
            )
            .into(),
        ("display", 8) => maps
            .ui
            .text(
                "放棄變更並返回選項",
                "Discard changes and return to Options.",
            )
            .into(),
        ("gallery", 0) => lan
            .t("播放預告片（renegade）", "Play the Renegade trailer.")
            .into(),
        ("gallery", 1) => lan.t("播放片頭動畫", "Play the intro.").into(),
        ("gallery", 2) => lan.t("滾動播放製作人員名單", "Show the credits.").into(),
        ("gallery", 8) => lan.t("返回單人遊戲", "Return to Single Player.").into(),
        _ => (*label).into(),
    }
}

fn draw_nameplate(c: &mut Canvas, mode_title: &str, map_name: &str) {
    // Keep skin's sdmpbtn (or its black fallback); do not paint a solid black plate.
    let plate_w = PLATE_W;
    let title = if mode_title.is_empty() {
        "作戰"
    } else {
        mode_title
    };
    let name = if map_name.is_empty() {
        "（未選擇地圖）"
    } else {
        map_name
    };
    // Two lines within the nameplate band width (mode, then map label).
    let line_h = 18i32;
    font::label(c, title, PLATE_X0, PLATE_Y0 + 8, plate_w, 15, true, YELLOW);
    font::label(
        c,
        name,
        PLATE_X0,
        PLATE_Y0 + 8 + line_h,
        plate_w,
        15,
        true,
        YELLOW,
    );
}

pub(crate) fn confirmation_background(lib: &Library) -> crate::canvas::Image {
    let mut c = Canvas {
        labels: Default::default(),
        w: 800,
        h: 600,
        pixels: vec![0; 800 * 600 * 4],
    };
    c.clear([0, 0, 0, 255]);
    let mut skin = Skin::new(lib);
    skin.base(&mut c, "main");
    skin.rail(
        &mut c,
        "main",
        "",
        &[],
        (-1, -1),
        false,
        "",
        RailNav {
            slide: Some(Slide::CLOSED),
            ..RailNav::default()
        },
    );
    crate::canvas::Image::new(800, 600, c.pixels)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Assist {
    MinerLane,
    AiExit,
}

impl Assist {
    const ROWS: [(Self, i32, &'static str); 2] = [
        (Self::MinerLane, 258, "礦車行駛時減少轉向"),
        (Self::AiExit, 302, "電腦建造時避開出入口"),
    ];

    fn hit(pos: (i32, i32)) -> Option<Self> {
        Self::ROWS
            .into_iter()
            .find_map(|(item, y, _)| dialogs::contains(pos, (38, y - 5, 245, 30)).then_some(item))
    }

    fn toggle(self, cfg: &mut Config) {
        let flags = &mut cfg.setup.assists;
        let option = match self {
            Self::MinerLane => &mut flags.miner_lane,
            Self::AiExit => &mut flags.ai_exit,
        };
        *option = !*option;
    }
}

fn draw_options_body(
    c: &mut Canvas,
    cfg: &Config,
    sound: Settings,
    g: &ShellAssets,
    maps: &Catalog,
    panel: &Panel,
    hover: (i32, i32),
) {
    font::label(
        c,
        maps.ui.text("遭遇戰輔助", "Skirmish Assists"),
        40,
        212,
        500,
        20,
        false,
        YELLOW,
    );
    for (item, y, title) in Assist::ROWS {
        let enabled = match item {
            Assist::MinerLane => cfg.setup.assists.miner_lane,
            Assist::AiExit => cfg.setup.assists.ai_exit,
        };
        panel.draw_checkbox(c, 40, y, enabled);
        let color = if Assist::hit(hover) == Some(item) {
            [255; 4]
        } else {
            dialogs::INK
        };
        let title = maps.ui.text(
            title,
            match item {
                Assist::MinerLane => "Fewer miner turns",
                Assist::AiExit => "AI keeps exits clear",
            },
        );
        font::label(c, title, 68, y, 280, 17, false, color);
    }
    font::label(
        c,
        maps.ui.text(
            "僅套用於新開的遭遇戰，不影響戰役或存檔。",
            "Applies only to new skirmishes.",
        ),
        40,
        350,
        500,
        15,
        false,
        dialogs::INK,
    );
    font::label(
        c,
        maps.ui.text(
            maps.caption("gui:audiooptions", "Audio Options"),
            "Audio Options",
        ),
        30,
        416,
        420,
        16,
        false,
        dialogs::INK,
    );
    for (channel, bar) in SHELL_BARS {
        let (k, title) = channel.label();
        font::label(
            c,
            maps.ui.text(maps.caption(k, title), title),
            bar.0,
            448,
            bar.2 + 50,
            16,
            true,
            dialogs::INK,
        );
        dialogs::slider(
            c,
            bar,
            channel.position(sound),
            g.grip.as_ref(),
            g.counter.as_ref(),
        );
    }
    font::label(
        c,
        &format!(
            "{}{}",
            maps.ui.text("遊戲速度：", "Game Speed: "),
            maps.ui.speed_label(cfg.speed)
        ),
        40,
        120,
        500,
        22,
        false,
        YELLOW,
    );
    font::label(
        c,
        maps.ui.text(
            "使用右側按鈕或上下方向鍵調整（0–9）",
            "Use the buttons or Up and Down arrows (0–9).",
        ),
        40,
        160,
        560,
        15,
        false,
        YELLOW,
    );
}

fn sync_faction_from_setup(cfg: &mut Config) {
    cfg.faction = match cfg.setup.rows[0].country {
        4..=7 => 1,
        9 => 2,
        _ => 0,
    };
}

pub(crate) fn to_logic(x: i32, y: i32) -> (i32, i32) {
    ((x * 5) / 8, (y * 5) / 8)
}

/// Invert to_logic at both edges. Each edge starts at the first output
/// pixel that samples it, including for non-integral scale factors.
pub(crate) fn logic_screen_rect((x, y, w, h): dialogs::Rect) -> dialogs::Rect {
    let px = |n: i32| (n * PHYS_W + LOGIC_W - 1) / LOGIC_W;
    let py = |n: i32| (n * PHYS_H + LOGIC_H - 1) / LOGIC_H;
    (px(x), py(y), px(x + w) - px(x), py(y + h) - py(y))
}

fn in_rail(x: i32, y: i32) -> bool {
    (RAIL_X0..=RAIL_X1).contains(&x) && (0..LOGIC_H).contains(&y)
}

fn rail_row_at(x: i32, y: i32) -> Option<usize> {
    if !(RAIL_X0..=RAIL_X1).contains(&x) || y < RAIL_Y0 {
        return None;
    }
    // Rows 0..8 at y = 199 + 42*row; row 8 center is 556.
    let row = ((y - RAIL_Y0) / RAIL_ROW_H) as usize;
    if row > 8 { None } else { Some(row) }
}

fn clear_logic(c: &mut Canvas) {
    for px in as_pixels_mut(&mut c.pixels) {
        px.copy_from_slice(&[0, 0, 0, 255]);
    }
}

/// Expand a centred shell-sized dialog in place. Read from both outside
/// edges towards the centre so an output row never destroys a future input.
/// Only one logical scanline is needed, even when source and destination overlap.
pub(crate) fn expand_centered_logic(c: &mut Canvas) {
    let (w, h) = (PHYS_W as usize, PHYS_H as usize);
    if (c.w, c.h) != (w, h) {
        return;
    }
    let left = (w - LOGIC_W as usize) / 2;
    let top = (h - LOGIC_H as usize) / 2;
    let pixels = as_pixels_mut(&mut c.pixels);
    let mut row = [[0; 4]; LOGIC_W as usize];
    for y in (0..h / 2).chain((h / 2..h).rev()) {
        let start = (top + y * LOGIC_H as usize / h) * w + left;
        row.copy_from_slice(&pixels[start..start + LOGIC_W as usize]);
        for (x, pixel) in pixels[y * w..(y + 1) * w].iter_mut().enumerate() {
            *pixel = row[x * LOGIC_W as usize / w];
        }
    }
}

/// Nearest-neighbor 8:5 upscale from the once-allocated 800×600 buffer.
pub(crate) fn present_logic(src: &Canvas, dst: &mut Canvas) {
    let sw = src.w;
    let sh = src.h;
    let dw = PHYS_W as usize;
    let dh = PHYS_H as usize;
    if dst.w != dw || dst.h != dh {
        return;
    }
    for dy in 0..dh {
        let sy = (dy * 5) / 8;
        if sy >= sh {
            continue;
        }
        let src_row = sy * sw * 4;
        let dst_row = dy * dw * 4;
        for dx in 0..dw {
            let sx = (dx * 5) / 8;
            if sx >= sw {
                continue;
            }
            let si = src_row + sx * 4;
            let di = dst_row + dx * 4;
            dst.pixels[di..di + 4].copy_from_slice(&src.pixels[si..si + 4]);
        }
    }
}

#[cfg(test)]
mod tests;
