//! Skirmish setup form for the left 632×600 logical menu region.
//!
//! Loads player-local PCX chrome (flags, checkboxes, track grip, arrow) and
//! writes every interaction into the shared [`Config`].

mod roster;

use super::dialogs::{Name, Rect, contains};
use crate::canvas::{Canvas, Image};
use crate::config::{
    Config, Seat, Setup, country_display_index, country_dropdown_len, country_from_dropdown,
    faction_for_country,
};
use crate::library::Library;
use crate::seat_color::RANDOM_COLOR;
use rera21_assets::ini::Ini;
use rera21_assets::pal::{Palette, Pcx};
use rera21_assets::shp::Shp;
use rera21_match::rules::{MpDialog, Sections};
use rera21_profiles::seats::{CLASSIC_COLORS, COMPACT_ROWS, SOLO_MAX_SEATS, team_limit};
use std::collections::HashMap;

const PANEL_RIGHT: i32 = 632;
const HEADER_Y: i32 = 35;
const ROW0_Y: i32 = 57;
const ROW_H: i32 = 26;

const COL_PLAYER: (i32, i32) = (56, 211);
pub(super) const NAME_RECT: Rect = (COL_PLAYER.0, ROW0_Y, COL_PLAYER.1 - COL_PLAYER.0 + 1, ROW_H);
const COL_FLAG: (i32, i32) = (227, 272);
const COL_COUNTRY: (i32, i32) = (284, 405);
const COL_COLOR: (i32, i32) = (421, 468);
const COL_START: (i32, i32) = (484, 525);
const COL_TEAM: (i32, i32) = (544, 585);

const HEADERS: &[(i32, &str)] = &[
    (56, "玩家"),
    (284, "陣營"),
    (421, "顏色"),
    (485, "位置"),
    (544, "小隊"),
];

pub(crate) const FLAG_FILES: &[&str] = &[
    "usai.pcx", "frai.pcx", "geri.pcx", "gbri.pcx", "rusi.pcx", "lati.pcx", "djbi.pcx", "arbi.pcx",
    "japi.pcx", "yrii.pcx", "rani.pcx",
];

pub(crate) const COUNTRY_NAMES: &[&str] = &[
    "美國",
    "法國",
    "德國",
    "英國",
    "蘇俄",
    "古巴",
    "利比亞",
    "伊拉克",
    "韓國",
    "尤里",
    "???",
];

pub(super) const CPU_LABELS: &[&str] = &["開放", "簡單的敵人", "中等", "困難"];

const FLAG_LABELS: &[&str] = &[
    "快速遊戲",
    "基地重新部署",
    "升級工具箱",
    "超級武器",
    "於盟友建造場旁建造",
];

/// Checkbox top-left corners: four on the left column, ally-build at (301,371).
const CHECK_POS: [(i32, i32); 5] = [(71, 287), (71, 315), (71, 343), (71, 371), (301, 371)];
const CHECK_SIZE: i32 = 18;
const FLAG_LABEL_W: i32 = 200;
const ALLY_LABEL_W: i32 = 300;

const SLIDER_X0: i32 = 401;
const SLIDER_X1: i32 = 481;
/// Inclusive track width so both end pixels (401 and 481) are hittable / drawable.
const SLIDER_TRACK_W: i32 = SLIDER_X1 - SLIDER_X0 + 1;
const SLIDER_H: i32 = 24;
/// Grip right edge must not pass this x.
const SLIDER_GRIP_RIGHT: i32 = 480;
const SLIDER_YS: [i32; 3] = [298, 325, 352];
const SLIDER_VALUE_X0: i32 = 482;
const SLIDER_VALUE_X1: i32 = 532;
const SLIDER_LABEL_X: i32 = 300;
const SLIDER_LABELS: &[&str] = &["遊戲速度", "資金", "部隊數"];
const SLIDER_LABEL_W: i32 = 96;

const ARROW_BTN_W: i32 = 20;
const ARROW_BTN_H: i32 = 22;
/// Dropdown lists stay above the checkbox / slider block.
const DROP_FLOOR: i32 = 287;

const BORDER: [u8; 4] = [140, 200, 230, 255];
use super::YELLOW;
const FILL: [u8; 4] = [12, 20, 36, 220];
const FILL_HOT: [u8; 4] = [28, 44, 72, 230];
const DROP_BG: [u8; 4] = [8, 14, 28, 245];
const RED_ARROW: [u8; 4] = [220, 24, 24, 255];
const VALUE_BG: [u8; 4] = [8, 0, 0, 255];
const VALUE_EDGE: [u8; 4] = [180, 24, 24, 255];
const TEXT_SIZE: u32 = 14;
const VALUE_SIZE: u32 = 12;
const HEADER_SIZE: u32 = 14;
const DROP_ITEM_H: i32 = 18;
const COLOR_ITEM_H: i32 = 23;

