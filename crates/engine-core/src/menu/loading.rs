//! Match loading screen: profile-specific skirmish and campaign sheets.
//!
//! Paints into an 800×600 logical buffer and presents via the menu 8:5 scaler.
//! All art and CSF strings are resolved once in [`LoadingScreen::new`]; missing
//! art soft-fails. Integrator declares `mod loading` in the parent menu module.

use super::{load_csf, setup::SeatDisplay};
use crate::canvas::{Canvas, Image, as_pixels_mut};
use crate::config::{Config, Setup, country_count_for_profile};
use crate::library::Library;
use rera21_assets::ini::Ini;
use rera21_assets::pal::Palette;
use rera21_assets::shp::Shp;
use std::cell::RefCell;
use std::collections::HashMap;

const LOGIC_W: i32 = 800;
const LOGIC_H: i32 = 600;

const PREVIEW_X: i32 = 499;
const PREVIEW_Y: i32 = 379;
const PREVIEW_W: i32 = 216;
const PREVIEW_H: i32 = 166;
const PREVIEW_PAD: i32 = 4;
const LEGACY_MASK: (i32, i32, i32, i32) = (480, 372, 260, 180);
const LEGACY_MASK_RGB: [u8; 4] = [8, 10, 14, 255];

const STATUS_X: i32 = 20;
const STATUS_Y: i32 = 300;
const STATUS_ROW_H: i32 = 16;
const PROGRESS_BAR_W: i32 = 60;
const PROGRESS_BAR_H: i32 = 11;

const CAMPAIGN_PROGRESS_X: i32 = 164;
const CAMPAIGN_PROGRESS_Y: i32 = 567;
const CAMPAIGN_PROGRESS_MAX_W: i32 = 456;
const CAMPAIGN_PROGRESS_H: i32 = 25;

const PANEL_BG: [u8; 4] = [0, 0, 0, 128];
const WHITE: [u8; 4] = [242, 242, 242, 255];

const ALLIED_ACCENT: [u8; 4] = [76, 141, 255, 255];
const SOVIET_ACCENT: [u8; 4] = [239, 91, 74, 255];
const YURI_ACCENT: [u8; 4] = [191, 119, 255, 255];
const COUNTRY_SHP: [&str; 10] = [
    "ls800ustates.shp",
    "ls800france.shp",
    "ls800germany.shp",
    "ls800ukingdom.shp",
    "ls800russia.shp",
    "ls800cuba.shp",
    "ls800libya.shp",
    "ls800iraq.shp",
    "ls800korea.shp",
    "ls800yuri.shp",
];

const COUNTRY_PAL_YR: [&str; 10] = [
    "mplsu.pal",
    "mplsf.pal",
    "mplsg.pal",
    "mplsuk.pal",
    "mplsr.pal",
    "mplsc.pal",
    "mplsl.pal",
    "mplsi.pal",
    "mplsk.pal",
    "mpyls.pal",
];

pub(crate) const COUNTRY_KEYS: [&str; 10] = [
    "Americans",
    "French",
    "Germans",
    "British",
    "Russians",
    "Confederation",
    "Africans",
    "Arabs",
    "Alliance",
    "YuriCountry",
];

/// Stock special-unit / briefing CSF keys keyed by country index 0..9.
const STOCK_LOAD_TEXT: [(&str, &str); 10] = [
    ("Name:Para", "LoadBrief:USA"),
    ("Name:GTGCAN", "LoadBrief:French"),
    ("Name:TNKD", "LoadBrief:Germans"),
    ("Name:SNIPE", "LoadBrief:British"),
    ("Name:TTNK", "LoadBrief:Russia"),
    ("Name:TERROR", "LoadBrief:Cuba"),
    ("Name:DTRUCK", "LoadBrief:Lybia"),
    ("Name:DESO", "LoadBrief:Iraq"),
    ("Name:BEAGLE", "LoadBrief:Korea"),
    ("Name:YURI", "LoadBrief:YuriCountry"),
];

#[cfg(test)]
use super::setup::CPU_LABELS;

#[derive(Clone, Debug)]
struct SeatLine {
    row: usize,
    number: String,
    name: String,
    color: [u8; 4],
    team: String,
    start: String,
    local: bool,
    human: bool,
}

