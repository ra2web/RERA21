//! Modal battlefield panels. Input and drawing use the same rail and control rectangles.
mod files;
mod keyboard;
mod layout;
mod sound;
use super::*;
use crate::audio::Settings;
use crate::commands::{Chord, Command};
use crate::config::{Config, Setup};
use crate::menu::dialogs::{Channel, GAME_BARS, List, Pick, Slots, Storage};
use crate::menu::{self, font};
use layout::Layout;
use rera21_match::battle::BattleSession;
use rera21_profiles::seats::COMPACT_ROWS;

type Rect = (i32, i32, i32, i32);
const INK: [u8; 4] = [255, 255, 0, 255];
const DISABLED: [u8; 4] = [14, 23, 42, 255];
const TRACK: [u8; 4] = [165, 193, 198, 255];
const SLIDER_X: i32 = 454;
const TRACK_W: i32 = 196;
const RAIL_X: i32 = SIDEBAR_X + (SIDEBAR_W - 125) / 2;
const RAIL_START: i32 = 227;
// Keep the local player pinned above a page of opponents.
const PEER_ROWS: usize = COMPACT_ROWS - 1;
const ROSTER_HEIGHT: i32 = 434;
const ROSTER_TOP: i32 = (crate::game::BAR_Y0 - ROSTER_HEIGHT) / 2;
const ROSTER_PAGE_Y: i32 = ROSTER_TOP + 346;
const ROSTER_BUTTONS: [(Rect, bool, &str, &str); 2] = [
    ((344, ROSTER_PAGE_Y, 126, 25), true, "gui:previous", "Prev"),
    ((645, ROSTER_PAGE_Y, 126, 25), false, "gui:next", "Next"),
];
const RAIL_BACK: i32 = CANVAS_H - 58;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelPage {
    #[default]
    Options,
    Diplomacy,
    Briefing,
    Controls,
    Abort,
    Keyboard,
    Files(Storage),
    Sound,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelCommand {
    #[default]
    None,
    Click,
    ToggleTips,
    ShowHidden(bool),
    Resume,
    Leave,
    Restart,
    Lines(bool),
    OpenKeys,
    Assign(Command, Option<Chord>),
    Reset,
    Save,
    Load,
    Delete,
    RefreshSlots,
    OpenSound,
    Listen(usize),
    StopMusic,
    Preview(Settings),
    Persist,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Button {
    #[cfg(any(test, target_arch = "wasm32"))]
    BrowserFullscreen,
    Resume,
    RosterPage(bool),
    Back,
    Controls,
    Abort,
    Leave,
    Restart,
    Speed,
    Scroll,
    Lines,
    Tips,
    ShowHidden,
    Keyboard,
    Key(keyboard::Action),
    Open(Storage),
    Commit,
    Slot(Pick),
    Edit,
    Confirm,
    Cancel,
    Sound,
    Track(Pick),
    Listen,
    Stop,
    Shuffle,
    Repeat,
    Volume(Channel),
}
#[derive(Clone, Copy)]
struct Rail {
    top: i32,
    key: &'static str,
    label: &'static str,
    button: Option<Button>,
}
impl Rail {
    const fn row(row: i32, key: &'static str, label: &'static str, button: Option<Button>) -> Self {
        Self {
            top: if row < 0 {
                RAIL_BACK
            } else {
                RAIL_START + row * 25
            },
            key,
            label,
            button,
        }
    }
}

#[cfg(any(test, target_arch = "wasm32"))]
const BROWSER_FULLSCREEN: Rail = Rail::row(5, "", "Fullscreen", Some(Button::BrowserFullscreen));
const RESUME: Rail = Rail::row(
    -1,
    "gui:resumemission",
    "Resume Mission",
    Some(Button::Resume),
);
const LEAVE: Rail = Rail::row(0, "gui:leave", "Leave", Some(Button::Leave));
const OPTIONS: &[Rail] = &[
    Rail::row(
        0,
        "gui:gamecontrols",
        "Game Controls",
        Some(Button::Controls),
    ),
    Rail::row(
        1,
        "gui:loadgame",
        "Load Game",
        Some(Button::Open(Storage::Load)),
    ),
    Rail::row(
        2,
        "gui:savegame",
        "Save Game",
        Some(Button::Open(Storage::Save)),
    ),
    Rail::row(
        3,
        "gui:deletegame",
        "Delete Game",
        Some(Button::Open(Storage::Delete)),
    ),
    Rail::row(4, "gui:abortmission", "Abort Mission", Some(Button::Abort)),
    RESUME,
];
const DIPLOMACY: &[Rail] = &[Rail::row(-1, "gui:return", "Return", Some(Button::Resume))];
const CONTROLS: &[Rail] = &[
    Rail::row(0, "gui:sound", "Sound", Some(Button::Sound)),
    Rail::row(1, "gui:keyboard", "Keyboard", Some(Button::Keyboard)),
    Rail::row(-1, "gui:back", "Back", Some(Button::Back)),
];
const BACK: &[Rail] = &[Rail::row(-1, "gui:back", "Back", Some(Button::Back))];
const ABORT: &[Rail] = &[LEAVE, RESUME];
const CAMPAIGN_ABORT: &[Rail] = &[
    LEAVE,
    Rail::row(1, "gui:restart", "Restart", Some(Button::Restart)),
    RESUME,
];
const FIELDS: &[(Rect, Button)] = &[
    ((SLIDER_X, 341, TRACK_W, 26), Button::Speed),
    ((SLIDER_X, 391, TRACK_W, 26), Button::Scroll),
    ((373, 516, 178, 18), Button::Lines),
    ((561, 516, 190, 18), Button::Tips),
    ((373, 546, 178, 18), Button::ShowHidden),
];

#[derive(Default)]
struct Graphics {
    background: Option<Image>,
    buttons: Option<ShpArt>,
    grip: Option<Image>,
    counter: Option<Image>,
    popup: Option<ShpArt>,
    backdrop: Option<Image>,
    check: [Option<Image>; 2],
    flags: [Option<Image>; 11],
    button: Option<ShpArt>,
    arrow: Option<Image>,
    up: Option<Image>,
}
// Fit the visible sheet once, retaining the borders and faction insignia.
fn panel_background(image: Image, extended: bool, layout: Layout) -> Image {
    use crate::canvas::{as_pixels, as_pixels_mut};
    let (_, _, width, height) = layout.body();
    let (w, h) = (width as usize, height as usize);
    if !extended && layout != Layout::TOUCH {
        return image;
    }
    let Some((x0, y0, x1, y1)) = opaque_bounds(&image) else {
        return image;
    };
    let sw = (x1 - x0 + 1) as usize;
    let sh = (y1 - y0 + 1) as usize;
    let src = as_pixels(&image.pixels);
    let mut pixels = vec![0; w * h * 4];
    for (y, row) in as_pixels_mut(&mut pixels).chunks_exact_mut(w).enumerate() {
        let sy = y0 as usize + y * sh / h;
        let start = sy * image.w + x0 as usize;
        let source = &src[start..start + sw];
        for (x, pixel) in row.iter_mut().enumerate() {
            *pixel = source[x * sw / w];
        }
    }
    Image::new(w, h, pixels)
}

impl Graphics {
    fn load(lib: &Library, side: u8, extended: bool, layout: Layout) -> Self {
        let background = |img, pal| load_shp_art(lib, img, load_pal(lib, pal).as_ref());
        let back = if side == 2 {
            background("bkgdlgy.shp", "uibkgdy.pal")
        } else {
            None
        };
        Self {
            background: back
                .or_else(|| background("bkgdlg.shp", "uibkgd.pal"))
                .and_then(|art| art.frames.into_iter().next())
                .map(|img| panel_background(img, extended, layout)),
            buttons: background("sidebttn.shp", "sidebar.pal"),
            button: background("mnbttn.shp", "mainbttn.pal"),
            arrow: menu::load_pcx(lib, "dnarrowr.pcx"),
            up: menu::load_pcx(lib, "uparrowr.pcx"),
            grip: menu::load_pcx(lib, "trakgrip.pcx"),
            counter: menu::dialogs::counter(lib),
            popup: match side {
                1 => background("pudlgbgs.shp", "dialog.pal"),
                2 => background("pudlgbgy.shp", "dialogy.pal"),
                _ => background("pudlgbga.shp", "dialog.pal"),
            }
            .or_else(|| {
                let (sprite, palette) = menu::dialogs::neutral_popup(lib.profile());
                background(sprite, palette)
            }),
            backdrop: None,
            check: ["cue_i.pcx", "cce_i.pcx"].map(|file| menu::load_pcx(lib, file)),
            flags: std::array::from_fn(|i| menu::load_pcx(lib, menu::FLAG_FILES[i])),
        }
    }
}
struct Seat {
    side: u8,
    name: Option<String>,
    country: u8,
    number: u8,
    team: u8,
}
#[derive(Default)]
struct Roster {
    page: usize,
    digits: Option<u16>,
    highlight: Option<u8>,
}
pub(super) struct Panel {
    layout: Layout,
    #[cfg(any(test, target_arch = "wasm32"))]
    browser_fullscreen: Option<bool>,
    pub(super) page: PanelPage,
    pressed: Option<Button>,
    keyboard: keyboard::Keys,
    files: Slots,
    prompt: Option<files::Prompt>,
    sound: sound::Sound,
    art: Option<Box<Graphics>>,
    campaign: bool,
    seats: Vec<Seat>,
    roster: Roster,
    map_label: String,
    briefing: String,
    local_name: String,
    scroll: u32,
    lines: bool,
    pub(super) tooltips: bool,
    show_hidden: bool,
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            layout: Layout::default(),
            #[cfg(any(test, target_arch = "wasm32"))]
            browser_fullscreen: None,
            page: PanelPage::Options,
            pressed: None,
            keyboard: Default::default(),
            files: Slots::default(),
            prompt: None,
            sound: Default::default(),
            art: None,
            campaign: false,
            seats: Vec::new(),
            roster: Roster::default(),
            map_label: String::new(),
            briefing: String::new(),
            local_name: String::new(),
            scroll: 3,
            lines: true,
            tooltips: true,
            show_hidden: true,
        }
    }
}