// Lobby swatches are flat UI colors. Keep the saved seat ids (blue first)
// separate from their menu order (gold first) and the shaded unit palettes.
const COLOR_ORDER: [u8; CLASSIC_COLORS] = [3, 1, 0, 2, 4, 6, 5, 7];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Field {
    Cpu,
    Country,
    Color,
    Start,
    Team,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SliderKind {
    Speed,
    Credits,
    Units,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OpenDrop {
    pub(super) row: usize,
    pub(super) field: Field,
}

const DIALOG: &str = "MultiplayerDialogSettings";

pub(super) fn profile_rules(lib: &Library) -> Option<Ini> {
    // Use the first usable rules file for this profile, even if it omits the dialog.
    lib.rules_ini_names().iter().find_map(|name| {
        let ini = Ini::parse(&lib.read(name).ok()?).ok()?;
        let populated = ini.names().next().is_some();
        populated.then_some(ini)
    })
}

pub(super) fn map_dialog(bytes: &[u8]) -> Option<Vec<(String, String)>> {
    // Most maps have no overrides. Only parse a matching INI while its preview
    // bytes are already available, and retain just the dialog section.
    if !bytes.split(|&b| b == b'[').skip(1).any(|section| {
        section
            .get(..DIALOG.len())
            .is_some_and(|name| name.eq_ignore_ascii_case(DIALOG.as_bytes()))
    }) {
        return None;
    }
    Some(Ini::parse(bytes).ok()?.section(DIALOG)?.to_vec())
}

fn dialog_rules(base: Option<&[(String, String)]>, overlay: &[(String, String)]) -> MpDialog {
    // Missing keys retain the classic menu settings. Explicit zero units is valid.
    let mut rows = vec![
        ("UnitCount".into(), Setup::default().unit_count.to_string()),
        ("MoneyIncrement".into(), "1000".into()),
    ];
    if let Some(base) = base {
        // The match overlays existing rule sections, with the last key winning.
        rows.extend_from_slice(base);
        rows.extend_from_slice(overlay);
    }
    let mut mp = MpDialog::from_sections(&Sections::from([(DIALOG.to_owned(), rows)]));
    mp.max_money = mp.max_money.max(mp.min_money);
    mp.max_unit_count = mp.max_unit_count.max(mp.min_unit_count);
    mp.money_increment = mp.money_increment.max(1);
    mp
}

/// Resolve localized labels once for the lobby and its loading screen.
pub(super) struct SeatDisplay {
    pub(super) palette: crate::art::SeatPalette,
    countries: [String; super::loading::COUNTRY_KEYS.len()],
}

impl SeatDisplay {
    pub(super) fn new(rules: &Ini, csf: &HashMap<String, String>) -> Self {
        Self {
            palette: crate::art::SeatPalette::resolve(rules),
            countries: std::array::from_fn(|i| super::country_name(rules, csf, i).to_owned()),
        }
    }

    pub(super) fn country(&self, index: usize) -> &str {
        self.countries.get(index).map_or("???", String::as_str)
    }
}

/// Interactive skirmish seat / option panel (left 632 px).
pub struct Panel {
    pub(super) room: Option<crate::lan::Room>,
    english_room: bool,
    pub(super) local_name: String,
    pub flags: [Option<Image>; 11],
    pub check_on: Option<Image>,
    pub check_off: Option<Image>,
    pub grip: Option<Image>,
    /// Resting down-arrow chrome (`dnarrowr.pcx`), ~20×22.
    pub arrow: Option<Image>,
    /// Pressed down-arrow chrome (`dnarrowp.pcx`).
    pub arrow_press: Option<Image>,
    pub(super) open: Option<OpenDrop>,
    pub(super) drag: Option<SliderKind>,
    pub(super) name: Option<Name>,
    base_dialog: Option<Vec<(String, String)>>,
    pub(super) seats: SeatDisplay,
    dialog: MpDialog,
    roster: roster::Roster,
}

impl Panel {
    #[cfg(test)]
    pub fn new(lib: &Library) -> Self {
        Self::with_csf(lib, &super::load_csf(lib, lib.profile().name()))
    }

    /// Decode local PCX/SHP chrome used by the skirmish form.
    pub(super) fn with_csf(lib: &Library, csf: &HashMap<String, String>) -> Self {
        let mut flags: [Option<Image>; 11] = Default::default();
        for (i, name) in FLAG_FILES.iter().enumerate() {
            flags[i] = load_pcx(lib, name);
        }
        let arrow = load_pcx(lib, "dnarrowr.pcx")
            .or_else(|| load_shp_frame(lib, "dnarrow.shp", "shell.pal", 0))
            .or_else(|| Some(make_red_arrow()));
        let arrow_press = load_pcx(lib, "dnarrowp.pcx").or_else(|| arrow.clone());
        let rules = profile_rules(lib).unwrap_or_default();
        let base_dialog = rules.section(DIALOG).map(<[_]>::to_vec);
        Self {
            room: None,
            english_room: false,
            local_name: lib.local_player_name().to_owned(),
            roster: Default::default(),
            seats: SeatDisplay::new(&rules, csf),
            dialog: dialog_rules(base_dialog.as_deref(), &[]),
            base_dialog,
            flags,
            check_on: load_pcx(lib, "cce_i.pcx"),
            check_off: load_pcx(lib, "cue_i.pcx"),
            grip: load_pcx(lib, "trakgrip.pcx"),
            arrow,
            arrow_press,
            open: None,
            drag: None,
            name: None,
        }
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(super) fn sync_room(
        &mut self,
        overlay: &[(String, String)],
        reset: bool,
        room: &crate::lan::Room,
        english: bool,
    ) {
        self.dialog = dialog_rules(self.base_dialog.as_deref(), overlay);
        self.english_room = english;
        self.roster
            .sync_room(reset, room.local, room.setup.lan_humans);
    }

    fn host(&self) -> bool {
        self.room.as_ref().is_none_or(|room| room.local == 0)
    }

    fn can_edit(&self, row: usize) -> bool {
        let Some(room) = &self.room else { return true };
        match room.players.iter().find(|p| p.row == row) {
            Some(player) => room.local == row && (row == 0 || !player.ready),
            None => room.local == 0,
        }
    }

    pub(super) fn prepare(&mut self, cfg: &mut Config, overlay: &[(String, String)]) {
        self.roster = Default::default();
        self.dialog = dialog_rules(self.base_dialog.as_deref(), overlay);
        let mp = &self.dialog;
        let setup = &mut cfg.setup;
        if !setup.skirmish_sliders_initialized {
            let initial = Setup::default();
            if setup.credits == initial.credits {
                setup.credits = mp.money;
            }
            if setup.unit_count == initial.unit_count {
                setup.unit_count = mp.unit_count;
            }
            setup.skirmish_sliders_initialized = true;
        }
        setup.credits = setup.credits.clamp(mp.min_money, mp.max_money);
        setup.unit_count = setup.unit_count.clamp(mp.min_unit_count, mp.max_unit_count);
    }

    pub(super) fn draw_checkbox(&self, c: &mut Canvas, cx: i32, cy: i32, on: bool) {
        let img = if on {
            self.check_on.as_ref()
        } else {
            self.check_off.as_ref()
        };
        if let Some(img) = img {
            blit_fit(c, img, cx, cy, CHECK_SIZE, CHECK_SIZE);
        } else {
            c.outline(cx, cy, CHECK_SIZE, CHECK_SIZE, BORDER);
            if on {
                c.rect(cx + 3, cy + 3, CHECK_SIZE - 6, CHECK_SIZE - 6, YELLOW);
            }
        }
    }

    /// Paint headers, seats, flags, checkboxes, and sliders into an 800×600 canvas.
    pub fn draw(&mut self, c: &mut Canvas, cfg: &Config, players: usize, hover: (i32, i32)) {
        let n = seat_count(players).min(cfg.setup.rows.len());
        let english = cfg
            .lobby_launch
            .ui
            .english_or(self.room.is_some() && self.english_room);
        for (index, &(x, title)) in HEADERS.iter().enumerate() {
            let title = if english {
                ["Player", "Country", "Color", "Start", "Team"][index]
            } else {
                title
            };
            super::font::label(c, title, x, HEADER_Y, 80, HEADER_SIZE, false, YELLOW);
        }

        if n > COMPACT_ROWS {
            self.roster.preview_colors(&cfg.setup, n);
            if self.room.is_some() {
                self.roster.draw_pages(c, n, hover, english);
            } else {
                self.roster.draw(c, &cfg.setup.rows[..n], hover);
            }
        }
        for row in self.roster.visible(n) {
            let seat = cfg.setup.rows[row];
            let y = row_y(row);
            let active = cfg.setup.occupied(row);
            let player = self
                .room
                .as_ref()
                .and_then(|r| r.players.iter().find(|p| p.row == row));
            let editable = self.can_edit(row);
            let hover = if editable { hover } else { (-1, -1) };
            draw_cell_border(c, COL_PLAYER.0, y, COL_PLAYER.1 - COL_PLAYER.0 + 1, ROW_H);
            draw_cell_border(c, COL_FLAG.0, y, COL_FLAG.1 - COL_FLAG.0 + 1, ROW_H);
            draw_cell_border(
                c,
                COL_COUNTRY.0,
                y,
                COL_COUNTRY.1 - COL_COUNTRY.0 + 1,
                ROW_H,
            );
            draw_cell_border(c, COL_COLOR.0, y, COL_COLOR.1 - COL_COLOR.0 + 1, ROW_H);
            draw_cell_border(c, COL_START.0, y, COL_START.1 - COL_START.0 + 1, ROW_H);
            draw_cell_border(c, COL_TEAM.0, y, COL_TEAM.1 - COL_TEAM.0 + 1, ROW_H);

            if let Some(player) = player {
                let (badge, color) = match (player.row, player.ready) {
                    (0, _) => (if english { "Host" } else { "房主" }, YELLOW),
                    (_, true) => (
                        if english { "Ready" } else { "已准备" },
                        [113, 250, 126, 255],
                    ),
                    _ => (if english { "Wait" } else { "等待" }, super::dialogs::TRACK),
                };
                if self.room.as_ref().is_some_and(|r| r.local == row) {
                    c.rect(
                        COL_PLAYER.0 + 1,
                        y + 1,
                        COL_PLAYER.1 - COL_PLAYER.0 - 1,
                        ROW_H - 2,
                        [113, 16, 13, 255],
                    );
                }
                super::font::label(
                    c,
                    &player.name,
                    COL_PLAYER.0 + 4,
                    y + 5,
                    101,
                    TEXT_SIZE,
                    false,
                    YELLOW,
                );
                super::font::label(c, badge, COL_PLAYER.0 + 105, y + 6, 48, 12, true, color);
            } else if row == 0
                && let Some(name) = &self.name
            {
                name.draw(c);
            } else {
                let player_text = if row == 0 {
                    self.local_name.as_str()
                } else {
                    Self::cpu_label(seat.cpu.min(3) as usize, english)
                };
                fill_if_hot(c, COL_PLAYER, y, hover, self.open_is(row, Field::Cpu));
                super::font::label(
                    c,
                    player_text,
                    COL_PLAYER.0 + 4,
                    y + 5,
                    COL_PLAYER.1 - COL_PLAYER.0 - 18,
                    TEXT_SIZE,
                    false,
                    YELLOW,
                );
            }

            if active {
                let flag_idx = country_display_index(cfg.profile.as_str(), seat.country);
                if let Some(img) = self.flags[flag_idx].as_ref() {
                    blit_fit(
                        c,
                        img,
                        COL_FLAG.0 + 1,
                        y + 1,
                        COL_FLAG.1 - COL_FLAG.0 - 1,
                        ROW_H - 2,
                    );
                }
                let country = self.seats.country(flag_idx);
                fill_if_hot(c, COL_COUNTRY, y, hover, self.open_is(row, Field::Country));
                super::font::label(
                    c,
                    country,
                    COL_COUNTRY.0 + 4,
                    y + 5,
                    COL_COUNTRY.1 - COL_COUNTRY.0 - ARROW_BTN_W - 2,
                    TEXT_SIZE,
                    false,
                    YELLOW,
                );
            }

            if active {
                fill_if_hot(c, COL_COLOR, y, hover, self.open_is(row, Field::Color));
                draw_color_swatch(
                    c,
                    if n > COMPACT_ROWS {
                        self.roster.color(row)
                    } else {
                        seat.color
                    },
                    COL_COLOR.0 + 4,
                    y + 3,
                    COL_COLOR.1 - COL_COLOR.0 + 1 - ARROW_BTN_W - 8,
                    ROW_H - 6,
                );
                if n > COMPACT_ROWS && seat.color == RANDOM_COLOR {
                    c.rect(COL_COLOR.0 + 14, y + 10, 12, 13, VALUE_BG);
                    super::font::label(c, "?", COL_COLOR.0 + 14, y + 10, 12, 12, true, YELLOW);
                }
            }

            if active {
                fill_if_hot(c, COL_START, y, hover, self.open_is(row, Field::Start));
                let start_txt = seat_number(seat.start, "???");
                super::font::label(
                    c,
                    start_txt,
                    COL_START.0 + 2,
                    y + if seat.start >= 100 { 7 } else { 5 },
                    COL_START.1 - COL_START.0 - ARROW_BTN_W,
                    if seat.start >= 100 { 10 } else { TEXT_SIZE },
                    true,
                    YELLOW,
                );
            }

            if active {
                fill_if_hot(c, COL_TEAM, y, hover, self.open_is(row, Field::Team));
                let team_txt = seat_number(seat.team, "-");
                super::font::label(
                    c,
                    team_txt,
                    COL_TEAM.0 + 2,
                    y + 5,
                    COL_TEAM.1 - COL_TEAM.0 - ARROW_BTN_W,
                    TEXT_SIZE,
                    true,
                    YELLOW,
                );
            }
            if editable {
                for field in [
                    Field::Cpu,
                    Field::Country,
                    Field::Color,
                    Field::Start,
                    Field::Team,
                ] {
                    let show = if field == Field::Cpu {
                        row > 0 && player.is_none()
                    } else {
                        active
                    };
                    if show {
                        blit_arrow_btn(
                            c,
                            self.arrow.as_ref(),
                            self.arrow_press.as_ref(),
                            field_col(field).1 - ARROW_BTN_W + 1,
                            y + (ROW_H - ARROW_BTN_H) / 2,
                            self.open_is(row, field),
                        );
                    }
                }
            }
        }

        for (i, &(cx, cy)) in CHECK_POS.iter().enumerate() {
            self.draw_checkbox(c, cx, cy, cfg.setup.flags[i]);
            let label_w = if i == 4 { ALLY_LABEL_W } else { FLAG_LABEL_W };
            super::font::label(
                c,
                if english {
                    [
                        "Short Game",
                        "MCV Redeploy",
                        "Crates",
                        "Superweapons",
                        "Build off Allies",
                    ][i]
                } else {
                    FLAG_LABELS[i]
                },
                cx + CHECK_SIZE + 6,
                cy + 1,
                label_w,
                TEXT_SIZE,
                false,
                YELLOW,
            );
        }

        for (i, &cy) in SLIDER_YS.iter().enumerate() {
            let track_y = cy - SLIDER_H / 2;
            super::font::label(
                c,
                if english {
                    ["Game Speed", "Credits", "Unit Count"][i]
                } else {
                    SLIDER_LABELS[i]
                },
                SLIDER_LABEL_X,
                track_y + 4,
                SLIDER_LABEL_W,
                TEXT_SIZE,
                false,
                YELLOW,
            );
            c.outline(SLIDER_X0, track_y, SLIDER_TRACK_W, SLIDER_H, BORDER);
            let (value, t) = match i {
                0 => (cfg.speed, cfg.speed as f32 / super::MAX_SPEED as f32),
                1 => (
                    cfg.setup.credits,
                    slider_position(
                        cfg.setup.credits,
                        self.dialog.min_money,
                        self.dialog.max_money,
                    ),
                ),
                _ => (
                    cfg.setup.unit_count,
                    slider_position(
                        cfg.setup.unit_count,
                        self.dialog.min_unit_count,
                        self.dialog.max_unit_count,
                    ),
                ),
            };
            let gw = self.grip.as_ref().map(|g| g.w as i32).unwrap_or(10);
            let gx = slider_grip_x(t.clamp(0.0, 1.0), gw);
            if let Some(grip) = self.grip.as_ref() {
                let gh = grip.h as i32;
                c.blit(grip, gx - gw / 2, cy - gh / 2);
            } else {
                c.rect(gx - 5, cy - 6, 10, 12, YELLOW);
                c.outline(gx - 5, cy - 6, 10, 12, BORDER);
            }
            let label = if english && i == 0 && value == super::MAX_SPEED {
                "Max".to_owned()
            } else if i == 0 {
                crate::config::speed_label(value)
            } else {
                value.to_string()
            };
            let vw = (SLIDER_VALUE_X1 - SLIDER_VALUE_X0)
                .max(super::font::line_width(&label, VALUE_SIZE) + 2);
            c.rect(SLIDER_VALUE_X0, track_y, vw, SLIDER_H, VALUE_BG);
            c.outline(SLIDER_VALUE_X0, track_y, vw, SLIDER_H, VALUE_EDGE);
            super::font::label(
                c,
                &label,
                SLIDER_VALUE_X0 + 1,
                track_y + 4,
                vw - 2,
                VALUE_SIZE,
                true,
                YELLOW,
            );
        }

        if let Some(open) = self
            .open
            .filter(|drop| self.roster.visible(n).contains(&drop.row))
        {
            if let Some(picker) = self.roster.picker_grid(open, n) {
                picker.draw(c, &cfg.setup.rows[..n], hover, &self.roster.locked);
            } else {
                self.draw_dropdown(c, cfg, n, open, hover);
            }
        }
    }

    /// Handle `move` / `down` / `up` / `right` in 800-space. Returns whether consumed.
    pub fn pointer(
        &mut self,
        action: &str,
        x: i32,
        y: i32,
        cfg: &mut Config,
        players: usize,
    ) -> bool {
        let n = seat_count(players).min(cfg.setup.rows.len());
        match action {
            "right" => {
                if self.open.is_some() {
                    self.open = None;
                    return true;
                }
                false
            }
            "up" => self.drag.take().is_some(),
            "move" => {
                if let Some(kind) = self.drag {
                    apply_slider(cfg, &self.dialog, kind, x);
                    return true;
                }
                false
            }
            "down" => self.pointer_down(x, y, cfg, n),
            _ => false,
        }
    }

    /// Clear temporary input state when leaving the form.
    pub fn close(&mut self) {
        self.open = None;
        self.drag = None;
        self.name = None;
    }

    fn pointer_down(&mut self, x: i32, y: i32, cfg: &mut Config, n: usize) -> bool {
        if !(0..PANEL_RIGHT).contains(&x) {
            if self.open.take().is_some() {
                return true;
            }
            return false;
        }

        if let Some(open) = self.open {
            if !self.roster.visible(n).contains(&open.row) {
                self.open = None;
                return true;
            }
            if let Some(picker) = self.roster.picker_grid(open, n) {
                self.pick_cell(picker, cfg, (x, y));
                return true;
            }
            if let Some(choice) = open.list(cfg, n).hit(x, y) {
                self.roster.invalidate_undo();
                apply_dropdown(cfg, open, choice, n);
                self.open = None;
                return true;
            }
            // Pressing the active field dismisses the list without reopening it.
            self.open = None;
            if hit_col(x, y, field_col(open.field), row_y(open.row)) {
                return true;
            }
        }

        if n > COMPACT_ROWS && self.roster.press((x, y), &mut cfg.setup.rows[..n]) {
            return true;
        }

        if n > COMPACT_ROWS && self.roster.protected_at((x, y), n) {
            return true;
        }

        if self.room.is_none() && self.roster.visible(n).start == 0 && contains((x, y), NAME_RECT) {
            if let Some(name) = &mut self.name {
                name.click(x);
            } else {
                let mut name = Name::new(NAME_RECT, TEXT_SIZE, None);
                name.select_initial(&self.local_name);
                self.name = Some(name);
            }
            return true;
        }

        if !self.host() && y >= DROP_FLOOR {
            return true;
        }
        for (i, &(cx, cy)) in CHECK_POS.iter().enumerate() {
            if self.host() && hit(x, y, cx, cy, CHECK_SIZE, CHECK_SIZE) {
                cfg.setup.flags[i] = !cfg.setup.flags[i];
                return true;
            }
        }

        for (i, &cy) in SLIDER_YS.iter().enumerate() {
            let track_y = cy - SLIDER_H / 2;
            if self.host() && hit(x, y, SLIDER_X0, track_y, SLIDER_TRACK_W, SLIDER_H) {
                let kind = match i {
                    0 => SliderKind::Speed,
                    1 => SliderKind::Credits,
                    _ => SliderKind::Units,
                };
                apply_slider(cfg, &self.dialog, kind, x);
                self.drag = Some(kind);
                return true;
            }
        }

        for row in self.roster.visible(n) {
            let seat = cfg.setup.rows[row];
            let ry = row_y(row);
            if !self.can_edit(row) {
                continue;
            }
            let is_human = human(cfg.setup.lan_humans, row);
            let active = cfg.setup.occupied(row);

            if row > 0 && !is_human && hit_col(x, y, COL_PLAYER, ry) {
                self.open = Some(OpenDrop {
                    row,
                    field: Field::Cpu,
                });
                return true;
            }
            if active && hit_col(x, y, COL_COUNTRY, ry) {
                self.open = Some(OpenDrop {
                    row,
                    field: Field::Country,
                });
                return true;
            }
            if active && hit_col(x, y, COL_COLOR, ry) {
                self.roster.reveal_color(seat.color);
                self.open = Some(OpenDrop {
                    row,
                    field: Field::Color,
                });
                return true;
            }
            if active && hit_col(x, y, COL_START, ry) {
                self.open = Some(OpenDrop {
                    row,
                    field: Field::Start,
                });
                return true;
            }
            if active && hit_col(x, y, COL_TEAM, ry) {
                self.open = Some(OpenDrop {
                    row,
                    field: Field::Team,
                });
                return true;
            }
        }

        // Consume leftover clicks inside the left panel so they do not fall through.
        x < PANEL_RIGHT
    }

    pub(super) fn cpu_label(index: usize, english: bool) -> &'static str {
        if english {
            ["Open", "Easy AI", "Medium AI", "Hard AI"][index]
        } else {
            CPU_LABELS[index]
        }
    }

    fn open_is(&self, row: usize, field: Field) -> bool {
        self.open == Some(OpenDrop { row, field })
    }

    fn draw_dropdown(
        &self,
        c: &mut Canvas,
        cfg: &Config,
        n: usize,
        open: OpenDrop,
        hover: (i32, i32),
    ) {
        let list = open.list(cfg, n);
        let (x0, y0, w, h) = list.bounds;
        c.labels.cover(x0, y0, w, h, c.w as i32);
        c.rect(x0, y0, w, h, DROP_BG);
        if open.field != Field::Color {
            c.outline(x0, y0, w, h, BORDER);
        }
        let country_n = country_dropdown_len(cfg.profile.as_str());
        let hovered = list.hit(hover.0, hover.1);
        for (pos, i) in list.items().enumerate() {
            let iy = y0 + pos as i32 * list.item_h;
            if open.field != Field::Color && hovered == Some(i) {
                c.rect(x0 + 1, iy + 1, w - 2, DROP_ITEM_H - 2, FILL_HOT);
            }
            match open.field {
                Field::Cpu => {
                    super::font::label(
                        c,
                        Self::cpu_label(
                            i,
                            cfg.lobby_launch
                                .ui
                                .english_or(self.room.is_some() && self.english_room),
                        ),
                        x0 + 4,
                        iy + 2,
                        w - 8,
                        TEXT_SIZE,
                        false,
                        YELLOW,
                    );
                }
                Field::Country => {
                    // Last row is always random chrome; earlier rows stay in-pool.
                    let show = if i + 1 >= country_n { 10 } else { i };
                    if let Some(img) = self.flags.get(show).and_then(|f| f.as_ref()) {
                        blit_fit(c, img, x0 + 2, iy + 1, 20, DROP_ITEM_H - 2);
                    }
                    super::font::label(
                        c,
                        self.seats.country(show),
                        x0 + 26,
                        iy + 2,
                        w - 30,
                        TEXT_SIZE,
                        false,
                        YELLOW,
                    );
                }
                Field::Color => {
                    if hovered.unwrap_or(cfg.setup.rows[open.row].color as usize) == i {
                        c.rect(x0 + 2, iy, w - 4, list.item_h, [255, 0, 0, 255]);
                    }
                    draw_color_swatch(c, i as u8, x0 + 4, iy + 2, w - 8, list.item_h - 4);
                }
                Field::Start => {
                    let text = seat_number(i as u8, "???");
                    super::font::label(c, text, x0 + 2, iy + 2, w - 4, TEXT_SIZE, true, YELLOW);
                }
                Field::Team => {
                    let text = seat_number(i as u8, "-");
                    super::font::label(c, text, x0 + 2, iy + 2, w - 4, TEXT_SIZE, true, YELLOW);
                }
            }
        }
    }
}

fn seat_count(players: usize) -> usize {
    players.clamp(2, SOLO_MAX_SEATS)
}

fn row_y(row: usize) -> i32 {
    ROW0_Y + (row % COMPACT_ROWS) as i32 * ROW_H
}

pub(super) fn human(mask: u32, row: usize) -> bool {
    row < u32::BITS as usize && mask & (1 << row) != 0
}

fn seat_active(row: usize, seat: Seat) -> bool {
    row == 0 || seat.cpu > 0
}

fn field_col(field: Field) -> (i32, i32) {
    match field {
        Field::Cpu => COL_PLAYER,
        Field::Country => COL_COUNTRY,
        Field::Color => COL_COLOR,
        Field::Start => COL_START,
        Field::Team => COL_TEAM,
    }
}

/// Drawing and hit testing both use the same row-to-value mapping.
struct DropList {
    bounds: Rect,
    item_h: i32,
    colors: Option<[u8; COLOR_ORDER.len() + 1]>,
}

impl OpenDrop {
    fn list(self, cfg: &Config, seats: usize) -> DropList {
        let (x0, x1) = field_col(self.field);
        let mut colors = None;
        let count = match self.field {
            Field::Cpu => 4,
            Field::Country => country_dropdown_len(&cfg.profile),
            Field::Color => {
                let mut taken = [false; COLOR_ORDER.len()];
                for (i, &seat) in cfg.setup.rows[..seats].iter().enumerate() {
                    if i != self.row
                        && cfg.setup.occupied(i)
                        && let Some(entry) = taken.get_mut(seat.color as usize)
                    {
                        *entry = true;
                    }
                }
                let mut ids = [RANDOM_COLOR; COLOR_ORDER.len() + 1];
                let mut len = 1;
                for color in COLOR_ORDER {
                    if !taken[color as usize] {
                        ids[len] = color;
                        len += 1;
                    }
                }
                colors = Some(ids);
                len
            }
            Field::Start => seats + 1,
            Field::Team => team_limit(seats) + 1,
        };
        let (item_h, y) = if self.field == Field::Color {
            // The expanded palette overlays the lower controls on larger maps.
            (COLOR_ITEM_H, row_y(self.row) + ROW_H - 3)
        } else {
            (
                DROP_ITEM_H,
                dropdown_y(self.row, count as i32 * DROP_ITEM_H),
            )
        };
        DropList {
            bounds: (x0, y, x1 - x0 + 1, count as i32 * item_h),
            item_h,
            colors,
        }
    }
}

impl DropList {
    fn items(&self) -> impl ExactSizeIterator<Item = usize> {
        (0..(self.bounds.3 / self.item_h) as usize)
            .map(|i| self.colors.as_ref().map_or(i, |ids| ids[i] as usize))
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        if !contains((x, y), self.bounds) {
            return None;
        }
        self.items()
            .nth(((y - self.bounds.1) / self.item_h) as usize)
    }
}

fn dropdown_y(row: usize, list_h: i32) -> i32 {
    let below = row_y(row) + ROW_H;
    if below + list_h > DROP_FLOOR {
        (row_y(row) - list_h).max(HEADER_Y)
    } else {
        below
    }
}

// Reuse numeric labels in the visible rows, the seat index, and the pickers.
fn seat_number(value: u8, unset: &'static str) -> &'static str {
    if value == 0 {
        return unset;
    }
    static NUMBERS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        use std::fmt::Write;
        let mut digits = String::with_capacity(3 * 256);
        for number in 0..=u8::MAX {
            write!(digits, "{number:03}").unwrap();
        }
        digits
    });
    let first = value as usize * 3;
    NUMBERS[first..first + 3].trim_start_matches('0')
}

fn hit(x: i32, y: i32, rx: i32, ry: i32, rw: i32, rh: i32) -> bool {
    x >= rx && y >= ry && x < rx + rw && y < ry + rh
}

fn hit_col(x: i32, y: i32, col: (i32, i32), row_y: i32) -> bool {
    hit(x, y, col.0, row_y, col.1 - col.0 + 1, ROW_H)
}

fn draw_cell_border(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
    c.outline(x, y, w, h, BORDER);
}

fn fill_if_hot(c: &mut Canvas, col: (i32, i32), y: i32, hover: (i32, i32), open: bool) {
    let w = col.1 - col.0 + 1;
    if open || hit_col(hover.0, hover.1, col, y) {
        c.rect(
            col.0 + 1,
            y + 1,
            w - 2,
            ROW_H - 2,
            if open { FILL_HOT } else { FILL },
        );
    }
}

fn draw_color_swatch(c: &mut Canvas, color: u8, x: i32, y: i32, w: i32, h: i32) {
    if color != RANDOM_COLOR {
        c.rect(x, y, w, h, crate::seat_color::rgba(color));
    } else {
        super::font::label(c, "???", x, y + 3, w, 12, false, YELLOW);
    }
}

fn blit_arrow_btn(
    c: &mut Canvas,
    rest: Option<&Image>,
    press: Option<&Image>,
    x: i32,
    y: i32,
    pressed: bool,
) {
    let img = if pressed {
        press.or(rest)
    } else {
        rest.or(press)
    };
    if let Some(img) = img {
        blit_fit(c, img, x, y, ARROW_BTN_W, ARROW_BTN_H);
    } else {
        // Procedural ~20×22 down chevron when chrome is missing.
        c.outline(x, y, ARROW_BTN_W, ARROW_BTN_H, BORDER);
        let cx = x + ARROW_BTN_W / 2;
        let top = y + 6;
        for dy in 0..7 {
            let half = dy;
            c.rect(cx - half, top + dy, half * 2 + 1, 1, RED_ARROW);
        }
    }
}

fn blit_fit(c: &mut Canvas, img: &Image, x: i32, y: i32, w: i32, h: i32) {
    if img.w == 0 || img.h == 0 || w <= 0 || h <= 0 {
        return;
    }
    let mut dw = img.w as i32;
    let mut dh = img.h as i32;
    if dw > w {
        dh = dh.saturating_mul(w) / dw.max(1);
        dw = w;
    }
    if dh > h {
        dw = dw.saturating_mul(h) / dh.max(1);
        dh = h;
    }
    dw = dw.max(1);
    dh = dh.max(1);
    let ox = x + (w - dw) / 2;
    let oy = y + (h - dh) / 2;
    blit_scaled(c, img, ox, oy, dw, dh);
}

fn blit_scaled(c: &mut Canvas, img: &Image, dst_x: i32, dst_y: i32, dst_w: i32, dst_h: i32) {
    if dst_w <= 0 || dst_h <= 0 || img.w == 0 || img.h == 0 {
        return;
    }
    let cw = c.w as i32;
    let ch = c.h as i32;
    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + dst_w).min(cw);
    let y1 = (dst_y + dst_h).min(ch);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for dy in y0..y1 {
        let sy = ((dy - dst_y) as usize).saturating_mul(img.h) / dst_h as usize;
        let sy = sy.min(img.h - 1);
        for dx in x0..x1 {
            let sx = ((dx - dst_x) as usize).saturating_mul(img.w) / dst_w as usize;
            let sx = sx.min(img.w - 1);
            let si = (sy * img.w + sx) * 4;
            if img.pixels[si + 3] == 0 {
                continue;
            }
            let di = (dy as usize * c.w + dx as usize) * 4;
            c.pixels[di..di + 4].copy_from_slice(&img.pixels[si..si + 4]);
        }
    }
}