/// Full-screen loading chrome shown while a match boots.
pub(crate) struct LoadingScreen {
    campaign: bool,
    logic: RefCell<Canvas>,
    background: Option<Image>,
    preview: Option<Image>,
    map_label: String,
    country_heading: String,
    special_unit: String,
    briefing: String,
    loading_text: String,
    waiting_text: &'static str,
    accent: [u8; 4],
    seats: Vec<SeatLine>,
    title_art: Option<Image>,
    mission_art: Option<Image>,
    border_art: Option<Image>,
    progress_frame: Option<Image>,
    campaign_title: String,
    campaign_briefing: String,
    brief_origin: (i32, i32),
}

/// Blank picture in the logical size of the menus.
fn logic_canvas() -> RefCell<Canvas> {
    RefCell::new(Canvas {
        labels: Default::default(),
        w: LOGIC_W as usize,
        h: LOGIC_H as usize,
        pixels: vec![0; (LOGIC_W as usize) * (LOGIC_H as usize) * 4],
    })
}

impl LoadingScreen {
    /// Resolve art, CSF strings, seats, and map preview once (never per frame).
    pub(crate) fn new(lib: &Library, cfg: &Config, menu: &super::Menu) -> Self {
        let csf = load_csf(lib, cfg.profile.as_str());
        let campaign = cfg.campaign || menu.maps.campaign;
        let map_label = menu.maps.display_label(campaign).to_string();
        let preview = menu.maps.preview(campaign).cloned();

        if campaign {
            return Self::build_campaign(lib, cfg, &csf, map_label, preview);
        }
        let players = menu
            .maps
            .players(false)
            .clamp(2, rera21_profiles::seats::SOLO_MAX_SEATS)
            .min(cfg.setup.rows.len());
        let mut screen = Self::build_skirmish(
            lib,
            cfg,
            &csf,
            map_label,
            preview,
            players,
            &menu.panel.seats,
        );
        screen.waiting_text = menu
            .lan
            .t("正在等待其他玩家加载…", "Waiting for other players...");
        screen
    }

    /// A save can be opened from a different map or directly from the battle.
    /// Never reuse the menu's last preview, seats, or map label in that case.
    pub(crate) fn from_save(lib: &Library, cfg: &Config) -> Self {
        let csf = load_csf(lib, &cfg.profile);
        let super::maps::MapPreview {
            image: preview,
            seats,
            title,
            ..
        } = super::maps::load_preview(lib, &cfg.map, None);
        let label = super::battlefield_label(lib, cfg, &csf, title.as_deref());
        if cfg.campaign {
            Self::build_campaign(lib, cfg, &csf, label, preview)
        } else {
            let rules = super::setup::profile_rules(lib).unwrap_or_default();
            let display = SeatDisplay::new(&rules, &csf);
            Self::build_skirmish(
                lib,
                cfg,
                &csf,
                label,
                preview,
                seats
                    .clamp(2, rera21_profiles::seats::SOLO_MAX_SEATS)
                    .min(cfg.setup.rows.len()),
                &display,
            )
        }
    }

    /// Paint the loading screen into the physical canvas for `percent` (0..=100).
    pub(crate) fn draw(&self, c: &mut Canvas, percent: u8) {
        self.draw_lan(c, percent, &[]);
    }

    /// Room progress uses the original seat indices, including gaps. The
    /// local loader updates independently of messages relayed by the host.
    pub(crate) fn draw_lan(&self, c: &mut Canvas, percent: u8, progress: &[u8]) {
        let pct = percent.min(100);
        let mut logic = self.logic.borrow_mut();
        std::mem::swap(&mut logic.labels, &mut c.labels);
        logic.labels.clear();
        clear_black(&mut logic);
        if self.campaign {
            self.paint_campaign(&mut logic, pct);
        } else {
            self.paint_skirmish(&mut logic, pct, progress);
        }
        super::present_logic(&logic, c);
        std::mem::swap(&mut logic.labels, &mut c.labels);
    }