impl Panel {
    fn numbered(&self) -> bool {
        self.seats
            .first()
            .into_iter()
            .chain(self.seats.last())
            .any(|seat| usize::from(seat.number) > COMPACT_ROWS)
    }

    fn seat(&self, side: u8) -> Option<&Seat> {
        let i = self.seats.binary_search_by_key(&side, |s| s.side).ok()?;
        self.seats.get(i)
    }

    pub(super) fn seat_identity(&self, side: u8) -> Option<(u8, u8, u8)> {
        if !self.numbered() {
            return None;
        }
        let seat = self.seat(side)?;
        Some((seat.number, seat.team, seat.country))
    }

    fn roster_rows(&self) -> impl Iterator<Item = &Seat> {
        self.seats.first().into_iter().chain(
            self.seats
                .iter()
                .skip(1 + self.roster.page * PEER_ROWS)
                .take(PEER_ROWS),
        )
    }

    fn last_page(&self) -> usize {
        self.seats.len().saturating_sub(2) / PEER_ROWS
    }

    fn can_page(&self, up: bool) -> bool {
        if up {
            self.roster.page > 0
        } else {
            self.roster.page < self.last_page()
        }
    }

    fn roster_wheel(&mut self, up: bool) {
        if self.can_page(up) {
            self.roster = Roster {
                page: if up {
                    self.roster.page - 1
                } else {
                    self.roster.page + 1
                },
                ..Roster::default()
            };
        }
    }

    // Seats can be sparse. A number refers to a lobby position, never the
    // filtered ordinal or the simulation owner.
    fn roster_key(&mut self, key: &str) -> Option<PanelCommand> {
        if !self.numbered() {
            return None;
        }
        match key {
            "PageUp" | "ArrowUp" | "ArrowLeft" => self.roster_wheel(true),
            "PageDown" | "ArrowDown" | "ArrowRight" => self.roster_wheel(false),
            "Home" | "End" => {
                self.roster = Roster {
                    page: if key == "Home" { 0 } else { self.last_page() },
                    ..Roster::default()
                }
            }
            "Delete" => self.roster.digits = None,
            "Backspace" => {
                self.roster.digits = self.roster.digits.filter(|&n| n >= 10).map(|n| n / 10)
            }
            "Enter" | "NumpadEnter" => {
                let number = self.roster.digits?;
                // Guest seats are sorted by local side, not by lobby number.
                if let Some(index) = self
                    .seats
                    .iter()
                    .position(|s| u16::from(s.number) == number)
                {
                    self.roster = Roster {
                        page: index.saturating_sub(1) / PEER_ROWS,
                        highlight: Some(self.seats[index].number),
                        digits: None,
                    };
                }
            }
            _ => {
                let digit = key
                    .strip_prefix("Digit")
                    .or_else(|| key.strip_prefix("Numpad"))?;
                let [d @ b'0'..=b'9'] = *digit.as_bytes() else {
                    return None;
                };
                let prefix = self.roster.digits.filter(|&n| n < 100).unwrap_or_default();
                self.roster.digits = Some(prefix * 10 + u16::from(d - b'0'));
                self.roster.highlight = None;
            }
        }
        Some(PanelCommand::None)
    }