fn slider_grip_x(t: f32, grip_w: i32) -> i32 {
    // Return grip center so blit left = center - gw/2 keeps the right edge ≤ 480.
    let gw = grip_w.max(1);
    let left_min = SLIDER_X0;
    let left_max = (SLIDER_GRIP_RIGHT - gw).max(left_min);
    let left = left_min + (t.clamp(0.0, 1.0) * (left_max - left_min) as f32).round() as i32;
    left + gw / 2
}

fn slider_position(value: u32, min: u32, max: u32) -> f32 {
    (value.clamp(min, max) - min) as f32 / (max - min).max(1) as f32
}

fn slider_value(x: i32, min: u32, max: u32, increment: u32) -> u32 {
    // Snap to the nearest legal value, including a possibly shorter last step.
    // Keep sub-step precision until the comparison, even for a full u32 range.
    let pixels = (SLIDER_X1 - SLIDER_X0) as u64;
    let distance = (x.clamp(SLIDER_X0, SLIDER_X1) - SLIDER_X0) as u64;
    let target = distance * u64::from(max - min);
    let step = pixels * u64::from(increment);
    let lower = target / step * step;
    let upper = (lower + step).min(pixels * u64::from(max - min));
    let nearest = if target - lower < upper - target {
        lower
    } else {
        upper
    };
    min + (nearest / pixels) as u32
}