    fn build_skirmish(
        lib: &Library,
        cfg: &Config,
        csf: &HashMap<String, String>,
        map_label: String,
        preview: Option<Image>,
        players: usize,
        display: &SeatDisplay,
    ) -> Self {
        let countries = skirmish_countries(cfg);
        // The loading screen uses the original room order. The battle swaps
        // the local commander into the first display slot only after loading.
        let local_country = countries[cfg.setup.lan_local];
        let accent = accent_for_country(local_country);
        let (shp, pal) = country_assets(local_country, cfg.profile.as_str());
        let background = load_shp_frame(lib, shp, pal, 0);

        let (special_key, brief_key) = STOCK_LOAD_TEXT[local_country as usize];
        let special_unit = lookup_csf(csf, special_key).unwrap_or_default();
        let briefing = lookup_csf(csf, brief_key).unwrap_or_default();
        let country_heading = display.country(local_country as usize).to_owned();
        let loading_text = if cfg.lobby_launch.ui.english_or(false) {
            "Loading...".into()
        } else {
            lookup_csf(csf, "GUI:LoadingEx").unwrap_or_else(|| "加载中...".into())
        };

        let seats = collect_seats(cfg, csf, players, &display.palette, lib.local_player_name());
        Self {
            campaign: false,
            logic: logic_canvas(),
            background,
            preview,
            map_label,
            country_heading,
            special_unit,
            briefing,
            loading_text,
            waiting_text: "",
            accent,
            seats,
            title_art: None,
            mission_art: None,
            border_art: None,
            progress_frame: None,
            campaign_title: String::new(),
            campaign_briefing: String::new(),
            brief_origin: (0, 0),
        }
    }

    fn build_campaign(
        lib: &Library,
        cfg: &Config,
        csf: &HashMap<String, String>,
        map_label: String,
        preview: Option<Image>,
    ) -> Self {
        let map_path = if cfg.map.is_empty() {
            map_label.clone()
        } else {
            cfg.map.clone()
        };
        let battle = super::campaign_catalog::battle_ini(lib, &cfg.profile);
        let scheme = super::campaign_catalog::load_scheme(&battle, &map_path);
        let accent = super::setup::profile_rules(lib)
            .and_then(|r| r.get("Colors", scheme).and_then(crate::art::message_rgb))
            .map_or(WHITE, |[r, g, b]| [r, g, b, 255]);
        let meta = MissionInfo::load(lib, &cfg.profile, &map_path);
        let campaign_title = lookup_csf(csf, &meta.title).unwrap_or_else(|| map_label.clone());
        let campaign_briefing = lookup_csf(csf, &meta.load_brief).unwrap_or_default();
        let title_art = load_shp_frame(lib, "ttlbr800.shp", "ldscrn.pal", 0);
        let border_art = load_shp_frame(lib, "spldbrl.shp", "spldbr.pal", 0);
        let progress_frame = load_shp_frame(lib, "spldbr.shp", "spldbr.pal", 0);
        let mission_art = load_shp_frame(lib, &meta.background, &meta.palette, 0);

        Self {
            campaign: true,
            logic: logic_canvas(),
            background: None,
            preview,
            map_label,
            country_heading: String::new(),
            special_unit: String::new(),
            briefing: String::new(),
            loading_text: String::new(),
            waiting_text: "",
            accent,
            seats: Vec::new(),
            title_art,
            mission_art,
            border_art,
            progress_frame,
            campaign_title,
            campaign_briefing,
            brief_origin: meta.origin,
        }
    }

    fn loading_status(&self, percent: u8, progress: &[u8]) -> &str {
        if percent == 100
            && !progress.is_empty()
            && self
                .seats
                .iter()
                .any(|s| s.human && !s.local && s.percent(percent, progress) < 100)
        {
            self.waiting_text
        } else {
            &self.loading_text
        }
    }