    fn rail(&self) -> impl Iterator<Item = &'static Rail> {
        let rows = match self.page {
            PanelPage::Options => OPTIONS,
            PanelPage::Keyboard | PanelPage::Sound => BACK,
            PanelPage::Files(mode) => files::rail(mode),
            PanelPage::Briefing | PanelPage::Diplomacy => DIPLOMACY,
            PanelPage::Controls => CONTROLS,
            PanelPage::Abort if self.campaign => CAMPAIGN_ABORT,
            PanelPage::Abort => ABORT,
        }
        .iter();
        #[cfg(any(test, target_arch = "wasm32"))]
        let rows = rows.chain(
            (self.page == PanelPage::Options && self.browser_fullscreen.is_some())
                .then_some(&BROWSER_FULLSCREEN),
        );
        rows
    }
    fn hit(&self, xy: (i32, i32)) -> Option<Button> {
        if let Some(prompt) = &self.prompt {
            return prompt.hit(xy);
        }
        if let PanelPage::Files(_) = self.page
            && let Some(button) = self.file_hit(xy)
        {
            return Some(button);
        }
        if self.page == PanelPage::Sound
            && let Some(button) = self.sound.hit(xy)
        {
            return Some(button);
        }
        if self.page == PanelPage::Diplomacy {
            for (rect, up, _, _) in ROSTER_BUTTONS {
                if self.can_page(up) && point_in_box(xy, rect) {
                    return Some(Button::RosterPage(up));
                }
            }
        }
        if self.page == PanelPage::Controls {
            for &(rect, button) in FIELDS {
                if point_in_box(xy, rect) {
                    return Some(button);
                }
            }
        }
        if self.page == PanelPage::Keyboard
            && let Some(key) = self.keyboard.hit(xy)
        {
            return Some(Button::Key(key));
        }
        self.rail()
            .find(|row| point_in_box(xy, self.layout.rail(**row)))
            .and_then(|r| self.active(*r))
    }
    // The button stays at rest on hover. Its help string belongs on the message strip.
    fn hint(&self, hover: (i32, i32)) -> Option<&'static str> {
        let button = self.hit(hover)?;
        Some(match (self.page, button) {
            (PanelPage::Options, Button::Controls) => "stt:igsingleoptbuttoncontrols",
            (PanelPage::Options, Button::Abort) => "stt:igsingleoptbuttonabort",
            (PanelPage::Options, Button::Resume) => "stt:igsingleoptbuttonback",
            (PanelPage::Abort, Button::Leave) => "stt:confirmexitbuttonleave",
            (PanelPage::Abort, Button::Restart) => "stt:confirmexitbuttonrestart",
            (PanelPage::Abort, Button::Resume) => "stt:confirmexitbuttonresume",
            (PanelPage::Briefing, Button::Resume) => "stt:briefingbuttonreturn",
            (PanelPage::Diplomacy, Button::Resume) => "stt:diplomacybuttonreturn",
            (PanelPage::Controls, Button::Speed) => "stt:iggameoptsliderspeed",
            (PanelPage::Controls, Button::Scroll) => "stt:iggameoptsliderscroll",
            (PanelPage::Controls, Button::Lines) => "stt:iggameoptcboxtargetlines",
            (PanelPage::Controls, Button::ShowHidden) => "stt:iggameoptcboxhidden",
            (PanelPage::Controls, Button::Tips) => "stt:iggameoptcboxtooltips",
            (PanelPage::Controls, Button::Sound) => "stt:iggameoptbuttonsound",
            (PanelPage::Sound, b) => return sound::hint(b),
            (_, Button::Open(Storage::Save)) => "stt:igsingleoptbuttonsave",
            (_, Button::Open(Storage::Load)) => "stt:igsingleoptbuttonload",
            (_, Button::Open(Storage::Delete)) => "stt:igsingleoptbuttondelete",
            (PanelPage::Files(mode), b) => return files::hint(mode, b),
            (PanelPage::Controls, Button::Keyboard) => "stt:iggameoptbuttonkeyboard",
            (PanelPage::Controls, Button::Back) => "stt:iggameoptbuttonback",
            (PanelPage::Keyboard, Button::Back) => "stt:keyboardbuttonback",
            _ => return None,
        })
    }

    fn set_slider(&mut self, x: i32, speed: &mut u32) -> PanelCommand {
        if let Some(Button::Volume(channel)) = self.pressed {
            return self.sound.adjust(channel, x);
        }
        let grip = self
            .art
            .as_ref()
            .and_then(|a| a.grip.as_ref())
            .map_or(12, |img| img.w as i32);
        let span = (TRACK_W - grip - 4).max(1);
        let coord = (x - SLIDER_X - 2 - grip / 2).clamp(0, span);
        let value = |limit: i32| ((coord * limit + span / 2) / span) as u32;
        match self.pressed {
            Some(Button::Speed) => *speed = value(SLIDER_MAX_SPEED as i32),
            Some(Button::Scroll) => self.scroll = value(6),
            _ => {}
        }
        PanelCommand::None
    }
    fn activate(&mut self, action: Button, x: i32, now: Instant) -> PanelCommand {
        match action {
            // The DOM handles the privileged operation on the trusted release.
            #[cfg(any(test, target_arch = "wasm32"))]
            Button::BrowserFullscreen => return PanelCommand::Click,
            Button::Resume => return PanelCommand::Resume,
            Button::RosterPage(up) => self.roster_wheel(up),
            Button::Leave => return PanelCommand::Leave,
            Button::Restart => return PanelCommand::Restart,
            Button::Controls => self.page = PanelPage::Controls,
            Button::Abort => self.page = PanelPage::Abort,
            Button::Keyboard => {
                self.page = PanelPage::Keyboard;
                self.keyboard = Default::default();
                return PanelCommand::OpenKeys;
            }
            Button::Key(key) => return self.keyboard.action(key),
            Button::Back if self.page == PanelPage::Keyboard => {
                self.page = PanelPage::Controls;
            }
            Button::Back if self.page == PanelPage::Sound => {
                self.page = PanelPage::Controls;
                return PanelCommand::Persist;
            }
            Button::Back => self.page = PanelPage::Options,
            Button::Sound => return PanelCommand::OpenSound,
            Button::Track(_)
            | Button::Listen
            | Button::Stop
            | Button::Repeat
            | Button::Shuffle
            | Button::Volume(_) => return self.sound.command(action, now),
            Button::Open(_)
            | Button::Commit
            | Button::Edit
            | Button::Slot(_)
            | Button::Confirm
            | Button::Cancel => {
                let command = self.file_command(action, x, now);
                return if command == PanelCommand::None
                    && matches!(
                        action,
                        Button::Open(_) | Button::Commit | Button::Confirm | Button::Cancel
                    ) {
                    PanelCommand::Click
                } else {
                    command
                };
            }
            Button::Lines => {
                self.lines = !self.lines;
                return PanelCommand::Lines(self.lines);
            }
            Button::ShowHidden => {
                self.show_hidden = !self.show_hidden;
                return PanelCommand::ShowHidden(self.show_hidden);
            }
            Button::Tips => {
                self.tooltips = !self.tooltips;
                return PanelCommand::ToggleTips;
            }
            Button::Speed | Button::Scroll => return PanelCommand::None,
        }
        PanelCommand::Click
    }
}

impl Hud {
    pub(crate) fn show_hidden(&self) -> bool {
        self.panel.show_hidden
    }

    pub(crate) fn set_panel_lines(&mut self, lines: bool) {
        self.panel.lines = lines;
    }