fn apply_slider(cfg: &mut Config, mp: &MpDialog, kind: SliderKind, x: i32) {
    match kind {
        SliderKind::Speed => {
            cfg.speed = slider_value(x, 0, super::MAX_SPEED, 1);
        }
        SliderKind::Credits => {
            cfg.setup.credits = slider_value(x, mp.min_money, mp.max_money, mp.money_increment);
        }
        SliderKind::Units => {
            cfg.setup.unit_count = slider_value(x, mp.min_unit_count, mp.max_unit_count, 1);
        }
    }
}

fn set_cpu(seat: &mut Seat, cpu: u8) {
    if cpu == 0 {
        *seat = Seat::default();
    } else {
        if seat.cpu == 0 {
            *seat = Seat {
                country: crate::config::RANDOM_COUNTRY,
                color: RANDOM_COLOR,
                ..Seat::default()
            };
        }
        seat.cpu = cpu;
    }
}

fn apply_dropdown(cfg: &mut Config, open: OpenDrop, choice: usize, n: usize) {
    let row = open.row;
    if row >= n {
        return;
    }
    match open.field {
        Field::Cpu => {
            if row == 0 {
                return;
            }
            set_cpu(&mut cfg.setup.rows[row], choice.min(3) as u8);
        }
        Field::Country => {
            let country = country_from_dropdown(cfg.profile.as_str(), choice);
            cfg.setup.rows[row].country = country;
            if row == 0 {
                // Korea (8) is Allied; only Yuri (9) is side 2.
                cfg.faction = faction_for_country(country);
            }
        }
        Field::Color => {
            cfg.setup.rows[row].color = choice as u8;
        }
        Field::Start => {
            let start = if choice == 0 { 0 } else { choice.min(n) as u8 };
            assign_start(cfg, row, start, n);
        }
        Field::Team => {
            let max_team = team_limit(n);
            cfg.setup.rows[row].team = choice.min(max_team) as u8;
        }
    }
}