    fn paint_skirmish(&self, c: &mut Canvas, percent: u8, progress: &[u8]) {
        if let Some(bg) = self.background.as_ref() {
            blit_cover(c, bg);
        }

        if !self.special_unit.is_empty() {
            super::font::label(c, &self.special_unit, 20, 94, 400, 16, false, WHITE);
        }
        if !self.briefing.is_empty() {
            fill_rect(c, 20, 220, 400, 52, PANEL_BG);
            // Skirmish briefing box: width 394, ~46px tall (3 lines); stop above loading row.
            super::font::label_wrap(c, &self.briefing, 23, 223, 394, 46, 14, self.accent);
        }
        let status = self.loading_status(percent, progress);
        let width = if progress.is_empty() { 200 } else { 360 };
        fill_rect(c, 20, 280, width, 18, PANEL_BG);
        super::font::label(c, status, 23, 282, width - 6, 14, false, self.accent);

        if self.seats.len() > rera21_profiles::seats::COMPACT_ROWS {
            let x = STATUS_X;
            let y = STATUS_Y;
            fill_rect(c, x, y, 446, 246, PANEL_BG);
            c.outline(x, y, 446, 246, self.accent);
            // Reserve two columns for connected players. AI seats share
            // their simulation and need no separate loading indicators.
            let (top, pitch) = if progress.is_empty() {
                if let Some(local) = self.seats.iter().find(|s| s.local) {
                    paint_seat_row(c, local, x + 6, y + 5, Some(percent));
                }
                (33, 21)
            } else {
                let mut rows = 0;
                for (index, seat) in self.seats.iter().filter(|s| s.human).enumerate() {
                    let nx = x + 7 + (index as i32 % 2) * 218;
                    rows = index as i32 / 2 + 1;
                    let ny = y + 5 + (rows - 1) * STATUS_ROW_H;
                    let ink = if seat.local { self.accent } else { WHITE };
                    super::font::label(c, &seat.number, nx, ny, 22, 12, false, ink);
                    super::font::label_wrap(c, &seat.name, nx + 24, ny, 80, 13, 12, WHITE);
                    paint_bar(c, nx + 108, ny, seat.color, seat.percent(percent, progress));
                }
                let top = 8 + rows * STATUS_ROW_H;
                let grid_rows = self.seats.len().div_ceil(16) as i32;
                (top, ((246 - top) / grid_rows).min(21))
            };
            let height = (pitch - 2).min(17);
            let cols = 16;
            for (i, seat) in self.seats.iter().enumerate() {
                let sx = x + 8 + (i as i32 % cols) * 27;
                let sy = y + top + (i as i32 / cols) * pitch;
                c.rect(sx, sy, 24, height, seat.color);
                let [r, g, b, _] = seat.color;
                let ink = if 299 * r as u32 + 587 * g as u32 + 114 * b as u32 > 134000 {
                    [0, 0, 0, 255]
                } else {
                    WHITE
                };
                super::font::label(
                    c,
                    &seat.number,
                    sx + 1,
                    sy + (height - 11).min(2),
                    22,
                    11,
                    true,
                    ink,
                );
                if seat.local {
                    c.outline(sx - 1, sy - 1, 26, height + 2, WHITE);
                }
            }
        } else {
            let status_h = (self.seats.len() as i32).saturating_mul(STATUS_ROW_H) + 6;
            if status_h > 0 {
                fill_rect(c, STATUS_X, STATUS_Y, 520, status_h, PANEL_BG);
            }
            for (i, seat) in self.seats.iter().enumerate() {
                let y = STATUS_Y + 3 + i as i32 * STATUS_ROW_H;
                let load =
                    (seat.human || progress.is_empty()).then(|| seat.percent(percent, progress));
                paint_seat_row(c, seat, STATUS_X + 3, y, load);
            }
        }
        fill_rect(c, 20, LOGIC_H - 36, 360, 20, PANEL_BG);
        super::font::label(
            c,
            &self.map_label,
            23,
            LOGIC_H - 34,
            354,
            14,
            false,
            self.accent,
        );
        super::font::label(
            c,
            &self.country_heading,
            520,
            LOGIC_H - 34,
            200,
            14,
            false,
            self.accent,
        );

        // Older flag art needs a solid mask behind the preview slot.
        fill_rect(
            c,
            LEGACY_MASK.0,
            LEGACY_MASK.1,
            LEGACY_MASK.2,
            LEGACY_MASK.3,
            LEGACY_MASK_RGB,
        );
        c.outline(PREVIEW_X, PREVIEW_Y, PREVIEW_W, PREVIEW_H, self.accent);
        fill_rect(
            c,
            PREVIEW_X + 1,
            PREVIEW_Y + 1,
            PREVIEW_W - 2,
            PREVIEW_H - 2,
            LEGACY_MASK_RGB,
        );
        if let Some(img) = self.preview.as_ref() {
            let inner_x = PREVIEW_X + PREVIEW_PAD;
            let inner_y = PREVIEW_Y + PREVIEW_PAD;
            let inner_w = PREVIEW_W - PREVIEW_PAD * 2;
            let inner_h = PREVIEW_H - PREVIEW_PAD * 2;
            blit_contain(c, img, inner_x, inner_y, inner_w, inner_h);
        }
    }