    pub(crate) fn configure_panel(&mut self, lib: &Library, cfg: &Config, title: Option<&str>) {
        self.ensure_assets(lib);
        if self.ui != cfg.lobby_launch.ui {
            self.ui = cfg.lobby_launch.ui;
            self.invalidate_touch_style();
        }
        let mut panel = Panel {
            campaign: cfg.campaign,
            local_name: lib.local_player_name().to_owned(),
            ..Panel::default()
        };
        if let Some(ini) = lib.profile_settings() {
            if let Some(rate) = ini
                .get("Options", "ScrollRate")
                .and_then(|v| v.trim().parse::<u32>().ok())
            {
                panel.scroll = 6 - rate.min(6);
            }
            if let Some(enabled) = Library::show_hidden_setting(&ini) {
                panel.show_hidden = enabled;
            }
            panel.tooltips = ini.get("Options", "ToolTips").is_none_or(|s| {
                !matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "0" | "no" | "false" | "off"
                )
            });
        }
        if let Some(enabled) = lib.hidden_preference() {
            panel.show_hidden = enabled;
        }
        if let Some(assets) = self.assets.as_ref() {
            if cfg.campaign {
                let meta = menu::loading::MissionInfo::load(lib, &cfg.profile, &cfg.map);
                let get = |s: &str| assets.csf.get(&s.to_ascii_lowercase()).cloned();
                panel.map_label = get(&meta.title).unwrap_or_default();
                panel.briefing = get(&meta.brief)
                    .or_else(|| get(&meta.load_brief))
                    .unwrap_or_default();
                // A space between two line breaks in localized mission text
                // represents a blank paragraph, not a word to soft-wrap.
                panel.briefing = panel
                    .briefing
                    .lines()
                    .map(str::trim_end)
                    .collect::<Vec<_>>()
                    .join("\n");
            } else {
                panel.map_label = menu::battlefield_label(lib, cfg, &assets.csf, title);
                for (row, seat) in cfg.setup.rows.iter().enumerate() {
                    if cfg.setup.occupied(row) {
                        // The battle view swaps the local guest and the host.
                        // Keep public lobby numbers stable on every machine.
                        let local = cfg.setup.lan_local;
                        let lobby = if row == 0 {
                            local
                        } else if row == local {
                            0
                        } else {
                            row
                        };
                        panel.seats.push(Seat {
                            side: Setup::side_for_row(row),
                            name: cfg
                                .setup
                                .lan_names
                                .get(row)
                                .filter(|name| !name.is_empty())
                                .cloned(),
                            country: seat.country,
                            number: (lobby + 1) as u8,
                            team: seat.team,
                        });
                    }
                }
            }
        }
        self.panel = panel;
    }
    pub(crate) fn panel_text<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.assets
            .as_ref()
            .and_then(|a| a.csf.get(key))
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback)
    }
    fn control_label<'a>(&'a self, key: &str, english: &'a str) -> &'a str {
        if self.ui.english_or(false) {
            english
        } else {
            self.panel_text(key, english)
        }
    }

    pub(crate) fn lobby_seat_number(&self, side: u8) -> Option<usize> {
        self.panel
            .seat(side)
            .map(|s| usize::from(s.number))
            .or_else(|| rera21_profiles::seats::row_for_side(side).map(|r| r + 1))
    }
    pub(crate) fn skirmish_player_name(&self, side: u8) -> &str {
        if let Some(name) = self.panel.seat(side).and_then(|s| s.name.as_deref()) {
            name
        } else if side != 0 {
            self.panel_text("gui:aiplayers", "Computer")
        } else if self.panel.local_name.is_empty() {
            self.panel_text("gui:player", "Player")
        } else {
            &self.panel.local_name
        }
    }
    pub(super) fn briefing_tip(&self) -> &str {
        if self.panel.campaign {
            self.panel_text("tip:briefingbutton", self.ui.text("简报", "Briefing"))
        } else {
            self.panel_text("tip:diplomacybutton", self.ui.text("外交", "Diplomacy"))
        }
    }
    pub(crate) fn briefing_page(&self) -> PanelPage {
        if self.panel.campaign {
            PanelPage::Briefing
        } else {
            PanelPage::Diplomacy
        }
    }
    pub(crate) fn panel_scroll_rate(&self) -> usize {
        6usize.saturating_sub(self.panel.scroll as usize)
    }
    pub(crate) fn panel_inset(&self) -> (i32, i32) {
        (self.panel.layout.left, self.panel.layout.top)
    }
    pub(crate) fn show_panel(&mut self, page: PanelPage) {
        // Hold the same coordinate system through nested pages and captured drags.
        let layout = if self.touch.is_some() {
            Layout::TOUCH
        } else {
            Layout::default()
        };
        if layout != self.panel.layout {
            self.panel.layout = layout;
            self.panel.art = None;
        }
        self.menu = true;
        self.paused = true;
        self.panel.page = page;
        self.panel.roster.digits = None;
        self.panel.prompt = None;
        self.panel.pressed = None;
        self.hits.clear();
        self.clear_hover_tip_state();
    }
    pub(crate) fn dismiss_panel(&mut self) {
        self.panel.pressed = None;
        self.menu = false;
        self.hits.clear();
        self.clear_hover_tip_state();
    }
    pub(crate) fn panel_back(&mut self) -> bool {
        self.panel.pressed = None;
        if self.panel.prompt.is_some() {
            self.panel.dismiss_prompt();
            return true;
        }
        if matches!(self.panel.page, PanelPage::Files(_)) {
            self.panel.page = PanelPage::Options;
            return true;
        }
        if self.panel.page == PanelPage::Sound {
            self.panel.page = PanelPage::Controls;
            return true;
        }
        if self.panel.page == PanelPage::Keyboard {
            if !self.panel.keyboard.back() {
                self.panel.page = PanelPage::Controls;
            }
            return true;
        }
        if matches!(self.panel.page, PanelPage::Controls | PanelPage::Abort) {
            self.panel.page = PanelPage::Options;
            true
        } else {
            false
        }
    }
    pub(crate) fn cancel_panel_press(&mut self) {
        self.panel.pressed = None;
    }
    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn set_browser_fullscreen(&mut self, state: Option<bool>) {
        self.panel.browser_fullscreen = state;
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn browser_fullscreen_rect(&self) -> Option<Rect> {
        if !self.menu || self.panel.prompt.is_some() {
            return None;
        }
        let item = self
            .panel
            .rail()
            .find(|r| r.button == Some(Button::BrowserFullscreen))?;
        let layout = self.panel.layout;
        Some(layout.screen_rect(layout.rail(*item)))
    }

    fn rail_label(&self, item: &Rail) -> &str {
        #[cfg(any(test, target_arch = "wasm32"))]
        if item.button == Some(Button::BrowserFullscreen) {
            return if self.panel.browser_fullscreen == Some(true) {
                self.ui.text("退出全屏", "Exit Fullscreen")
            } else {
                self.ui.text("全屏", "Fullscreen")
            };
        }
        self.control_label(item.key, item.label)
    }

    pub(crate) fn panel_pointer(
        &mut self,
        action: &str,
        x: i32,
        y: i32,
        speed: &mut u32,
    ) -> PanelCommand {
        if !self.menu {
            return PanelCommand::None;
        }
        let (x, y) = self.panel.layout.point((x, y));
        if matches!(action, "move" | "up") {
            let p = &mut self.panel;
            match p.pressed {
                Some(Button::Slot(Pick::Thumb(anchor))) => {
                    p.files.drag(anchor, y, p.files.mode.bounds())
                }
                Some(Button::Track(Pick::Thumb(anchor))) => p.sound.drag(anchor, y),
                _ => {}
            }
        }
        match action {
            "down" => {
                self.panel.pressed = self.panel.hit((x, y));
                return self.panel.set_slider(x, speed);
            }
            "move" => return self.panel.set_slider(x, speed),
            "up" => {
                let update = self.panel.set_slider(x, speed);
                if matches!(self.panel.pressed, Some(Button::Volume(_))) {
                    self.panel.pressed = None;
                    return update;
                }
                if let Some(origin) = self.panel.pressed.take()
                    && self.panel.hit((x, y)) == Some(origin)
                {
                    return self.panel.activate(origin, x, self.ui_now());
                }
            }
            "right" | "rightdown" => self.cancel_panel_press(),
            _ => {}
        }
        PanelCommand::None
    }
    pub(super) fn panel_report(&self) -> serde_json::Value {
        if !self.menu {
            return serde_json::Value::Null;
        }
        serde_json::json!({"page":format!("{:?}",self.panel.page),"scroll":self.panel.scroll,
            "action_lines":self.panel.lines,"show_hidden":self.panel.show_hidden,"tooltips":self.panel.tooltips,
            "records":self.panel.files.rows.len(),"selected":self.panel.files.list.index,
            "name":self.panel.files.name(),"prompt":self.panel.prompt.as_ref().map(files::Prompt::tag),
            "roster_page":self.panel.roster.page,
            "roster_highlight":self.panel.roster.highlight,
            "volume":self.panel.sound.report()})
    }

    fn draw_diplomacy(
        &self,
        c: &mut Canvas,
        gfx: &Graphics,
        hover: (i32, i32),
        session: Option<&BattleSession>,
    ) {
        use std::fmt::Write;
        let panel = &self.panel;
        let numbered = panel.numbered();
        let mut scratch = String::with_capacity(48);
        let header_y = if numbered {
            let (x, y, w, h) = ((BATTLE_W - 488) / 2, ROSTER_TOP, 488, ROSTER_HEIGHT);
            c.rect(x, y, w, h, [0, 0, 0, 161]);
            c.outline(x, y, w, h, TRACK);
            c.outline(x + 3, y + 3, w - 6, h - 6, [93, 100, 107, 255]);
            c.rect(x + 26, y + 42, w - 52, 1, TRACK);
            font::label(c, &panel.map_label, x + 26, y + 13, w - 52, 18, true, INK);
            y + 53
        } else {
            266
        };
        for (x, k, f) in [
            (405, "gui:player", "Player"),
            (579, "gui:allies", "Allies"),
            (714, "gui:kills", "Kills"),
        ] {
            font::label(
                c,
                self.control_label(k, f),
                x,
                header_y,
                if numbered && k == "gui:allies" {
                    62
                } else {
                    120
                },
                16,
                false,
                INK,
            );
        }
        if numbered {
            font::label(
                c,
                self.panel_text("txt_team", "Team"),
                642,
                header_y,
                68,
                16,
                false,
                INK,
            );
        }
        for (n, seat) in panel.roster_rows().enumerate() {
            let y = header_y + 23 + n as i32 * 32;
            let color = radar::seat_rgba(
                seat.side,
                &self.seat_colors,
                &self.seat_palette,
                self.campaign_ink,
            );
            let name = self.skirmish_player_name(seat.side);
            let ink = if numbered {
                let own = seat.side == 0;
                let selected = panel.roster.highlight == Some(seat.number);
                if own || selected {
                    c.rect(340, y - 4, 432, 29, [113, 17, 12, 185]);
                    c.outline(
                        340,
                        y - 4,
                        432,
                        29,
                        if selected { INK } else { [255, 159, 37, 255] },
                    );
                }
                // Swatches preserve dark paint colours without sacrificing text contrast.
                let ink = if own || selected {
                    INK
                } else {
                    [240, 224, 184, 255]
                };
                scratch.clear();
                write!(scratch, "{:03}", seat.number).unwrap();
                font::label(c, &scratch, 405, y + 2, 32, 15, false, ink);
                c.rect(440, y + 3, 13, 14, color);
                c.outline(440, y + 3, 13, 14, TRACK);
                font::label(c, name, 459, y + 2, 112, 15, false, ink);
                scratch.clear();
                if seat.team == 0 {
                    scratch.push('-');
                } else {
                    write!(scratch, "{}", seat.team).unwrap();
                }
                font::label(c, &scratch, 642, y + 2, 62, 15, false, ink);
                ink
            } else {
                font::label(c, name, 405, y + 2, 165, 16, false, color);
                color
            };
            if let Some(Some(icon)) = gfx.flags.get(usize::from(seat.country)) {
                c.blit(icon, 344, y);
            }
            if let Some(session) = session {
                if seat.side != 0 {
                    gfx.checkbox(c, 579, y + 2, session.skirmish_allied(seat.side));
                }
                scratch.clear();
                write!(scratch, "{}", session.skirmish_kills(seat.side)).unwrap();
                font::label(c, &scratch, 714, y + 3, 65, 13, false, ink);
            }
        }
        if numbered {
            let localized = self
                .panel_text("gui:player", "")
                .chars()
                .any(|ch| matches!(ch, '\u{4e00}'..='\u{9fff}'));
            for (rect, up, key, fallback) in ROSTER_BUTTONS {
                let fallback = match (localized, up) {
                    (true, true) => "上一頁",
                    (true, false) => "下一頁",
                    _ => fallback,
                };
                let (x, y, w, _) = rect;
                let enabled = panel.can_page(up);
                let frame = usize::from(enabled && point_in_box(hover, rect));
                if let Some(img) = gfx
                    .button
                    .as_ref()
                    .and_then(|a| a.frames.get(frame).or_else(|| a.frames.first()))
                {
                    c.blit(img, x, y);
                }
                font::label(
                    c,
                    self.panel_text(key, fallback),
                    x,
                    y + 5,
                    w,
                    15,
                    true,
                    if enabled { INK } else { TRACK },
                );
            }
            scratch.clear();
            write!(
                scratch,
                "{} / {}",
                panel.roster.page + 1,
                panel.last_page() + 1
            )
            .unwrap();
            font::label(c, &scratch, 472, ROSTER_PAGE_Y + 5, 170, 15, true, INK);
            scratch.clear();
            let ink = if let Some(number) = panel.roster.digits {
                let active = panel
                    .seats
                    .binary_search_by_key(&number, |s| u16::from(s.number))
                    .is_ok();
                write!(scratch, "#{number:03}   +   Enter").unwrap();
                if active { INK } else { [255, 96, 71, 255] }
            } else {
                scratch.push_str(if localized {
                    "Home   /   End         輸入席號   +   Enter"
                } else {
                    "Home   /   End         Seat #   +   Enter"
                });
                TRACK
            };
            font::label(c, &scratch, 344, ROSTER_PAGE_Y + 39, 427, 14, true, ink);
        } else {
            font::label(c, &panel.map_label, 343, 608, 410, 16, false, INK);
        }
    }

    /// Draw over the already cleared command strip. No world labels or live radar
    /// are allowed through the transparent parts of the native background sheet.
    pub(crate) fn draw_panel(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        hover: (i32, i32),
        speed: u32,
        session: Option<&BattleSession>,
    ) {
        self.ensure_assets(lib);
        let side = self.side;
        let extended = self.panel.numbered();
        let layout = self.panel.layout;
        let hover = layout.point(hover);
        self.panel
            .art
            .get_or_insert_with(|| Box::new(Graphics::load(lib, side, extended, layout)));
        if matches!(self.panel.prompt, Some(files::Prompt::Delete)) {
            self.panel
                .art
                .as_mut()
                .unwrap()
                .backdrop
                .get_or_insert_with(|| menu::confirmation_background(lib));
        }
        let gfx = self.panel.art.as_ref().unwrap();
        c.labels.cover(0, 0, CANVAS_W, CANVAS_H, c.w as i32);
        let (left, top, width, height) = layout.body();
        let sidebar = left + width;
        c.rect(left, top, width, height, [0, 0, 0, 255]);
        c.rect(sidebar, top, SIDEBAR_W, CANVAS_H - 2 * top, [0, 0, 0, 255]);
        if let Some(img) = gfx.background.as_ref() {
            c.blit(img, left, top);
        }
        let radar = if side == 2 && self.sheet("radary.shp").is_some() {
            "radary.shp"
        } else {
            "radar.shp"
        };
        let mut y = top;
        for name in ["credits.shp", "top.shp", radar, "side1.shp"] {
            self.blit_sheet(c, name, 0, sidebar, y);
            y += self.art_h(name, 0);
        }
        let end = CANVAS_H - top - self.art_h("side3.shp", 0);
        let h = self.art_h("side2b.shp", 0);
        let start = y;
        while h > 0 && y + h <= end {
            self.blit_sheet(c, "side2b.shp", 0, sidebar, y);
            y += h;
        }
        // The shorter touch rail may end partway through a tile. Overlap
        // the last repeat so the end cap stays below the return button.
        if layout == Layout::TOUCH && y < end && end - h >= start && h > 0 {
            self.blit_sheet(c, "side2b.shp", 0, sidebar, end - h);
            y = end;
        }
        self.blit_sheet(c, "side3.shp", 0, sidebar, y);
        self.blit_sheet(c, "addon.shp", 0, sidebar, y + self.art_h("side3.shp", 0));
        for item in self.panel.rail() {
            let enabled = self.panel.active(*item).is_some();
            let rect = layout.rail(*item);
            let (x, y, w, _) = rect;
            let hot = self.panel.prompt.is_none() && enabled && point_in_box(hover, rect);
            let pressed = hot && self.panel.pressed == item.button;
            let frame = usize::from(pressed);
            if let Some(img) = gfx
                .buttons
                .as_ref()
                .and_then(|art| art.frames.get(frame).or_else(|| art.frames.first()))
            {
                c.blit(img, x, y);
            }
            let color = if enabled { INK } else { DISABLED };
            font::label(
                c,
                self.rail_label(item),
                x + 1,
                y + 5 + i32::from(pressed),
                w - 2,
                15,
                true,
                color,
            );
        }
        if let Some(key) = self.panel.hint(hover) {
            font::label(
                c,
                self.panel_text(key, ""),
                left + 10,
                939 - top,
                835.min(width - 62),
                15,
                false,
                INK,
            );
        }
        match self.panel.page {
            PanelPage::Options => {}
            PanelPage::Keyboard => self.panel.keyboard.draw(c, self, gfx, hover),
            PanelPage::Files(mode) => self.draw_files(c, gfx, mode),
            PanelPage::Sound => self.panel.sound.draw(c, self, gfx, hover),
            PanelPage::Abort => font::label(
                c,
                self.control_label("gui:askabortmission", "Abort mission?"),
                left + 116,
                451,
                width - 232,
                16,
                true,
                INK,
            ),
            PanelPage::Briefing => {
                let text = if self.panel.briefing.is_empty() {
                    &self.panel.map_label
                } else {
                    &self.panel.briefing
                };
                font::label_wrap(c, text, 331, 253, 451, 424, 16, INK);
            }
            PanelPage::Diplomacy => self.draw_diplomacy(c, gfx, hover, session),
            PanelPage::Controls => {
                for (y, k, title, v, limit) in [
                    (341, "gui:gamespeed", "Game Speed", speed, SLIDER_MAX_SPEED),
                    (391, "gui:scrollrate", "Scroll Rate", self.panel.scroll, 6),
                ] {
                    let caption = self.control_label(k, title);
                    let width = font::line_width(caption, 16).clamp(0, 118);
                    font::label(c, caption, 449 - width, y, width, 16, false, INK);
                    c.outline(SLIDER_X, y, TRACK_W, 26, TRACK);
                    if let Some(grip) = gfx.grip.as_ref() {
                        let span = (TRACK_W - 4 - grip.w as i32).max(1);
                        let x = SLIDER_X
                            + 2
                            + (span * v.min(limit) as i32 + (limit / 2) as i32) / limit as i32;
                        c.blit(grip, x, y + (26 - grip.h as i32) / 2);
                    }
                    let (key, label) = [
                        ("gui:slowest", "Slowest"),
                        ("gui:slower", "Slower"),
                        ("gui:slow", "Slow"),
                        ("txt_medium", "Medium"),
                        ("gui:fast", "Fast"),
                        ("gui:faster", "Faster"),
                        ("gui:fastest", "Fastest"),
                    ][v.min(6) as usize];
                    let text = if limit == SLIDER_MAX_SPEED && v >= 6 {
                        self.ui.speed_label(v)
                    } else {
                        self.control_label(key, label).to_owned()
                    };
                    font::label(c, &text, 657, y, 150, 16, false, INK);
                }
                for (x, y, k, f, checked, enabled) in [
                    (
                        373,
                        516,
                        "gui:targetlines",
                        "Target Lines",
                        self.panel.lines,
                        true,
                    ),
                    (
                        561,
                        516,
                        "gui:tooltips",
                        "Tooltips",
                        self.panel.tooltips,
                        true,
                    ),
                    (
                        373,
                        546,
                        "gui:showhidden",
                        "Show Hidden",
                        self.panel.show_hidden,
                        true,
                    ),
                ] {
                    gfx.checkbox(c, x, y, checked);
                    font::label(
                        c,
                        self.control_label(k, f),
                        x + 25,
                        y,
                        159,
                        16,
                        false,
                        if enabled { INK } else { TRACK },
                    );
                }
            }
        }
        if let Some(prompt) = &self.panel.prompt {
            prompt.draw(c, self, gfx, hover)
        }
        layout.present(c);
    }
}