fn assign_start(cfg: &mut Config, row: usize, start: u8, n: usize) {
    if start > 0
        && let Some(other) = find_start_owner(cfg, start, row, n)
    {
        if cfg.setup.lan_humans != 0 {
            return;
        }
        let prev = cfg.setup.rows[row].start;
        cfg.setup.rows[other].start = prev;
    }
    cfg.setup.rows[row].start = start;
}

fn find_start_owner(cfg: &Config, start: u8, except: usize, n: usize) -> Option<usize> {
    for (i, &seat) in cfg.setup.rows[..n].iter().enumerate() {
        if i == except {
            continue;
        }
        if cfg.setup.occupied(i) && seat.start == start {
            return Some(i);
        }
    }
    None
}

pub(crate) fn load_pcx(lib: &Library, name: &str) -> Option<Image> {
    if !lib.has(name) {
        return None;
    }
    let bytes = lib.read(name).ok()?;
    let pcx = Pcx::parse(&bytes).ok()?;
    Some(Image::new(pcx.width, pcx.height, pcx.rgba))
}

fn load_shp_frame(lib: &Library, shp_name: &str, pal_name: &str, index: usize) -> Option<Image> {
    if !lib.has(shp_name) || !lib.has(pal_name) {
        return None;
    }
    let shp_bytes = lib.read(shp_name).ok()?;
    let pal_bytes = lib.read(pal_name).ok()?;
    let shp = Shp::parse(&shp_bytes).ok()?;
    let pal = Palette::parse(&pal_bytes).ok()?;
    let fr = shp.frame(index).ok()?;
    let w = shp.width.max(1);
    let h = shp.height.max(1);
    let mut pixels = vec![0u8; w.saturating_mul(h).saturating_mul(4)];
    for row in 0..fr.height {
        let dy = fr.y + row as i32;
        if dy < 0 || dy as usize >= h {
            continue;
        }
        for col in 0..fr.width {
            let dx = fr.x + col as i32;
            if dx < 0 || dx as usize >= w {
                continue;
            }
            let idx = fr.pixels[row * fr.width + col];
            if idx == 0 {
                continue;
            }
            let rgba = pal.rgba(idx, None);
            if rgba[3] == 0 {
                continue;
            }
            let i = (dy as usize * w + dx as usize) * 4;
            pixels[i..i + 4].copy_from_slice(&rgba);
        }
    }
    Some(Image::new(w, h, pixels))
}

fn make_red_arrow() -> Image {
    let w = ARROW_BTN_W as usize;
    let h = ARROW_BTN_H as usize;
    let mut pixels = vec![0u8; w * h * 4];
    // Thin silver frame + red down chevron approximating dnarrowr.pcx.
    for x in 0..w {
        put_px(&mut pixels, w, x, 0, BORDER);
        put_px(&mut pixels, w, x, h - 1, BORDER);
    }
    for y in 1..h - 1 {
        put_px(&mut pixels, w, 0, y, BORDER);
        put_px(&mut pixels, w, w - 1, y, BORDER);
    }
    let cx = w / 2;
    let top = 6usize;
    for dy in 0..7 {
        let half = dy;
        let x0 = cx.saturating_sub(half);
        let x1 = (cx + half).min(w - 2);
        for x in x0..=x1 {
            put_px(&mut pixels, w, x, top + dy, RED_ARROW);
        }
    }
    Image::new(w, h, pixels)
}

fn put_px(pixels: &mut [u8], w: usize, x: usize, y: usize, c: [u8; 4]) {
    let i = (y * w + x) * 4;
    if i + 4 <= pixels.len() {
        pixels[i..i + 4].copy_from_slice(&c);
    }
}

#[cfg(test)]
mod tests;