    fn paint_campaign(&self, c: &mut Canvas, percent: u8) {
        let text = self.accent;
        let dx = (c.w as i32 - LOGIC_W) / 2;
        let dy = (c.h as i32 - LOGIC_H) / 2;
        if let Some(img) = self.title_art.as_ref() {
            blit_dest(c, img, dx, dy, LOGIC_W, 40);
        }
        if let Some(img) = self.mission_art.as_ref() {
            blit_dest(c, img, dx, dy + 40, LOGIC_W, 520);
        }
        if let Some(img) = self.border_art.as_ref() {
            blit_dest(c, img, dx, dy + 560, LOGIC_W, 40);
        }

        super::font::label(
            c,
            &self.campaign_title,
            dx + 10,
            dy + 10,
            780,
            16,
            false,
            text,
        );
        if !self.campaign_briefing.is_empty() {
            let (x, y) = self.brief_origin;
            let width = 400.min(LOGIC_W - x);
            let (w, h) = super::font::measure_wrap(&self.campaign_briefing, width, 16);
            let h = h.min(560 - y);
            let (x, y) = (x + dx, y + dy);
            if width > 0 && h > 0 {
                fill_rect(c, x - 4, y - 4, w + 8, h + 8, [0, 0, 0, 159]);
                super::font::label_wrap(c, &self.campaign_briefing, x, y, width, h, 16, text);
            }
        }
        if let Some(frame) = self.progress_frame.as_ref() {
            blit_cropped(
                c,
                frame,
                dx + CAMPAIGN_PROGRESS_X,
                dy + CAMPAIGN_PROGRESS_Y,
                campaign_progress_width(percent),
            );
        }
    }
}

impl SeatLine {
    fn percent(&self, local: u8, progress: &[u8]) -> u8 {
        if self.local {
            local
        } else if self.human {
            progress.get(self.row).copied().unwrap_or_default().min(100)
        } else {
            100
        }
    }
}

fn paint_seat_row(c: &mut Canvas, seat: &SeatLine, x: i32, y: i32, load: Option<u8>) {
    super::font::label(c, &seat.team, x, y, 72, 12, false, WHITE);
    super::font::label(c, &seat.start, x + 78, y, 56, 12, false, WHITE);
    if let Some(load) = load {
        paint_bar(c, x + 140, y, seat.color, load);
    } else {
        super::font::label(c, "AI", x + 140, y, 92, 12, false, WHITE);
    }
    super::font::label_wrap(c, &seat.name, x + 246, y, 200, 13, 12, seat.color);
}

fn paint_bar(c: &mut Canvas, x: i32, y: i32, color: [u8; 4], load: u8) {
    c.outline(x, y + 2, PROGRESS_BAR_W, PROGRESS_BAR_H, color);
    let inner = i32::from(load) * (PROGRESS_BAR_W - 4) / 100;
    if inner > 0 {
        fill_rect(c, x + 2, y + 4, inner, PROGRESS_BAR_H - 4, color);
    }
    let pct = format!("{load}%");
    super::font::label(c, &pct, x + PROGRESS_BAR_W + 6, y, 40, 12, false, WHITE);
}