impl Graphics {
    fn checkbox(&self, c: &mut Canvas, x: i32, y: i32, checked: bool) {
        if let Some(icon) = self.check[usize::from(checked)].as_ref() {
            c.blit(icon, x, y)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tap(h: &mut Hud, x: i32, y: i32) -> PanelCommand {
        let mut speed = 6;
        h.panel_pointer("down", x, y, &mut speed);
        h.panel_pointer("up", x, y, &mut speed)
    }

    #[test]
    fn browser_fullscreen_is_available_only_in_the_open_options_panel() {
        for touch in [false, true] {
            let mut h = Hud::default();
            if touch {
                h.set_touch_panel(Some(Default::default()));
            }
            h.show_panel(PanelPage::Options);
            assert!(h.browser_fullscreen_rect().is_none());
            h.set_browser_fullscreen(Some(false));
            let (x, y, w, height) = h.browser_fullscreen_rect().unwrap();
            assert_eq!(tap(&mut h, x - 1, y), PanelCommand::None);
            assert_eq!(tap(&mut h, x + w, y), PanelCommand::None);
            assert_eq!(tap(&mut h, x, y), PanelCommand::Click);
            assert_eq!(tap(&mut h, x + w - 1, y + height - 1), PanelCommand::Click);
            assert_eq!(h.rail_label(&BROWSER_FULLSCREEN), "全屏");
            h.ui = Some("en").into();
            h.set_browser_fullscreen(Some(true));
            assert_eq!(h.rail_label(&BROWSER_FULLSCREEN), "Exit Fullscreen");
            h.panel.prompt = Some(files::Prompt::Delete);
            assert!(h.browser_fullscreen_rect().is_none());
            h.show_panel(PanelPage::Abort);
            assert!(h.browser_fullscreen_rect().is_none());
            h.dismiss_panel();
            assert!(h.browser_fullscreen_rect().is_none());
        }
    }

    #[test]
    fn touch_panel_uses_shell_scale_for_hits_and_keeps_slider_capture() {
        let mut h = Hud::default();
        h.set_touch_panel(Some(Default::default()));
        h.show_panel(PanelPage::Options);
        let layout = h.panel.layout;
        let (x, y, w, height) = layout.screen_rect(layout.rail(OPTIONS[0]));
        assert_eq!((w, height), (200, 40));
        assert_eq!(tap(&mut h, RAIL_X + 5, RAIL_START + 5), PanelCommand::None);
        assert_eq!(tap(&mut h, x - 1, y), PanelCommand::None);
        assert_eq!(tap(&mut h, x + w, y), PanelCommand::None);
        assert_eq!(tap(&mut h, x, y), PanelCommand::Click);
        assert_eq!(h.panel.page, PanelPage::Controls);
        let (sx, sy, _, _) = layout.screen_rect(FIELDS[0].0);
        let mut speed = 6;
        h.panel_pointer("down", sx, sy, &mut speed);
        assert_eq!(speed, 0);
        h.panel_pointer("move", x, y, &mut speed);
        assert_eq!(speed, SLIDER_MAX_SPEED);
        h.panel_pointer("up", x, y, &mut speed);
        assert_eq!(h.panel.page, PanelPage::Controls);

        let (bx, by, w, height) = layout.screen_rect(layout.rail(RESUME));
        assert!(bx + w <= CANVAS_W && by + height <= CANVAS_H);
        assert_eq!(tap(&mut h, bx, by), PanelCommand::Click);
        assert_eq!(
            tap(&mut h, bx + w - 1, by + height - 1),
            PanelCommand::Resume
        );
        h.dismiss_panel();
        h.set_touch_panel(None);
        h.show_panel(PanelPage::Options);
        assert_eq!(tap(&mut h, RAIL_X + 5, RAIL_START + 5), PanelCommand::Click);
    }

    fn roster(numbers: impl Iterator<Item = u8>) -> Hud {
        let mut h = Hud::default();
        h.panel.seats = numbers
            .map(|number| Seat {
                side: Setup::side_for_row(usize::from(number - 1)),
                name: None,
                number,
                country: 0,
                team: 0,
            })
            .collect();
        h.show_panel(PanelPage::Diplomacy);
        h
    }

    #[test]
    fn extended_panel_fits_the_field_without_padding_or_overdrawing_the_bar() {
        let mut sheet = Image::new(4, 4, vec![0; 4 * 4 * 4]);
        let source = crate::canvas::as_pixels_mut(&mut sheet.pixels);
        source[5] = [1; 4];
        source[6] = [2; 4];
        source[9] = [3; 4];
        source[10] = [4; 4];
        assert_eq!(
            panel_background(sheet.clone(), false, Layout::default()),
            sheet
        );
        let fitted = panel_background(sheet, true, Layout::default());
        assert_eq!(fitted.w, BATTLE_W as usize);
        assert_eq!(fitted.h, crate::game::BAR_Y0 as usize);
        let pixels = crate::canvas::as_pixels(&fitted.pixels);
        assert_eq!(pixels[0], [1; 4]);
        assert_eq!(pixels[fitted.w - 1], [2; 4]);
        assert_eq!(pixels[pixels.len() - fitted.w], [3; 4]);
        assert_eq!(pixels[pixels.len() - 1], [4; 4]);
    }

    #[test]
    fn paged_diplomacy_pins_player_and_shows_all_active_seats_once() {
        let last = rera21_profiles::seats::SOLO_MAX_SEATS as u8;
        let mut h = roster(1..=last);
        assert_eq!(tap(&mut h, 350, ROSTER_PAGE_Y + 12), PanelCommand::None);
        assert_eq!(tap(&mut h, 650, ROSTER_PAGE_Y + 12), PanelCommand::Click);
        assert_eq!(h.panel.roster.page, 1);
        h.panel_wheel(true);
        let mut seen = Vec::new();
        for _ in 0..=h.panel.last_page() {
            let mut visible = h.panel.roster_rows();
            assert_eq!(visible.next().unwrap().number, 1);
            let peers: Vec<_> = visible.map(|s| s.number).collect();
            assert!(peers.len() <= PEER_ROWS);
            seen.extend(peers);
            h.panel_wheel(false);
        }
        assert!(seen.into_iter().eq(2..=last));
        assert_eq!(tap(&mut h, 650, ROSTER_PAGE_Y + 12), PanelCommand::None);
        assert_eq!(h.dialog_key("Home"), Some(PanelCommand::None));
        assert_eq!(h.panel.roster.page, 0);
        assert_eq!(h.dialog_key("End"), Some(PanelCommand::None));
        assert_eq!(h.panel.roster.page, h.panel.last_page());
    }

    #[test]
    fn diplomacy_lookup_uses_lobby_numbers_even_when_slots_are_closed() {
        let mut h = roster((1..=9).chain([160]));
        for key in ["Digit1", "Numpad6", "Digit0", "Enter"] {
            assert_eq!(h.dialog_key(key), Some(PanelCommand::None));
        }
        assert_eq!(h.panel.roster.highlight, Some(160));
        assert!(h.panel.roster_rows().map(|s| s.number).eq([1, 9, 160]));
        for key in ["Digit1", "Digit0", "Enter"] {
            assert_eq!(h.dialog_key(key), Some(PanelCommand::None));
        }
        assert_eq!(h.panel.roster.highlight, None);
        assert_eq!(h.panel.roster.page, 1);
        assert_eq!(h.dialog_key("Backspace"), Some(PanelCommand::None));
        assert_eq!(h.dialog_key("Enter"), Some(PanelCommand::None));
        assert_eq!(h.panel.roster.highlight, Some(1));
        assert_eq!(h.panel.roster.page, 0);
        let mut sparse = roster([1, 160].into_iter());
        assert!(sparse.panel.numbered());
        sparse.panel.seats[1].team = 20;
        sparse.panel.seats[1].country = 4;
        assert_eq!(sparse.panel.seat_identity(161), Some((160, 20, 4)));
        assert_eq!(sparse.panel.seat_identity(2), None);
        assert_eq!(sparse.panel.seat_identity(160), None);
        sparse.panel_wheel(false);
        assert_eq!(sparse.panel.roster.page, 0);
        let mut compact = roster(1..=COMPACT_ROWS as u8);
        assert_eq!(compact.panel.seat_identity(1), None);
        assert_eq!(compact.dialog_key("Digit1"), None);
        assert_eq!(compact.dialog_key("End"), None);
        assert_eq!(
            tap(&mut compact, 650, ROSTER_PAGE_Y + 12),
            PanelCommand::None
        );
    }

    #[test]
    fn lan_guest_keeps_original_lobby_numbers() {
        let lib = Library::empty(crate::library::ProfileId::Yuri);
        let mut cfg = crate::config::parse_from([], None).unwrap();
        // The projected guest display puts the original twelfth seat first.
        cfg.setup.rows.resize(12, Default::default());
        cfg.setup.lan_local = 11;
        cfg.setup.lan_humans = 1 | (1 << 11);
        cfg.setup.lan_names.resize(12, String::new());
        cfg.setup.lan_names[0] = "Guest".into();
        cfg.setup.lan_names[11] = "Host".into();
        let mut hud = Hud::default();
        hud.configure_panel(&lib, &cfg, None);
        hud.show_panel(PanelPage::Diplomacy);
        let host = Setup::side_for_row(11);
        assert_eq!(hud.lobby_seat_number(0), Some(12));
        assert_eq!(hud.lobby_seat_number(host), Some(1));
        assert_eq!(hud.skirmish_player_name(0), "Guest");
        assert_eq!(hud.skirmish_player_name(host), "Host");
        assert_eq!(hud.skirmish_player_name(1), "Computer");
        assert!(hud.panel.roster_rows().map(|s| s.number).eq([12, 2, 1]));
        for key in ["Digit1", "Enter"] {
            assert_eq!(hud.dialog_key(key), Some(PanelCommand::None));
        }
        assert_eq!(hud.panel.roster.highlight, Some(1));
        let mut colors = [None; rera21_profiles::seats::SIDE_SLOTS];
        colors[0] = Some(0);
        colors[host as usize] = Some(2);
        hud.set_seat_colors(colors);
        assert_eq!(hud.defeat_message(0), "#012 Guest has been defeated!");
        assert_eq!(hud.defeat_message(host), "#001 Host has been defeated!");
    }

    #[test]
    fn defeat_message_distinguishes_computers_by_lobby_slot() {
        let mut h = Hud::default();
        h.panel.local_name = "Test Pilot".into();
        let mut colors = [None; rera21_profiles::seats::SIDE_SLOTS];
        colors[0] = Some(0);
        colors[1] = Some(1);
        h.set_seat_colors(colors);
        assert_eq!(h.defeat_message(1), "Computer has been defeated!");
        colors[4] = Some(2);
        h.set_seat_colors(colors);
        assert_eq!(h.defeat_message(1), "#002 Computer has been defeated!");
        assert_eq!(h.defeat_message(4), "#003 Computer has been defeated!");
        assert_eq!(h.defeat_message(0), "Test Pilot has been defeated!");
    }

    #[test]
    fn extended_host_speed_survives_control_panel_navigation() {
        let mut h = Hud::default();
        let mut speed = 9;
        h.show_panel(PanelPage::Options);
        assert_eq!(
            h.panel.hint((1182, 238)),
            Some("stt:igsingleoptbuttoncontrols")
        );
        h.panel_pointer("down", 1182, 238, &mut speed);
        h.panel_pointer("up", 1182, 238, &mut speed);
        h.panel_pointer("move", 650, 350, &mut speed);
        assert_eq!(speed, 9);
        for step in 0..=9 {
            let x = 462 + step * 20;
            h.panel_pointer("down", x, 350, &mut speed);
            h.panel_pointer("up", x, 350, &mut speed);
            assert_eq!(speed, step as u32);
        }
    }

    #[test]
    fn diplomacy_and_briefing_share_only_the_return_command() {
        let mut h = Hud::default();
        assert_eq!(h.briefing_page(), PanelPage::Diplomacy);
        h.show_panel(h.briefing_page());
        assert_eq!(tap(&mut h, 587, 329), PanelCommand::None);
        assert_eq!(tap(&mut h, 1190, 914), PanelCommand::Resume);
        h.panel.campaign = true;
        h.show_panel(h.briefing_page());
        assert_eq!(h.panel.page, PanelPage::Briefing);
        assert_eq!(tap(&mut h, 1190, 914), PanelCommand::Resume);
    }

    #[test]
    fn departure_requires_a_complete_click_in_the_confirmation_page() {
        let mut h = Hud::default();
        let mut speed = 6;
        h.show_panel(PanelPage::Options);
        for y in [260, 310] {
            assert_eq!(tap(&mut h, 1189, y), PanelCommand::None);
        }
        assert_eq!(h.panel.page, PanelPage::Options);
        h.panel_pointer("down", 1190, 340, &mut speed);
        assert_eq!(
            h.panel_pointer("up", 1190, 233, &mut speed),
            PanelCommand::None
        );
        assert_eq!(h.panel.page, PanelPage::Options);
        assert_eq!(tap(&mut h, 1190, 340), PanelCommand::Click);
        assert_eq!(h.panel.page, PanelPage::Abort);
        assert_eq!(tap(&mut h, 1190, 261), PanelCommand::None);
        assert!(h.panel_back());
        assert_eq!(h.panel.page, PanelPage::Options);
        h.panel.campaign = true;
        tap(&mut h, 1190, 340);
        assert_eq!(tap(&mut h, 1190, 261), PanelCommand::Restart);
        h.panel_pointer("down", 1190, 233, &mut speed);
        h.cancel_panel_press();
        assert_eq!(
            h.panel_pointer("up", 1190, 233, &mut speed),
            PanelCommand::None
        );
        assert_eq!(tap(&mut h, 1190, 233), PanelCommand::Leave);
    }

    #[test]
    fn slider_capture_and_nested_back_do_not_affect_an_order() {
        let mut h = Hud::default();
        let mut speed = 6;
        h.show_panel(PanelPage::Controls);
        h.panel_pointer("down", 470, 353, &mut speed);
        h.panel_pointer("move", 900, 610, &mut speed);
        assert_eq!(speed, SLIDER_MAX_SPEED);
        assert_eq!(
            h.panel_pointer("up", 1180, 915, &mut speed),
            PanelCommand::None
        );
        assert_eq!(h.panel.page, PanelPage::Controls);
        assert_eq!(tap(&mut h, 380, 525), PanelCommand::Lines(false));
        assert_eq!(tap(&mut h, 572, 525), PanelCommand::ToggleTips);
        assert!(!h.panel.tooltips);
        assert!(h.show_hidden());
        assert_eq!(tap(&mut h, 380, 554), PanelCommand::ShowHidden(false));
        assert!(!h.show_hidden());
        assert_eq!(tap(&mut h, 380, 554), PanelCommand::ShowHidden(true));
        assert!(h.show_hidden());
        assert_eq!(tap(&mut h, 1184, 265), PanelCommand::OpenKeys);
        assert!(h.panel_back());
        assert_eq!(h.panel.page, PanelPage::Controls);
        assert!(h.panel_back());
        assert_eq!(h.panel.page, PanelPage::Options);
        assert!(!h.panel_back());
    }

    #[test]
    fn keyboard_changes_are_staged_until_assigned_and_reset_requires_confirmation() {
        let mut h = Hud::default();
        let chord = Chord::script("Ctrl+KeyJ").unwrap();
        h.show_panel(PanelPage::Keyboard);
        h.load_keyboard(vec![(Command::NextObject, None)], None);
        assert!(h.panel_chord(chord));
        assert_eq!(tap(&mut h, 600, 591), PanelCommand::None);
        tap(&mut h, 630, 317);
        assert!(h.panel_chord(chord));
        assert_eq!(
            tap(&mut h, 600, 591),
            PanelCommand::Assign(Command::NextObject, Some(chord))
        );
        assert_eq!(tap(&mut h, 610, 645), PanelCommand::None);
        assert!(h.panel_back());
        assert_eq!(h.panel.page, PanelPage::Keyboard);
        assert_eq!(tap(&mut h, 610, 645), PanelCommand::None);
        assert_eq!(tap(&mut h, 410, 604), PanelCommand::Reset);
        h.dismiss_panel();
        assert!(!h.panel_chord(chord));
    }
}