fn collect_seats(
    cfg: &Config,
    csf: &HashMap<String, String>,
    players: usize,
    palette: &crate::art::SeatPalette,
    local_name: &str,
) -> Vec<SeatLine> {
    let n = players
        .clamp(2, rera21_profiles::seats::SOLO_MAX_SEATS)
        .min(cfg.setup.rows.len());
    let colors = cfg.setup.resolved_colors();
    let mut out = Vec::new();
    for (row, &seat) in cfg.setup.rows[..n].iter().enumerate() {
        if !cfg.setup.occupied(row) {
            continue;
        }
        let side = Setup::side_for_row(row) as usize;
        let color_idx = colors.get(side).copied().flatten().unwrap_or(seat.color);
        let local = row == cfg.setup.lan_local;
        let human = local || super::setup::human(cfg.setup.lan_humans, row);
        let name = if human {
            cfg.setup
                .lan_names
                .get(row)
                .filter(|name| !name.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    if local {
                        local_name.to_owned()
                    } else {
                        format!("Player {}", row + 1)
                    }
                })
        } else {
            super::setup::Panel::cpu_label(
                seat.cpu.min(3) as usize,
                cfg.lobby_launch.ui.english_or(false),
            )
            .to_owned()
        };
        let team = if cfg.lobby_launch.ui.english_or(false) {
            if seat.team == 0 {
                "Team: --".to_owned()
            } else {
                format!("Team: {}", seat.team)
            }
        } else if seat.team == 0 {
            lookup_csf(csf, "GUI:LoadingTeamUnknown").unwrap_or_else(|| "小队: --".into())
        } else {
            lookup_csf(csf, "GUI:LoadingTeamNo")
                .map(|t| {
                    t.replace("%d", &seat.team.to_string())
                        .replace("%s", &seat.team.to_string())
                })
                .filter(|t| !t.contains('%'))
                .unwrap_or_else(|| format!("小队: {}", seat.team))
        };
        let start = if cfg.lobby_launch.ui.english_or(false) {
            if seat.start == 0 {
                "Position: --".to_owned()
            } else {
                format!("Position: {}", seat.start)
            }
        } else if seat.start == 0 {
            lookup_csf(csf, "GUI:LoadingPositionUnknown").unwrap_or_else(|| "位置: --".into())
        } else {
            lookup_csf(csf, "GUI:LoadingPositionNo")
                .map(|t| {
                    t.replace("%d", &seat.start.to_string())
                        .replace("%s", &seat.start.to_string())
                })
                .filter(|t| !t.contains('%'))
                .unwrap_or_else(|| format!("位置: {}", seat.start))
        };
        out.push(SeatLine {
            row,
            number: (row + 1).to_string(),
            name,
            color: palette.color(color_idx),
            team,
            start,
            local,
            human,
        });
    }
    out
}

/// Same one-shot match-seed draw as scenario / battle (idempotent if already concrete).
fn skirmish_countries(cfg: &Config) -> Vec<u8> {
    cfg.setup
        .resolve_random_countries(cfg.match_seed(), country_count_for_profile(&cfg.profile))
}

fn country_assets(country: u8, profile: &str) -> (&'static str, &'static str) {
    let idx = (country.min(9)) as usize;
    let shp = COUNTRY_SHP[idx];
    let pal = if profile == "ra2" {
        "mpls.pal"
    } else {
        COUNTRY_PAL_YR[idx]
    };
    (shp, pal)
}

fn accent_for_country(country: u8) -> [u8; 4] {
    match country {
        0..=3 | 8 => ALLIED_ACCENT,
        4..=7 => SOVIET_ACCENT,
        9 => YURI_ACCENT,
        _ => ALLIED_ACCENT,
    }
}

fn campaign_progress_width(percent: u8) -> i32 {
    let pct = i32::from(percent.min(100));
    (CAMPAIGN_PROGRESS_MAX_W.saturating_mul(pct)) / 100
}

pub(crate) struct MissionInfo {
    pub title: String,
    pub brief: String,
    pub load_brief: String,
    background: String,
    palette: String,
    origin: (i32, i32),
}

impl MissionInfo {
    pub fn load(lib: &Library, profile: &str, map: &str) -> Self {
        let ini = super::campaign_catalog::mission_ini(lib, profile);
        Self::from_ini(&ini, map)
    }

    fn from_ini(ini: &Ini, map: &str) -> Self {
        let section = super::campaign_catalog::mission_section(ini, map);
        let field = |key| ini.get(section, key).unwrap_or_default().trim();
        let background = field("LS800BkgdName");
        let palette = match field("LS800BkgdPal") {
            "" if background
                .as_bytes()
                .get(5)
                .is_some_and(|b| b.eq_ignore_ascii_case(&b'S')) =>
            {
                "ldscrns.pal"
            }
            "" => "ldscrna.pal",
            pal => pal,
        };
        let coord = |key| field(key).parse::<i32>().unwrap_or(0);
        Self {
            title: field("LSLoadMessage").into(),
            brief: field("Briefing").into(),
            load_brief: field("LSLoadBriefing").into(),
            background: background.into(),
            palette: palette.into(),
            origin: (
                coord("LS800BriefLocX").clamp(0, LOGIC_W - 1),
                coord("LS800BriefLocY").clamp(0, 519) + 40,
            ),
        }
    }
}

fn lookup_csf(csf: &HashMap<String, String>, key: &str) -> Option<String> {
    csf.get(&key.to_ascii_lowercase()).cloned()
}

fn load_pal(lib: &Library, name: &str) -> Option<Palette> {
    if !lib.has(name) {
        return None;
    }
    let bytes = lib.read(name).ok()?;
    Palette::parse(&bytes).ok()
}

pub(super) fn load_shp_frame(
    lib: &Library,
    shp_name: &str,
    pal_name: &str,
    index: usize,
) -> Option<Image> {
    let pal = load_pal(lib, pal_name)?;
    if !lib.has(shp_name) {
        return None;
    }
    let bytes = lib.read(shp_name).ok()?;
    let shp = Shp::parse(&bytes).ok()?;
    let fr = shp.frame(index).ok()?;
    Some(frame_to_image(&fr, shp.width, shp.height, &pal))
}

fn frame_to_image(
    fr: &rera21_assets::shp::Frame,
    sheet_w: usize,
    sheet_h: usize,
    pal: &Palette,
) -> Image {
    let w = sheet_w.max(1);
    let h = sheet_h.max(1);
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
            let di = (dy as usize * w + dx as usize) * 4;
            pixels[di..di + 4].copy_from_slice(&rgba);
        }
    }
    Image::new(w, h, pixels)
}

fn clear_black(c: &mut Canvas) {
    for px in as_pixels_mut(&mut c.pixels) {
        px.copy_from_slice(&[0, 0, 0, 255]);
    }
}

fn fill_rect(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
    c.rect(x, y, w, h, color);
}

fn blit_cover(c: &mut Canvas, img: &Image) {
    blit_dest(c, img, 0, 0, LOGIC_W, LOGIC_H);
}

pub(super) fn blit_dest(
    c: &mut Canvas,
    img: &Image,
    dst_x: i32,
    dst_y: i32,
    dst_w: i32,
    dst_h: i32,
) {
    if img.w == 0 || img.h == 0 || dst_w <= 0 || dst_h <= 0 {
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

fn blit_contain(c: &mut Canvas, img: &Image, box_x: i32, box_y: i32, box_w: i32, box_h: i32) {
    if img.w == 0 || img.h == 0 || box_w <= 0 || box_h <= 0 {
        return;
    }
    let iw = img.w as i32;
    let ih = img.h as i32;
    let (dw, dh) = if iw.saturating_mul(box_h) <= ih.saturating_mul(box_w) {
        let dh = box_h;
        let dw = iw.saturating_mul(box_h) / ih.max(1);
        (dw.max(1), dh)
    } else {
        let dw = box_w;
        let dh = ih.saturating_mul(box_w) / iw.max(1);
        (dw, dh.max(1))
    };
    let ox = box_x + (box_w - dw) / 2;
    let oy = box_y + (box_h - dh) / 2;
    blit_dest(c, img, ox, oy, dw, dh);
}

/// Blit the left `width` columns of `img` (progress-frame crop by real pixel width).
fn blit_cropped(c: &mut Canvas, img: &Image, dst_x: i32, dst_y: i32, width: i32) {
    if img.w == 0 || img.h == 0 || width <= 0 {
        return;
    }
    let copy_w = width.min(img.w as i32).min(CAMPAIGN_PROGRESS_MAX_W);
    let copy_h = (img.h as i32).min(CAMPAIGN_PROGRESS_H);
    let cw = c.w as i32;
    let ch = c.h as i32;
    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + copy_w).min(cw);
    let y1 = (dst_y + copy_h).min(ch);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for row in 0..(y1 - y0) {
        let sy = row as usize;
        if sy >= img.h {
            break;
        }
        let dy = (y0 + row) as usize;
        for col in 0..(x1 - x0) {
            let sx = (col + (x0 - dst_x)) as usize;
            if sx >= img.w {
                break;
            }
            let si = (sy * img.w + sx) * 4;
            if img.pixels[si + 3] == 0 {
                continue;
            }
            let dx = (x0 + col) as usize;
            let di = (dy * c.w + dx) * 4;
            c.pixels[di..di + 4].copy_from_slice(&img.pixels[si..si + 4]);
        }
    }
}

#[cfg(test)]
mod tests;
