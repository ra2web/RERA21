//! Native right-side battlefield HUD: sidebar chrome, production, radar, menu.

mod cameo;
pub(crate) use cameo::new_construction_options;
mod clocks;
mod counter;
mod indicators;
mod notices;
pub(crate) use notices::SelectionNotice;
mod panel;
pub(crate) use panel::{PanelCommand, PanelPage};
mod radar;
mod radar_events;
mod saved;
mod tabs;
mod theme;
use theme::TouchStyle;
pub(crate) use theme::TouchTheme;
pub(crate) mod touch;
mod transmission;
pub(crate) use saved::SavedSidebar;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use web_time::{Duration, Instant};

use cameo::{
    CameoRulesMeta, CameoStripOrder, TAB_DEFENSE, TAB_INFANTRY, TAB_STRUCTURES, TAB_VEHICLE,
    build_cameo_title, cameo_clock_frame, cameo_queue_overlay, cameo_status_word,
    clamp_cameo_page_offset, ensure_cameo_rules_meta, fallback_sort_key, guess_cameo_shp,
    normalize_type_id, quantity_label_offset, reconcile_catalog_items, resolve_cameo_shp_name,
    same_type_id, show_cameo_quantity, sort_key_for_card, status_label_offset, support_cameo_title,
    support_display_name,
};
use indicators::{PowerMeter, RadarCover, power_title};
use radar::{RadarScreen, RadarSources, VisionSnap};
pub(crate) use radar::{Spot as RadarSpot, camera_over};
use radar_events::{CUE_RADAR_EVENT, RadarEventState};

use rera21_assets::ini::Ini;
use rera21_assets::pal::{Palette, parse_csf};
use rera21_assets::shp::Shp;
#[cfg(test)]
use rera21_match::battle::UnitDto;
use rera21_match::battle::support::SupportView;
use rera21_match::battle::{
    BattleResponse, BridgeRepairCue, Card, Current, Power, QueueView, Request,
};
use rera21_match::mission::MissionStatus;

use crate::canvas::{Canvas, Image, as_pixels_mut};
use crate::input::{Input, Mode};
use crate::library::Library;
use crate::terrain::Terrain;

const CANVAS_W: i32 = 1280;
const CANVAS_H: i32 = 960;
const BATTLE_W: i32 = 1112;
pub(crate) const SIDEBAR_W: i32 = 168;
const SIDEBAR_X: i32 = BATTLE_W;

/// Contract probe points for the top chrome pair (allied layout).
#[cfg(test)]
const BRIEFING_CONTRACT_X: i32 = 1145;
#[cfg(test)]
const BRIEFING_CONTRACT_Y: i32 = 35;
#[cfg(test)]
const OPTIONS_CONTRACT_X: i32 = 1234;
#[cfg(test)]
const OPTIONS_CONTRACT_Y: i32 = 34;
const DIPLO_FALLBACK_W: i32 = 72;
const DIPLO_FALLBACK_H: i32 = 24;
const OPT_FALLBACK_W: i32 = 72;
const OPT_FALLBACK_H: i32 = 24;
const CREDITS_FALLBACK_H: i32 = 28;

const CAMEO_COLUMNS: usize = 2;
const CAMEO_COLUMN_GAP: i32 = 3;
const CAMEO_ROW_GAP: i32 = 2;
const SIDEBAR_CARD_X: i32 = 22;
const SIDEBAR_CARD_Y: i32 = 1;
const PAGE_BUTTON_X: i32 = 38;
const PAGE_BUTTON_Y: i32 = 7;
/// Top left of the small map window inside the radar art.
const RADAR_WINDOW: (i32, i32) = (16, 1);
/// Margins of a transmission inside the radar art.
const FILM_INSET_LEFT: i32 = 13;
const FILM_INSET_RIGHT: i32 = 15;
const CAMEO_FALLBACK_W: i32 = 60;
const CAMEO_FALLBACK_H: i32 = 48;
const CREDITS_TEXT_LEFT: i32 = 15;
const CLOCK_TEXT_RIGHT: i32 = 10;
use crate::config::MAX_SPEED as SLIDER_MAX_SPEED;
const CUE_TAB: u32 = 114;
const CUE_ICON_FLASH: u32 = 115;

const COLOR_GOLD: [u8; 4] = [231, 216, 120, 255];
/// Cameo clock overlay opacity numerator/denominator (source α × 1/2).
const CLOCK_ALPHA_NUM: u16 = 1;
const CLOCK_ALPHA_DEN: u16 = 2;
// One line box for both scripts. The status uses a full ideograph, while
// the narrower production counter shares its background and vertical centre.
const CAMEO_STATUS_SIZE: u32 = 16;
const CAMEO_COUNT_SIZE: u32 = 12;
const CAMEO_BADGE_LINE: i32 = 17;
const TIP_FONT_SIZE: u32 = 15;
const TIP_PAD_X: i32 = 4;
const TIP_PAD_Y: i32 = 2;
const TIP_SHOW_DELAY: Duration = Duration::from_secs(1);
const TIP_HIDE_AFTER: Duration = Duration::from_secs(10);

const CHROME_NAMES: &[&str] = &[
    "credits.shp",
    "top.shp",
    "radar.shp",
    "radary.shp",
    "side1.shp",
    "side2.shp",
    "side2b.shp",
    "side3.shp",
    "addon.shp",
    "tab00.shp",
    "tab01.shp",
    "tab02.shp",
    "tab03.shp",
    "diplobtn.shp",
    "optbtn.shp",
    "repair.shp",
    "sell.shp",
    "r-up.shp",
    "r-dn.shp",
    "powerp.shp",
    "gclock2.shp",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SidebarReadout {
    Funds,
    Elapsed(u32),
    Both(u32),
}

impl SidebarReadout {
    pub(crate) fn for_seat(observer: bool, show_clock: bool, seconds: u32) -> Self {
        match (observer, show_clock) {
            (true, _) => Self::Elapsed(seconds),
            (false, true) => Self::Both(seconds),
            (false, false) => Self::Funds,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy)]
pub(crate) enum BattleAlert {
    Base = 3,
    Harvester = 4,
    Sensed = rera21_match::battle::SensorCue::EVENT_TYPE,
    UnitLost = 7,
    UnitRepaired = 8,
    Infiltration = 9,
    BuildingCaptured = 10,
    ConstructionComplete = 12,
    StructureAbandoned = 15,
}

/// The sidebar uses logical canvas pixels. The radar frame represents
/// world pixels and can change independently when the player zooms.
struct Viewport {
    field_left: i32,
    sidebar_x: i32,
    field: (i32, i32),
}

impl Viewport {
    fn notice_width(&self) -> i32 {
        self.sidebar_x - self.field_left
    }
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            field_left: 0,
            sidebar_x: BATTLE_W,
            field: (BATTLE_W, crate::game::BAR_Y0),
        }
    }
}

/// A sidebar press that starts local targeting without issuing an order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetPrompt {
    Placement,
    Support,
}

/// Right-side HUD with pause / menu overlays and production controls.
#[derive(Default)]
pub struct Hud {
    ui: crate::config::UiLanguage,
    touch: Option<Box<touch::Sidebar>>,
    touch_style: std::cell::OnceCell<Box<TouchStyle>>,
    viewport: Viewport,
    pub paused: bool,
    pub menu: bool,
    panel: panel::Panel,
    notices: Vec<notices::Notice>,
    transmission: transmission::Queue,
    mission_revision: Option<u32>,
    pub return_to_menu: bool,
    pub(crate) active_tab: u8,
    page_offset: usize,
    row_inset: RowInset,
    tabs: tabs::Tabs,
    assets: Option<HudAssets>,
    hits: Vec<HitRegion>,
    catalog_grid: Option<CatalogGrid>,
    // A repeated press before the next presentation must not cancel a new hold.
    pending_pause: HashSet<String>,
    disabled_build: Option<String>,
    tip: String,
    /// Last painted tip plate in canvas pixels; `None` while tip is hidden.
    tip_bounds: Option<(i32, i32, i32, i32)>,
    /// Stable hover identity (ignores live title text such as timers).
    tip_hover_id: TipHoverId,
    tip_hover_at: Option<Instant>,
    tip_shown_at: Option<Instant>,
    tip_last_pos: Option<(i32, i32)>,
    /// After click / 10s auto-hide: stay quiet until the pointer moves.
    tip_suppress: bool,
    /// Scripted capture time. Interactive play uses the monotonic clock.
    ui_clock: Option<Instant>,
    notice_epoch: Option<Instant>,
    icon_flashes: HashMap<String, u32>,
    last_cue_seq: u32,
    side: u8,
    /// Skirmish seat color index `0..7` by raw unit `side`; empty seats stay `None`.
    /// Absent / all-`None` keeps campaign radar greens and reds.
    seat_colors: Box<[Option<u8>]>,
    seat_palette: crate::art::SeatPalette,
    /// Small-map colour of civilian objects without a campaign house.
    civilian_dot: [u8; 4],
    campaign_ink: Option<[u8; 4]>,
    radar_screen: RadarScreen,
    radar_signal: Option<bool>,
    radar_sources: RadarSources,
    radar_cover: RadarCover,
    power_meter: PowerMeter,
    grid_caption: Option<(Power, String)>,
    /// Mission cue 55 radar alerts (dedupe / expiry / visibility).
    radar_events: RadarEventState,
    /// Support list keys cached only when the live list identity changes.
    support_keys: Vec<String>,
    target_prompt: Option<TargetPrompt>,
    /// Sound of the sidebar button under the last click. Its key is silent.
    button_sound: Option<&'static str>,
    tactical_timers: clocks::Panel,
    support_order: Vec<usize>,
    /// Retained production strip order per sidebar tab (survivors keep seats).
    cameo_strips: CameoStripOrder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitKind {
    Briefing,
    Options,
    Repair,
    Sell,
    Tab(u8),
    PageUp,
    PageDown,
    Radar,
    Build {
        ready: bool,
        paused: bool,
        is_head: bool,
        queued: bool,
        quantity: usize,
        enabled: bool,
    },
    /// Sidebar support cameo by live list index; key resolved at click time.
    Support {
        index: usize,
        ready: bool,
        paused: bool,
        remaining: u32,
    },
    Consume,
}

impl HitKind {
    /// Escape / crest menu paths stay available while a mission locks play input.
    fn menu_while_locked(self) -> bool {
        matches!(self, Self::Briefing | Self::Options)
    }
}

pub(crate) fn mission_input_locked(state: &BattleResponse) -> bool {
    matches!(
        state,
        BattleResponse::State {
            mission: Some(m),
            ..
        } if m.input_locked
    )
}

#[derive(Clone, Debug)]
struct HitRegion {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    kind: HitKind,
    type_id: String,
    title: String,
    catch_all: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SeatHint {
    number: u8,
    team: u8,
    country: u8,
    friendly: bool,
}

/// Tip hover identity without per-frame `format!` / normalize allocations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum TipHoverId {
    #[default]
    None,
    Build(String),
    Support(usize),
    Other(i32, i32),
    Bar(&'static str),
    Field(u32, Option<SeatHint>),
}

/// A press follows the control that was actually shown, not whichever
/// control later occupies the release pixel. Queue progress can change.
pub(crate) struct PressedControl {
    identity: TipHoverId,
    kind: std::mem::Discriminant<HitKind>,
    menu: bool,
}

impl PressedControl {
    /// Queue orders use the press edge. Other controls confirm on release.
    pub(crate) fn on_press(&self) -> bool {
        !self.menu && matches!(self.identity, TipHoverId::Build(_))
    }
}

struct ShpArt {
    w: i32,
    h: i32,
    frames: Vec<Image>,
    copies: Vec<Option<Box<[SheetSpan]>>>,
}

/// A decoded sidebar frame has immutable binary coverage. Keep only opaque
/// stretches. Clipped, translucent and fragmented frames use the normal blitter.
struct SheetSpan {
    row: u16,
    x: u16,
    len: u16,
}

fn sheet_spans(img: &Image) -> Option<Box<[SheetSpan]>> {
    if img.w == 0 || img.w > u16::MAX as usize || img.h > u16::MAX as usize {
        return None;
    }
    let mut runs = Vec::new();
    for (y, row) in img.pixels.chunks_exact(img.w * 4).enumerate() {
        let mut x = 0;
        while x < img.w {
            match row[x * 4 + 3] {
                0 => x += 1,
                255 => {
                    let start = x;
                    x += 1;
                    while x < img.w && row[x * 4 + 3] == 255 {
                        x += 1;
                    }
                    // Never spend more on indexing than the source plane.
                    if runs.len() >= img.pixels.len() / std::mem::size_of::<SheetSpan>() {
                        return None;
                    }
                    runs.push(SheetSpan {
                        row: y as u16,
                        x: start as u16,
                        len: (x - start) as u16,
                    });
                }
                _ => return None,
            }
        }
    }
    Some(runs.into_boxed_slice())
}

impl ShpArt {
    fn blit(&self, c: &mut Canvas, frame: usize, x: i32, y: i32) {
        let index = if frame < self.frames.len() { frame } else { 0 };
        let Some(img) = self.frames.get(index) else {
            return;
        };
        if let Some(Some(spans)) = self.copies.get(index)
            && x >= 0
            && y >= 0
            && x as usize + img.w <= c.w
            && y as usize + img.h <= c.h
        {
            let dst = y as usize * c.w + x as usize;
            for span in spans {
                let col = usize::from(span.x);
                let row = usize::from(span.row);
                let bytes = usize::from(span.len) * 4;
                let src = (row * img.w + col) * 4;
                let out = (dst + row * c.w + col) * 4;
                c.pixels[out..out + bytes].copy_from_slice(&img.pixels[src..src + bytes]);
            }
        } else {
            c.blit(img, x, y);
        }
    }
}

struct HudAssets {
    game_font: Option<counter::GameFont>,
    cameo_pal: Option<Palette>,
    missing_cameo: std::cell::OnceCell<Option<CameoImage>>,
    unavailable: Option<Image>,
    sheets: HashMap<String, ShpArt>,
    // Each variant is loaded at first use, including negative lookups.
    cameos: CameoCache,
    cameo_size: Option<(i32, i32)>,
    art_ini: Ini,
    rules_ini: Ini,
    message_delay: Duration,
    /// Lowercase CSF keys → localized strings (UIName / Name:… for cameos).
    csf: HashMap<String, String>,
    /// Rules + CSF derived cameo sort / hover labels; filled once per type id.
    cameo_meta: HashMap<String, CameoRulesMeta>,
    /// TXT_READY from the language table (English fallback when missing).
    ready_label: String,
    /// TXT_HOLD from the language table (English fallback when missing).
    hold_label: String,
}

impl Hud {
    // A resource stack can change while the faction stays the same.
    fn invalidate_touch_style(&mut self) {
        self.touch_style.take();
        if let Some(sidebar) = self.touch.as_mut() {
            sidebar.reset_skin();
        }
    }

    pub(crate) fn touch_theme(&self) -> (TouchTheme, bool) {
        let style = self
            .touch_style
            .get_or_init(|| Box::new(TouchStyle::load(self)));
        (style.theme, style.zh)
    }

    fn radar_sheet(&self) -> &'static str {
        if self.side == 2 && self.sheet("radary.shp").is_some() {
            "radary.shp"
        } else {
            "radar.shp"
        }
    }

    pub(crate) fn set_viewport(&mut self, left: i32, width: i32, field: (i32, i32)) {
        let old_width = self.viewport.notice_width();
        self.viewport.field = field;
        self.viewport.field_left = left;
        let width = width.max(left + 1);
        let dx = width - self.viewport.sidebar_x;
        self.viewport.sidebar_x = width;
        if self.viewport.notice_width() < old_width {
            self.rewrap_notices();
        }
        if dx == 0 {
            return;
        }
        // Mouse events can arrive before the next draw. Move the retained
        // control rectangles and the origins used for tab changes together.
        for hit in &mut self.hits {
            hit.x += dx;
        }
        if let Some(grid) = &mut self.catalog_grid {
            grid.origin.0 += dx;
        }
        self.clear_hover_tip_state();
    }

    /// None indicates a snapshot without authoritative radar state.
    pub(crate) fn set_radar_signal(&mut self, online: Option<bool>) {
        self.radar_signal = online;
    }

    /// Bind sidebar chrome / cameo sort side once at battle start (0 Allied, 1 Soviet, 2 Yuri).
    /// Opening faction owns the skin; capture / E1 must not retune chrome or strip order.
    pub fn set_side(&mut self, faction: u8) {
        let side = if faction > 2 { 0 } else { faction };
        if self.side != side {
            self.cameo_strips = CameoStripOrder::default();
            self.radar_cover = RadarCover::default();
            self.power_meter = PowerMeter::default();
            self.side = side;
            self.invalidate_touch_style();
            if let Some(numbers) = self.assets.as_mut().and_then(|a| a.game_font.as_mut()) {
                numbers.tint(sidebar_ink(side));
            }
        }
    }

    pub(crate) fn set_campaign_ink(&mut self, ink: [u8; 4]) {
        self.campaign_ink = Some(ink);
    }

    pub(crate) fn seat_ink(&self, side: u8) -> Option<[u8; 4]> {
        let index = self.seat_colors.get(usize::from(side)).copied().flatten()?;
        Some(self.seat_palette.color(index))
    }

    /// Bind minimap ownership colors by raw side for skirmish.
    /// Index by raw owner side. Reserved and closed slots remain empty.
    pub fn set_seat_colors(&mut self, colors: [Option<u8>; rera21_profiles::seats::SIDE_SLOTS]) {
        self.campaign_ink = None;
        self.seat_colors = Box::new(colors);
    }

    #[cfg(test)]
    /// Draw sidebar chrome, production, radar, mission tips, and menu overlay.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        state: &BattleResponse,
        input: &Input,
        speed: u32,
        land: &Terrain,
        cam: (i32, i32),
    ) {
        let _ = self.draw_battle(
            c,
            lib,
            state,
            input,
            speed,
            land,
            cam,
            None,
            None,
            SidebarReadout::Funds,
            None,
        );
    }

    /// Draw the sidebar and report a new radar opening (true) or closing (false).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_battle(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        state: &BattleResponse,
        input: &Input,
        speed: u32,
        land: &Terrain,
        cam: (i32, i32),
        bar_tip: Option<(&'static str, &'static str)>,
        hovered: Option<u32>,
        readout: SidebarReadout,
        owners: Option<(&rera21_match::battle::BattleSession, &crate::art::Art)>,
    ) -> Option<bool> {
        self.ensure_assets(lib);
        self.pending_pause.clear();
        self.hits.clear();
        self.catalog_grid = None;
        if self.menu {
            self.draw_panel(
                c,
                lib,
                input.hover,
                speed,
                owners.map(|(session, _)| session),
            );
            return None;
        }

        let BattleResponse::State {
            tick,
            units,
            credits,
            catalog,
            current,
            queues,
            power,
            vision,
            mission,
            support,
            ..
        } = state
        else {
            self.draw_fallback_strip(c);
            return None;
        };

        // Side is fixed at startup via `set_side`; never re-guess from live units.
        self.sync_tabs(state, owners.map(|(session, _)| session));
        self.apply_mission_cues(mission, *tick);
        self.radar_events.animate(land.radar(), *tick);

        let sx = self.viewport.sidebar_x;
        let credits_h = self.art_h("credits.shp", CREDITS_FALLBACK_H);
        let top_h = self.art_h("top.shp", 32);
        let now = self.ui_now();
        let radar_name = self.radar_sheet();
        let radar_h = self.art_h(radar_name, 110);
        let side1_h = self.art_h("side1.shp", 48);
        let side2_h = self.art_h("side2.shp", 50).max(1);
        let side3_h = self.art_h("side3.shp", 24);

        let radar_y = credits_h + top_h;
        let sidebar_start_y = radar_y + radar_h;
        let first_repeater_y = sidebar_start_y + side1_h;
        let repeater_count = ((CANVAS_H - first_repeater_y - side3_h) / side2_h).max(0) as usize;
        let sidebar_end_y = first_repeater_y + side2_h * repeater_count as i32;
        let power_column_h = (sidebar_end_y - first_repeater_y).max(0);

        let mission_offline = mission.as_ref().is_some_and(|m| m.radar_offline);
        let empty_rules = Ini::default();
        let rules = self
            .assets
            .as_ref()
            .map(|a| &a.rules_ini)
            .unwrap_or(&empty_rules);
        let available = !mission_offline
            && self
                .radar_signal
                .unwrap_or_else(|| self.radar_sources.online(units, power, rules));
        let frames = self.sheet(radar_name).map_or(0, |art| art.frames.len());
        let radar_change = self
            .radar_cover
            .update(available, frames, now)
            .then_some(available);
        let shown = owners.map_or(*credits, |(session, _)| session.displayed_credits());
        let mobile = self.draw_touch_base(c, input, shown, readout, *tick);
        if sx >= c.w as i32 {
            self.draw_tactical_timers(c, owners, mission.as_deref());
            self.clear_hover_tip_state();
            return radar_change;
        }
        let radar_live = self.radar_cover.live();
        if mobile.is_none() {
            self.blit_sheet(c, "credits.shp", 0, sx, 0);
            self.blit_sheet(c, "top.shp", 0, sx, credits_h);
            self.blit_sheet(c, radar_name, self.radar_cover.frame, sx, radar_y);

            self.blit_sheet(c, "side1.shp", 0, sx, sidebar_start_y);
            for i in 0..repeater_count {
                let y = first_repeater_y + side2_h * i as i32;
                self.blit_sheet(c, "side2b.shp", 0, sx, y);
                self.blit_sheet(c, "side2.shp", 0, sx, y);
            }
            self.blit_sheet(c, "side3.shp", 0, sx, sidebar_end_y);
            self.blit_sheet(c, "addon.shp", 0, sx, sidebar_end_y + side3_h);

            self.draw_credits_clock(c, credits_h, shown, readout);
        }

        let visible = mobile.is_none_or(|g| g.radar.is_some());
        let film = mobile.and_then(|g| g.radar).map_or_else(
            || film_window(sx, radar_y, self.art_w(radar_name, SIDEBAR_W), radar_h),
            |r| r.tuple(),
        );
        let transmitting = visible && self.draw_transmission(c, lib, film, now);
        let window = mobile
            .and_then(|g| g.radar)
            .map_or((sx + RADAR_WINDOW.0, radar_y + RADAR_WINDOW.1), |r| {
                (r.x, r.y)
            });
        if visible && radar_live && !transmitting {
            if mobile.is_some() {
                c.rect(
                    window.0,
                    window.1,
                    crate::terrain::radar::WINDOW.0,
                    crate::terrain::radar::WINDOW.1,
                    [4, 8, 11, 255],
                );
            }
            let assets = self.assets.as_ref();
            let rules = assets.map_or(&empty_rules, |a| &a.rules_ini);
            let vision = vision.as_ref().map(|v| VisionSnap {
                width: v.width,
                height: v.height,
                revision: v.revision,
                bits: v.bits.packed(),
            });
            let scene = radar::Scene {
                window,
                land,
                units,
                owners,
                vision,
                tick: *tick,
                cam,
                field: self.viewport.field,
                rules,
                trim: self.control_ink(),
            };
            let (seats, palette, local) =
                (&self.seat_colors, &self.seat_palette, self.campaign_ink);
            let civilian = self.civilian_dot;
            self.radar_screen
                .draw(c, &scene, &self.radar_events, |side| match side {
                    3 => civilian,
                    _ => radar::seat_rgba(side, seats, palette, local),
                });
            if mobile.is_some_and(|g| g.radar_scale() == 2) {
                let (w, h) = crate::terrain::radar::WINDOW;
                touch::double(c, window.0, window.1, w, h);
            }
        }
        let (ppx, ppy) = side_power_pos(self.side);
        let column = (sx + ppx, first_repeater_y, power_column_h + ppy);
        let rated = owners.map_or_else(
            || power.output.saturating_add(power.drain),
            |(session, _)| session.rated_power(),
        );
        let touch_cards = if let Some(g) = mobile {
            let meter = g.power(self.art_w("powerp.shp", 8));
            self.draw_power_column(
                c,
                (meter.x, meter.y, meter.h),
                power,
                rated,
                input.hover,
                now,
            );
            touch::double(c, meter.x, meter.y, meter.w, meter.h);
            Some(g.cards(meter))
        } else {
            self.draw_power_column(c, column, power, rated, input.hover, now);
            None
        };
        if visible && radar_live && !transmitting {
            let scale = mobile.map_or(1, |g| g.radar_scale());
            self.push_hit(region(
                window.0,
                window.1,
                crate::terrain::radar::WINDOW.0 * scale,
                crate::terrain::radar::WINDOW.1 * scale,
                HitKind::Radar,
                "",
                "",
            ));
        } else if visible {
            self.push_hit(region(
                film.0,
                film.1,
                film.2,
                film.3,
                HitKind::Consume,
                "",
                "",
            ));
        }

        let support_list = support.as_ref().map(|s| s.as_ref()).unwrap_or(&[]);
        self.sync_support_cache(support_list);
        let repair = if let Some(g) = mobile {
            self.touch_controls(g);
            None
        } else {
            let (dip_x, dip_y) = side_diplo_pos(self.side);
            let diplo_x = sx + dip_x;
            let diplo_y = credits_h + dip_y;
            let diplo_w = self.art_w("diplobtn.shp", DIPLO_FALLBACK_W).max(1);
            let diplo_h = self.art_h("diplobtn.shp", DIPLO_FALLBACK_H).max(1);
            let opt_x = diplo_x + diplo_w;
            let opt_w = self.art_w("optbtn.shp", OPT_FALLBACK_W).max(1);
            let opt_h = self.art_h("optbtn.shp", OPT_FALLBACK_H).max(1);
            let top_band_y = credits_h;
            let top_band_h = top_h.max(1);
            // Opaque SHP bounds clipped to the top strip — dead chrome must not claim briefing/options.
            let menu_box = clip_hit_to_band(
                visible_sheet_hit(
                    self.sheet("diplobtn.shp"),
                    0,
                    diplo_x,
                    diplo_y,
                    diplo_w,
                    diplo_h,
                ),
                sx,
                top_band_y,
                SIDEBAR_W,
                top_band_h,
            );
            let pause_box = clip_hit_to_band(
                visible_sheet_hit(self.sheet("optbtn.shp"), 0, opt_x, diplo_y, opt_w, opt_h),
                sx,
                top_band_y,
                SIDEBAR_W,
                top_band_h,
            );
            self.blit_sheet(c, "diplobtn.shp", 0, diplo_x, diplo_y);
            self.blit_sheet(c, "optbtn.shp", 0, opt_x, diplo_y);
            if menu_box.2 > 0 && menu_box.3 > 0 {
                self.push_hit(region(
                    menu_box.0,
                    menu_box.1,
                    menu_box.2,
                    menu_box.3,
                    HitKind::Briefing,
                    "",
                    self.briefing_tip(),
                ));
            }
            if pause_box.2 > 0 && pause_box.3 > 0 {
                self.push_hit(region(
                    pause_box.0,
                    pause_box.1,
                    pause_box.2,
                    pause_box.3,
                    HitKind::Options,
                    "",
                    self.panel_text("tip:optionsbutton", self.ui.text("选项", "Options")),
                ));
            }

            let (rx, ry) = side_repair_pos(self.side);
            let repair_x = sx + rx;
            let repair_y = sidebar_start_y + ry;
            let repair_frame = usize::from(matches!(input.mode, Mode::Repair));
            self.blit_sheet(c, "repair.shp", repair_frame, repair_x, repair_y);
            let repair_w = self.art_w("repair.shp", 30).max(1);
            let repair_h = self.art_h("repair.shp", 24).max(1);
            let sell_x = repair_x + repair_w;
            let sell_frame = usize::from(matches!(input.mode, Mode::Sell));
            self.blit_sheet(c, "sell.shp", sell_frame, sell_x, repair_y);
            let sell_w = self.art_w("sell.shp", 30).max(1);

            let tab_names = ["tab00.shp", "tab01.shp", "tab02.shp", "tab03.shp"];
            let (tx0, ty0) = side_tab_pos(self.side);
            let tab_spacing = i32::from(self.side == 0);
            let tab0_h = self.art_h("tab00.shp", 22);
            let mut tab_x = sx + tx0;
            let tab_y = first_repeater_y - tab0_h + ty0;
            for i in 0..4u8 {
                let name = tab_names[i as usize];
                let frame = self.tabs.frame(i, self.active_tab, *tick);
                self.blit_sheet(c, name, frame, tab_x, tab_y);
                let tw = self.art_w(name, 36);
                let th = self.art_h(name, 22);
                let (kind, title) = if self.tabs.has_items(i) {
                    (HitKind::Tab(i), Cow::Borrowed(self.tab_title(i)))
                } else {
                    let disabled =
                        self.panel_text("tip:disabled", self.ui.text("不可用", "Unavailable"));
                    let title = format!("{}\n({disabled})", self.tab_title(i));
                    (HitKind::Consume, Cow::Owned(title))
                };
                let hit = region(tab_x, tab_y, tw, th, kind, "", &title);
                self.push_hit(hit);
                tab_x += tw + tab_spacing;
            }

            Some((repair_x, repair_y, repair_w, repair_h, sell_x, sell_w))
        };
        let (slots, origin, size) = if let Some((slots, first)) = touch_cards {
            (slots, (first.x, first.y), (first.w, first.h))
        } else {
            (
                CAMEO_COLUMNS * repeater_count,
                (sx + SIDEBAR_CARD_X, first_repeater_y + SIDEBAR_CARD_Y),
                self.cameo_cell_size(),
            )
        };
        let grid = CatalogGrid {
            first: self.hits.len(),
            slots,
            scroll_y: sidebar_end_y + PAGE_BUTTON_Y,
            origin,
            size,
            tab: self.active_tab,
            page: self.page_offset,
            inset: self.row_inset,
            total: 0,
        };
        self.layout_catalog(
            Some((c, lib)),
            grid,
            catalog,
            queues.as_deref(),
            current.as_deref(),
            support_list,
            *tick,
            owners.map(|(session, _)| session),
        );

        if let Some((repair_x, repair_y, repair_w, repair_h, sell_x, sell_w)) = repair {
            // After slots so repair/sell win over overlapping empty cameo hits.
            self.push_hit(region(
                repair_x,
                repair_y,
                repair_w,
                repair_h,
                HitKind::Repair,
                "",
                self.panel_text("txt_repair_mode", "Repair Mode"),
            ));
            self.push_hit(region(
                sell_x,
                repair_y,
                sell_w,
                repair_h,
                HitKind::Sell,
                "",
                self.panel_text("txt_sell_mode", "Sell Mode"),
            ));
        }
        self.push_hit(HitRegion {
            x: sx,
            y: 0,
            w: mobile.map_or(SIDEBAR_W, |g| g.body.w),
            h: CANVAS_H,
            kind: HitKind::Consume,
            type_id: String::new(),
            title: String::new(),
            catch_all: true,
        });

        self.draw_tactical_timers(c, owners, mission.as_deref());
        if self.paused && !self.menu {
            c.text("PAUSED", 24, 24, 18, COLOR_GOLD);
        }

        if mission.as_ref().is_some_and(|m| m.input_locked) {
            self.draw_build_badges(c);
            self.clear_hover_tip_state();
            return radar_change;
        }

        // Draw the rim after mobile card expansion so all four edges remain visible.
        let tip_geom = self
            .hit_at(input.hover.0, input.hover.1)
            .filter(|h| input.drag.is_none() && !h.catch_all && !h.title.is_empty())
            .map(|h| {
                if matches!(h.kind, HitKind::Build { .. } | HitKind::Support { .. }) {
                    c.outline(h.x, h.y, h.w, h.h, self.control_ink());
                }
                (h.x, h.y, h.w, h.h)
            });
        self.draw_build_badges(c);
        if !self.panel.tooltips || input.drag.is_some() {
            self.clear_hover_tip_state();
        } else if let Some((hx, hy, hw, hh)) = tip_geom {
            self.update_hover_tip(c, input.hover, hx, hy, hw, hh);
        } else if let Some((key, fallback)) = bar_tip {
            let id = TipHoverId::Bar(key);
            let changed = (self.tip_hover_id != id).then_some(id);
            if self.tip_ready(input.hover, changed) {
                if self.tip.is_empty() {
                    self.tip = self.panel_text(key, fallback).to_owned();
                }
                let face = self.assets.as_ref().and_then(|a| a.game_font.as_ref());
                let panel = TextPanel::new(&self.tip, face);
                self.tip_bounds = Some(panel.pointer(
                    c,
                    input.hover,
                    sx,
                    TipArea::Control,
                    sidebar_ink(self.side),
                ));
            }
        } else if !self.paused
            && let Some(id) = hovered
            && let Ok(i) = units.binary_search_by_key(&id, |u| u.id)
            && units[i].hp > 0
            && let Some(key) = units[i].type_id.as_deref()
        {
            let side = units[i].side;
            let hint = owners.and_then(|(session, _)| {
                let (number, team, country) = self.panel.seat_identity(side)?;
                // The sprite may intentionally conceal ownership. Never add
                // the real owner's identity to a disguised contact.
                if session.infantry_uniform(id, side).is_some() || session.camouflage(id).is_some()
                {
                    return None;
                }
                Some(SeatHint {
                    number,
                    team,
                    country,
                    friendly: session.skirmish_allied(side),
                })
            });
            self.draw_field_tip(c, input.hover, id, key, hint);
        } else {
            self.clear_hover_tip_state();
        }

        match &input.mode {
            Mode::Repair => c.text(
                "REPAIR",
                self.viewport.sidebar_x / 2 - 40,
                8,
                14,
                COLOR_GOLD,
            ),
            Mode::Sell => c.text("SELL", self.viewport.sidebar_x / 2 - 24, 8, 14, COLOR_GOLD),
            Mode::Place(id) => {
                if mobile.is_none() {
                    let label = format!("PLACE {id}");
                    c.text(&label, 16, 8, 12, COLOR_GOLD);
                }
            }
            Mode::AttackMove => c.text(
                "ATTACK MOVE",
                self.viewport.sidebar_x / 2 - 60,
                8,
                14,
                COLOR_GOLD,
            ),
            Mode::Normal | Mode::Support(_) | Mode::ChronoTarget { .. } => {}
        }
        radar_change
    }

    // Drag only within the actual strip. The page buttons may have aligned the
    // final row past the natural bottom. Allow a smooth return from there.
    pub(crate) fn scroll_cards(&mut self, delta: i32) {
        let (Some(grid), Some(g)) = (
            self.catalog_grid,
            self.touch.as_ref().and_then(|s| s.layout),
        ) else {
            return;
        };
        if grid.tab != self.active_tab || grid.slots == 0 {
            return;
        }
        let height = grid.size.1 as usize;
        let limit = (grid.total.div_ceil(g.columns) * height).saturating_sub(g.grid.h as usize);
        let current = self.page_offset / g.columns * height + self.row_inset.pixels as usize;
        let next = current
            .saturating_add_signed(delta as isize)
            .min(limit.max(current));
        self.page_offset = next / height * g.columns;
        self.row_inset = RowInset {
            pixels: (next % height) as i32,
            height: grid.size.1,
        };
    }

    pub(crate) fn scroll_wheel(&mut self, lines: f32) {
        if let Some(grid) = self.catalog_grid
            && self.touch.is_some()
        {
            self.scroll_cards((-lines * grid.size.1 as f32).round() as i32);
        } else {
            self.scroll_sidebar(lines > 0.);
        }
    }

    fn reset_catalog_scroll(&mut self) {
        self.page_offset = 0;
        self.row_inset.pixels = 0;
    }

    pub(crate) fn scroll_sidebar(&mut self, up: bool) {
        let columns = self
            .touch
            .as_ref()
            .and_then(|s| s.layout)
            .map_or(CAMEO_COLUMNS, |g| g.columns);
        // From a partial row, Up reveals the current row and Down advances
        // to the next one. A button press never skips a row.
        if !up {
            self.page_offset = self.page_offset.saturating_add(columns);
        } else if self.row_inset.pixels == 0 {
            self.page_offset = self.page_offset.saturating_sub(columns);
        }
        self.row_inset.pixels = 0;
    }

    pub(crate) fn begin_control(&mut self, x: i32, y: i32, locked: bool) -> Option<PressedControl> {
        if !self.menu && self.hits.is_empty() {
            self.seed_contract_hits();
        }
        let hit = self
            .hit_at(x, y)
            .filter(|hit| !hit.catch_all && (!locked || hit.kind.menu_while_locked()))?;
        Some(PressedControl {
            identity: tip_hover_id_from(hit),
            kind: std::mem::discriminant(&hit.kind),
            menu: self.menu,
        })
    }

    pub(crate) fn still_over_control(&self, press: &PressedControl, x: i32, y: i32) -> bool {
        self.menu == press.menu
            && self.hit_at(x, y).is_some_and(|hit| {
                !hit.catch_all
                    && std::mem::discriminant(&hit.kind) == press.kind
                    && tip_hover_matches(&press.identity, hit)
            })
    }

    pub(crate) fn take_target_prompt(&mut self) -> Option<TargetPrompt> {
        self.target_prompt.take()
    }

    pub(crate) fn take_button_sound(&mut self) -> Option<&'static str> {
        self.button_sound.take()
    }

    pub(crate) fn take_queue_rejection(
        &mut self,
        session: Option<&rera21_match::battle::BattleSession>,
    ) -> bool {
        self.disabled_build.take().is_some_and(|id| {
            session.is_some_and(|s| !s.local_is_observer() && s.build_blocked_by_queue(&id))
        })
    }

    /// Handle a left click on HUD / menu. May mutate modes, camera, speed, flags.
    #[allow(clippy::too_many_arguments)]
    pub fn click(
        &mut self,
        x: i32,
        y: i32,
        state: &BattleResponse,
        input: &mut Input,
        speed: &mut u32,
        land: &Terrain,
        cam: &mut (i32, i32),
    ) -> Option<Request> {
        input.hover = (x, y);
        if self.menu {
            self.panel_pointer("down", x, y, speed);
            match self.panel_pointer("up", x, y, speed) {
                PanelCommand::Resume => {
                    self.dismiss_panel();
                    self.paused = false;
                }
                PanelCommand::Leave => {
                    self.dismiss_panel();
                    self.return_to_menu = true;
                }
                _ => {}
            }
            return None;
        } else if self.hits.is_empty() {
            self.seed_contract_hits();
        }

        let hit = self.clicked_hit(x, y)?;
        if mission_input_locked(state) && !hit.kind.menu_while_locked() {
            return None;
        }
        self.handle_hit(&hit, state, input, speed, land, cam, x, y)
    }

    // A hit identifies the card that was presented. Multiple inputs can
    // change the production state before the next redraw.
    fn live_build<'a>(
        &self,
        state: &'a BattleResponse,
        type_id: &str,
    ) -> Option<(&'a Card, cameo::CameoQueueOverlay<'a>)> {
        let BattleResponse::State {
            catalog,
            queues,
            current,
            ..
        } = state
        else {
            return None;
        };
        let card = catalog.iter().find(|c| same_type_id(&c.type_id, type_id))?;
        if cameo::sidebar_tab(card.tab) != self.active_tab {
            return None;
        }
        let overlay = cameo_queue_overlay(
            queues.as_deref().unwrap_or_default(),
            current.as_deref(),
            self.active_tab,
            type_id,
        );
        Some((card, overlay))
    }

    pub fn right_click(
        &mut self,
        x: i32,
        y: i32,
        state: &BattleResponse,
        shift: bool,
        input: &mut Input,
    ) -> Option<Request> {
        input.hover = (x, y);
        if self.menu || mission_input_locked(state) {
            return None;
        }
        if self.hits.is_empty() {
            self.seed_contract_hits();
        }
        let hit = self.clicked_hit(x, y)?;
        let HitKind::Build { .. } = hit.kind else {
            return None;
        };
        let type_id = hit.type_id;
        if type_id.is_empty() {
            return None;
        }

        let (_, overlay) = self.live_build(state, &type_id)?;
        if !overlay.is_head && overlay.queued_count == 0 {
            return None;
        }
        if self.pending_pause.contains(&type_id) {
            return None;
        }

        // In-progress head (not paused, not ready): pause this card only.
        if overlay.is_head && !overlay.paused && !overlay.head.map(|h| h.ready).unwrap_or(false) {
            self.pending_pause.insert(type_id.clone());
            return Some(Request::PauseBuild { type_id });
        }

        // Ready / paused / queued extras: cancel the matching type.
        if matches!(&input.mode, Mode::Place(id) if same_type_id(id, &type_id)) {
            input.mode = Mode::Normal;
        }
        if shift {
            Some(Request::CancelAllBuild { type_id })
        } else {
            Some(Request::CancelBuild {
                type_id: Some(type_id),
            })
        }
    }
}

impl Hud {
    pub(crate) fn last_alert(&self) -> Option<(i32, i32)> {
        self.radar_events.active().last().map(|a| (a.x, a.y))
    }

    /// Keyboard tab commands also pick up a completed structure, even on the
    /// current tab or when the ready button is scrolled out of view.
    /// Returns true only when starting a new placement gesture.
    pub(crate) fn tab_hotkey(
        &mut self,
        tab: u8,
        state: &BattleResponse,
        input: &mut Input,
    ) -> bool {
        if mission_input_locked(state) {
            return false;
        }
        let BattleResponse::State {
            catalog,
            queues,
            current,
            support,
            ..
        } = state
        else {
            return false;
        };
        let queues = queues.as_deref().unwrap_or_default();
        let current = current.as_deref();
        let has_support = support.as_deref().is_some_and(|items| !items.is_empty());
        if !(tab == TAB_DEFENSE && has_support)
            && !catalog
                .iter()
                .any(|c| cameo::card_visible(c, tab, queues, current))
        {
            return false;
        }
        self.sync_tabs(state, None);
        self.sidebar_command(crate::commands::Command::Tab(tab), input);
        if !matches!(tab, TAB_STRUCTURES | TAB_DEFENSE) || matches!(input.mode, Mode::Place(_)) {
            return false;
        }
        // The single-head view is only authoritative for snapshots without queues.
        let ready = if queues.is_empty() {
            current.filter(|head| head.ready)
        } else {
            queues
                .iter()
                .find(|q| q.tab == tab && q.head.ready)
                .map(|q| &q.head)
        };
        let Some(card) = ready.and_then(|head| {
            catalog
                .iter()
                .find(|c| c.tab == tab && same_type_id(&c.type_id, &head.type_id))
        }) else {
            return false;
        };
        self.pending_pause.remove(&card.type_id);
        Self::begin_placement(input, card.type_id.clone());
        true
    }

    fn begin_placement(input: &mut Input, type_id: String) {
        input.replace_selection([]);
        input.mode = Mode::Place(type_id);
    }

    pub(crate) fn sidebar_command(&mut self, cmd: crate::commands::Command, input: &mut Input) {
        use crate::commands::Command;
        match cmd {
            Command::ToggleSell | Command::ToggleRepair => {
                let mode = if cmd == Command::ToggleSell {
                    Mode::Sell
                } else {
                    Mode::Repair
                };
                if input.mode == mode {
                    input.mode = Mode::Normal;
                } else {
                    input.replace_selection([]);
                    input.mode = mode;
                }
            }
            Command::Tab(tab) if self.active_tab != tab => {
                self.active_tab = tab;
                self.reset_catalog_scroll();
            }
            Command::SidebarUp | Command::SidebarDown => {
                self.scroll_sidebar(cmd == Command::SidebarUp)
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_hit(
        &mut self,
        hit: &HitRegion,
        state: &BattleResponse,
        input: &mut Input,
        _speed: &mut u32,
        land: &Terrain,
        cam: &mut (i32, i32),
        x: i32,
        y: i32,
    ) -> Option<Request> {
        match hit.kind {
            HitKind::Briefing => {
                self.show_panel(self.briefing_page());
                None
            }
            HitKind::Options => {
                self.show_panel(PanelPage::Options);
                None
            }
            HitKind::Repair | HitKind::Sell | HitKind::Tab(_) => {
                use crate::commands::Command;
                self.button_sound = Some(match hit.kind {
                    HitKind::Tab(_) => "guitabsound",
                    _ => "genericclick",
                });
                self.sidebar_command(
                    match hit.kind {
                        HitKind::Tab(n) => Command::Tab(n),
                        HitKind::Repair => Command::ToggleRepair,
                        _ => Command::ToggleSell,
                    },
                    input,
                );
                None
            }
            HitKind::PageUp | HitKind::PageDown => {
                self.scroll_sidebar(hit.kind == HitKind::PageUp);
                None
            }
            HitKind::Radar => {
                if self.radar_cover.live()
                    && self.radar_signal != Some(false)
                    && let Some(spot) = self.radar_spot(land, x, y)
                {
                    *cam = radar::camera_over(land, spot.cell);
                }
                None
            }
            HitKind::Build { .. } => {
                let type_id = hit.type_id.clone();
                let (card, overlay) = self.live_build(state, &type_id)?;
                self.pending_pause.remove(&type_id);
                let ready = overlay.is_head && overlay.head.is_some_and(|h| h.ready);
                if ready {
                    Self::begin_placement(input, type_id);
                    self.target_prompt = Some(TargetPrompt::Placement);
                    return None;
                }
                // Start / resume leaves placement (ready card re-enters Place later).
                if matches!(input.mode, Mode::Place(_)) {
                    input.mode = Mode::Normal;
                }
                if !card.enabled && !(overlay.is_head && overlay.paused) {
                    self.disabled_build = Some(type_id);
                    return None;
                }
                Some(Request::Build { type_id })
            }
            HitKind::Support {
                index,
                ready,
                paused,
                remaining,
            } => {
                // Snapshot gate first; live state.support validates key + availability.
                if !(ready && !paused && remaining == 0) {
                    return None;
                }
                let BattleResponse::State {
                    support: Some(items),
                    ..
                } = state
                else {
                    return None;
                };
                let item = items.get(index)?;
                // Refuse when list order drifted since the last draw cache refresh.
                if self.support_keys.get(index).map(String::as_str) != Some(item.key.as_str()) {
                    return None;
                }
                if !(item.ready && !item.paused && item.remaining == 0) {
                    return None;
                }
                self.target_prompt = Some(TargetPrompt::Support);
                input.mode = Mode::Support(item.key.clone());
                None
            }
            HitKind::Consume => None,
        }
    }

    fn seed_contract_hits(&mut self) {
        self.hits.clear();
        self.catalog_grid = None;
        // Allied fallback strip: (1145,35) briefing, (1234,34) options — sprite-sized, not half-sidebar.
        let (dip_x, dip_y) = side_diplo_pos(0);
        let diplo_x = self.viewport.sidebar_x + dip_x;
        let diplo_y = CREDITS_FALLBACK_H + dip_y;
        self.push_hit(region(
            diplo_x,
            diplo_y,
            DIPLO_FALLBACK_W,
            DIPLO_FALLBACK_H,
            HitKind::Briefing,
            "",
            self.briefing_tip(),
        ));
        self.push_hit(region(
            diplo_x + DIPLO_FALLBACK_W,
            diplo_y,
            OPT_FALLBACK_W,
            OPT_FALLBACK_H,
            HitKind::Options,
            "",
            self.panel_text("tip:optionsbutton", self.ui.text("选项", "Options")),
        ));
        self.push_hit(HitRegion {
            x: self.viewport.sidebar_x,
            y: 0,
            w: SIDEBAR_W,
            h: CANVAS_H,
            kind: HitKind::Consume,
            type_id: String::new(),
            title: String::new(),
            catch_all: true,
        });
    }

    /// Read the painted controls only for explicit automation snapshots.
    pub(crate) fn report_controls(&self) -> serde_json::Value {
        let (ready_label, hold_label) = self
            .assets
            .as_ref()
            .map(|a| (a.ready_label.as_str(), a.hold_label.as_str()))
            .unwrap_or(("READY", "HOLD"));
        let cards: Vec<_> = self
            .hits
            .iter()
            .filter_map(|h| {
                let HitKind::Build {
                    ready,
                    paused,
                    is_head,
                    queued,
                    quantity,
                    enabled,
                } = h.kind
                else {
                    return None;
                };
                Some(serde_json::json!({
                    "type": h.type_id,
                    "name": h.title,
                    "label": h.title.lines().next().unwrap_or(""),
                    "center": [h.x + h.w / 2, h.y + h.h / 2],
                    "ready": ready,
                    "paused": paused,
                    "head": is_head,
                    "queued": queued,
                    "quantity": quantity,
                    "enabled": enabled
                }))
            })
            .collect();
        serde_json::json!({
            "dialog": self.panel_report(),
            "tab": self.active_tab,
            "side": self.side,
            "ready_label": ready_label,
            "hold_label": hold_label,
            "radar": {
                "frame": self.radar_cover.frame,
                "transitioning": self.radar_cover.transitioning(),
                "live": self.radar_cover.live()
            },
            "power": {
                "red_yellow_green": self.power_meter.counts(),
                "highlighted": self.power_meter.highlighted
            },
            "cards": cards,
            "tip": self.tip,
            "tip_bounds": self.tip_bounds.map(|(x, y, w, h)| vec![x, y, w, h])
        })
    }

    fn push_hit(&mut self, hit: HitRegion) {
        self.hits.push(hit);
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn set_capture_time(&mut self, time: Instant) {
        self.ui_clock = Some(time);
    }

    pub(crate) fn ui_now(&self) -> Instant {
        self.ui_clock.unwrap_or_else(Instant::now)
    }

    pub(crate) fn clear_hover_tip_state(&mut self) {
        self.tip.clear();
        self.tip_bounds = None;
        self.tip_hover_id = TipHoverId::None;
        self.tip_hover_at = None;
        self.tip_shown_at = None;
        self.tip_last_pos = None;
        self.tip_suppress = false;
    }

    // A move and button press can arrive between presentations. Anchor dismissal
    // to the clicked control so the next draw doesn't rearm its tooltip.
    fn clicked_hit(&mut self, x: i32, y: i32) -> Option<HitRegion> {
        let hit = self.hit_at(x, y).cloned();
        self.tip.clear();
        self.tip_bounds = None;
        self.tip_shown_at = None;
        self.tip_last_pos = Some((x, y));
        if let Some(h) = hit
            .as_ref()
            .filter(|h| !tip_hover_matches(&self.tip_hover_id, h))
        {
            self.tip_hover_id = tip_hover_id_from(h);
        }
        self.tip_suppress = true;
        hit
    }

    /// Only a target from the current visible battlefield can arm a name.
    /// A moving target can change under a stationary pointer.
    fn draw_field_tip(
        &mut self,
        c: &mut Canvas,
        hover: (i32, i32),
        id: u32,
        key: &str,
        hint: Option<SeatHint>,
    ) {
        let next = TipHoverId::Field(id, hint);
        let changed = (self.tip_hover_id != next).then_some(next);
        if !self.tip_ready(hover, changed) {
            return;
        }
        if self.tip.is_empty() {
            let Some(a) = self.assets.as_ref() else {
                return;
            };
            self.tip = cameo::techno_display_name(Some(&a.rules_ini), Some(&a.csf), key);
            if self.tip.is_empty() {
                self.tip_suppress = true;
                return;
            }
            if let Some(seat) = hint {
                use std::fmt::Write;
                let relation = if seat.number == 1 {
                    self.ui.text("我方", "You")
                } else if seat.friendly {
                    self.ui.text("盟友", "Ally")
                } else {
                    self.ui.text("敵方", "Enemy")
                };
                let country =
                    crate::menu::country_name(&a.rules_ini, &a.csf, usize::from(seat.country));
                write!(self.tip, "\n{}  #{:03}  {}", relation, seat.number, country).unwrap();
                if seat.team != 0 {
                    if self.ui.english_or(false) {
                        write!(self.tip, "  Team {}", seat.team).unwrap();
                    } else {
                        write!(self.tip, "  第 {} 隊", seat.team).unwrap();
                    }
                }
            }
        }
        let face = self.assets.as_ref().and_then(|a| a.game_font.as_ref());
        let panel = TextPanel::new(&self.tip, face);
        self.tip_bounds = Some(panel.pointer(
            c,
            hover,
            self.viewport.sidebar_x,
            TipArea::Battlefield,
            sidebar_ink(self.side),
        ));
    }

    fn tip_ready(&mut self, hover: (i32, i32), new_id: Option<TipHoverId>) -> bool {
        let now = self.ui_now();
        let moved = self.tip_last_pos != Some(hover);
        // A visible cameo tip tracks the slot. Moving directly off it onto
        // another control transfers the tip without another initial wait.
        let on_card = matches!(
            self.tip_hover_id,
            TipHoverId::Build(_) | TipHoverId::Support(_)
        ) && self
            .tip_shown_at
            .is_some_and(|shown| now.saturating_duration_since(shown) < TIP_HIDE_AFTER);
        self.tip_last_pos = Some(hover);
        if new_id.is_some() || (moved && !on_card) {
            let transfer = on_card && moved && !matches!(new_id, Some(TipHoverId::Field(..)));
            if let Some(id) = new_id {
                self.tip_hover_id = id;
            }
            self.tip_suppress = false;
            self.tip_hover_at = Some(now);
            self.tip_shown_at = transfer.then_some(now);
            self.tip.clear();
            self.tip_bounds = None;
        }

        if self.tip_suppress
            || (self.tip_shown_at.is_none()
                && now.saturating_duration_since(self.tip_hover_at.unwrap_or(now)) < TIP_SHOW_DELAY)
        {
            return false;
        }

        let shown_at = match self.tip_shown_at {
            Some(t) => t,
            None => {
                self.tip_shown_at = Some(now);
                now
            }
        };
        if now.saturating_duration_since(shown_at) >= TIP_HIDE_AFTER {
            self.tip.clear();
            self.tip_bounds = None;
            self.tip_shown_at = None;
            self.tip_suppress = true;
            return false;
        }

        true
    }

    fn update_hover_tip(
        &mut self,
        c: &mut Canvas,
        hover: (i32, i32),
        hx: i32,
        hy: i32,
        hw: i32,
        hh: i32,
    ) {
        let new_id = match self.hit_at(hover.0, hover.1) {
            Some(h) if !h.catch_all && !h.title.is_empty() => {
                if tip_hover_matches(&self.tip_hover_id, h) {
                    None
                } else {
                    Some(tip_hover_id_from(h))
                }
            }
            _ => Some(TipHoverId::None),
        };
        if !self.tip_ready(hover, new_id) {
            return;
        }
        // Title may refresh (support timer) without resetting the stay window.
        // Clone only when the visible text actually changes.
        let title_update = match self.hit_at(hover.0, hover.1) {
            Some(h) if !h.catch_all && !h.title.is_empty() => {
                if self.tip == h.title {
                    None
                } else {
                    Some(h.title.clone())
                }
            }
            _ => {
                self.clear_hover_tip_state();
                return;
            }
        };
        if let Some(title) = title_update {
            self.tip = title;
        }
        let face = self.assets.as_ref().and_then(|a| a.game_font.as_ref());
        let panel = TextPanel::new(&self.tip, face);
        let ink = sidebar_ink(self.side);
        self.tip_bounds = Some(match self.tip_hover_id {
            TipHoverId::Build(_) | TipHoverId::Support(_) => {
                // Anchor on the corner facing the centre of the sidebar.
                let sx = self.viewport.sidebar_x;
                let x = if hx < sx + SIDEBAR_W / 2 {
                    hx + hw - 5
                } else {
                    // Position against the text's right edge, before the trailing padding.
                    hx + 5 - (panel.w - TIP_PAD_X)
                };
                let y = if hy < CANVAS_H / 2 {
                    hy + hh - 5
                } else {
                    hy + 5 - (panel.h - 1)
                };
                let x = x.max(sx).min(sx + SIDEBAR_W - panel.w);
                panel.draw(c, x, y.clamp(0, CANVAS_H - panel.h), ink)
            }
            _ => panel.pointer(
                c,
                hover,
                self.viewport.sidebar_x + SIDEBAR_W,
                TipArea::Control,
                ink,
            ),
        });
    }

    fn hit_at(&self, x: i32, y: i32) -> Option<&HitRegion> {
        // Prefer production cards over repair/sell when tiny chrome overlaps cameos;
        // repair/sell still beat empty Consume slots.
        let mut best: Option<&HitRegion> = None;
        let mut best_rank = 0u8;
        for hit in self.hits.iter().rev() {
            if !contains(hit, x, y) {
                continue;
            }
            let rank = hit_priority(hit);
            if best.is_none() || rank > best_rank {
                best = Some(hit);
                best_rank = rank;
            }
        }
        best
    }

    fn ensure_assets(&mut self, lib: &Library) {
        if self.assets.is_some() {
            return;
        }
        self.load_assets(lib, load_ini_chain(lib, lib.rules_ini_names()));
    }

    pub(crate) fn load_assets(&mut self, lib: &Library, rules_ini: Ini) {
        self.invalidate_touch_style();
        self.notices.clear();
        self.transmission = transmission::Queue::default();
        self.mission_revision = None;
        self.notice_epoch = None;
        self.tactical_timers = clocks::Panel::default();
        self.radar_cover = RadarCover::default();
        self.radar_events.clear();
        self.radar_sources = RadarSources::default();
        self.power_meter = PowerMeter::default();
        self.grid_caption = None;
        self.radar_screen = RadarScreen::new(lib.uses_yuri_radar_events());
        let sidebar_pal = load_pal(lib, "sidebar.pal");
        let cameo_pal = load_pal(lib, "cameo.pal");
        let radar_pal = load_pal(lib, "radaryuri.pal");
        // Profile owns classic/md priority; missing names fall through the chain.
        let art_ini = load_ini_chain(lib, lib.art_ini_names());
        let csf = load_hud_csf(lib);
        let ready_label = cameo_status_word(Some(&csf), "TXT_READY", "READY");
        let hold_label = cameo_status_word(Some(&csf), "TXT_HOLD", "HOLD");
        self.radar_events
            .configure(lib.uses_yuri_radar_events(), &rules_ini);
        let mut sheets = HashMap::new();
        for name in CHROME_NAMES {
            let pal = if *name == "radary.shp" {
                radar_pal.as_ref().or(sidebar_pal.as_ref())
            } else {
                sidebar_pal.as_ref()
            };
            if let Some(mut art) = load_shp_art(lib, name, pal) {
                // Bake 0.5 source α once; draw path only blits cached frames.
                if *name == "gclock2.shp" {
                    for frame in &mut art.frames {
                        scale_image_alpha(frame, CLOCK_ALPHA_NUM, CLOCK_ALPHA_DEN);
                    }
                }
                art.copies = art.frames.iter().map(sheet_spans).collect();
                sheets.insert((*name).to_string(), art);
            }
        }
        if let Some(art) = load_shp_art(lib, "grfxtxt.shp", load_pal(lib, "grfxtxt.pal").as_ref()) {
            sheets.insert("grfxtxt.shp".into(), art);
        }
        self.seat_palette = crate::art::SeatPalette::resolve(&rules_ini);
        self.civilian_dot = crate::art::civilian_dot(&rules_ini).unwrap_or(radar::COLOR_NEUTRAL);
        self.assets = Some(HudAssets {
            game_font: lib
                .read("game.fnt")
                .ok()
                .and_then(|font| counter::GameFont::decode(font, sidebar_ink(self.side))),
            cameo_pal,
            missing_cameo: Default::default(),
            unavailable: load_slot_mask(lib),
            sheets,
            cameos: Default::default(),
            cameo_size: None,
            art_ini,
            message_delay: notices::message_delay(rules_ini.get("AudioVisual", "MessageDelay")),
            rules_ini,
            csf,
            cameo_meta: HashMap::new(),
            ready_label,
            hold_label,
        });
    }

    fn defeat_message(&self, side: u8) -> String {
        use rera21_profiles::seats::COMPACT_ROWS;
        let large = self
            .seat_colors
            .iter()
            .skip(COMPACT_ROWS + 2)
            .any(Option::is_some);
        let name = self.skirmish_player_name(side);
        let template = self.panel_text("txt_player_defeated", "%s has been defeated!");
        // The desktop lobby uses the same localized name for all computers.
        // Disambiguate them with their lobby slot, including in small games.
        let multiple_ai = self.seat_colors.iter().skip(1).flatten().nth(1).is_some();
        if (large || (side != 0 && multiple_ai))
            && let Some(number) = self.lobby_seat_number(side)
        {
            template.replacen("%s", &format!("#{number:03} {name}"), 1)
        } else {
            template.replacen("%s", name, 1)
        }
    }

    pub(crate) fn draw_outcome(
        &self,
        c: &mut Canvas,
        result: u8,
        mission: bool,
        width: i32,
        height: i32,
    ) {
        // The first pair belongs to missions. Multiplayer uses frames 2 and 3.
        let first = if mission { 0 } else { 2 };
        if let Some(image) = self
            .sheet("grfxtxt.shp")
            .and_then(|sheet| sheet.frames.get(first + usize::from(result)))
        {
            c.blit(
                image,
                (width - image.w as i32) / 2,
                (height - image.h as i32) / 2,
            );
            return;
        }
        let caption = match (mission, result) {
            (true, 0) => self.panel_text("txt_scenario_won", "Mission Accomplished"),
            (true, _) => self.panel_text("txt_scenario_lost", "Mission Failed"),
            (false, 0) => self.panel_text("txt_victorious", "Victory"),
            (false, _) => self.panel_text("txt_lost", "Game Over"),
        };
        crate::menu::font::label(
            c,
            caption,
            0,
            height / 2 - 16,
            width,
            32,
            true,
            [255, 255, 255, 255],
        );
    }

    fn sheet(&self, name: &str) -> Option<&ShpArt> {
        self.assets.as_ref()?.sheets.get(name)
    }

    fn cameo_status_labels(&self) -> (&str, &str) {
        self.assets
            .as_ref()
            .map_or(("READY", "HOLD"), |a| (&a.ready_label, &a.hold_label))
    }

    fn draw_build_badges(&self, c: &mut Canvas) {
        // Mobile badges are already part of the scaled card under the hover rim.
        if self.touch.as_ref().and_then(|s| s.layout).is_some() {
            return;
        }
        for hit in &self.hits {
            let slot = CameoSlot {
                x: hit.x,
                y: hit.y,
                w: hit.w,
                h: hit.h,
                side: self.side,
            };
            self.draw_card_badge(c, slot, &hit.kind);
        }
    }

    fn draw_card_badge(&self, c: &mut Canvas, slot: CameoSlot, kind: &HitKind) {
        let (ready, paused, count) = match *kind {
            HitKind::Build {
                ready,
                paused,
                quantity,
                is_head,
                ..
            } => (
                ready,
                paused,
                show_cameo_quantity(quantity, is_head).then_some(quantity),
            ),
            HitKind::Support { ready, paused, .. } => (ready, paused, None),
            _ => return,
        };
        let (ready_word, hold_word) = self.cameo_status_labels();
        let status = if ready {
            Some(ready_word)
        } else {
            paused.then_some(hold_word)
        };
        if status.is_some() || count.is_some() {
            let font = self.assets.as_ref().and_then(|a| a.game_font.as_ref());
            slot.badges(c, status, count, font);
        }
    }

    pub(crate) fn rules_ini(&self) -> Option<&Ini> {
        self.assets.as_ref().map(|a| &a.rules_ini)
    }

    fn art_w(&self, name: &str, fallback: i32) -> i32 {
        self.sheet(name).map(|a| a.w).unwrap_or(fallback)
    }

    fn art_h(&self, name: &str, fallback: i32) -> i32 {
        self.sheet(name).map(|a| a.h).unwrap_or(fallback)
    }

    fn blit_sheet(&self, c: &mut Canvas, name: &str, frame: usize, x: i32, y: i32) {
        let Some(art) = self.sheet(name) else {
            return;
        };
        art.blit(c, frame, x, y);
    }

    fn cameo_cell_size(&self) -> (i32, i32) {
        self.assets
            .as_ref()
            .and_then(|assets| assets.cameo_size)
            .unwrap_or((CAMEO_FALLBACK_W, CAMEO_FALLBACK_H))
    }

    fn tab_title(&self, tab: u8) -> &str {
        match tab {
            TAB_STRUCTURES => self.panel_text("tip:tab1", self.ui.text("建筑", "Structures")),
            TAB_DEFENSE => self.panel_text("tip:tab2", self.ui.text("防御", "Defense")),
            TAB_INFANTRY => self.panel_text("tip:tab3", self.ui.text("步兵", "Infantry")),
            _ => self.panel_text("tip:tab4", self.ui.text("载具", "Vehicles")),
        }
    }

    /// Bring the tabs up to date with the items on sale. This can open
    /// another tab.
    fn sync_tabs(
        &mut self,
        state: &BattleResponse,
        session: Option<&rera21_match::battle::BattleSession>,
    ) {
        let BattleResponse::State {
            catalog,
            queues,
            current,
            support,
            tick,
            ..
        } = state
        else {
            return;
        };
        let queues = queues.as_deref().unwrap_or_default();
        let support = support.as_deref().unwrap_or_default();
        let mut filled = tabs::Marks::default();
        for card in catalog.iter() {
            let tab = cameo::sidebar_tab(card.tab);
            if let Some(filled) = filled.get_mut(usize::from(tab))
                && !*filled
            {
                *filled = cameo::card_visible(card, tab, queues, current.as_deref());
            }
        }
        filled[usize::from(TAB_DEFENSE)] |= !support.is_empty();
        let open = self.tabs.refresh(filled, self.active_tab, || {
            session?
                .factory_tabs()
                .map(cameo::sidebar_tab)
                .find(|&tab| filled[usize::from(tab)])
        });
        if open != self.active_tab {
            self.active_tab = open;
            self.reset_catalog_scroll();
        }

        let mut ready = tabs::Marks::default();
        for tab in [TAB_STRUCTURES, TAB_DEFENSE] {
            ready[usize::from(tab)] = queues.iter().any(|q| q.tab == tab && q.head.ready);
        }
        let rules = self.assets.as_ref().map(|a| &a.rules_ini);
        ready[usize::from(TAB_DEFENSE)] |= self.tabs.power_ready(support, *tick, |key| {
            rules
                .and_then(|rules| rules.get(key, "FlashSidebarTabFrames"))
                .and_then(|steps| steps.trim().parse().ok())
                .unwrap_or(-1)
        });
        self.tabs.set_ready(ready, *tick);
    }

    /// Refresh support key cache only when the live list identity changes.
    fn sync_support_cache(&mut self, support: &[SupportView]) {
        let same = self.support_keys.len() == support.len()
            && self
                .support_keys
                .iter()
                .zip(support.iter())
                .all(|(k, s)| k == &s.key);
        if same {
            return;
        }
        self.support_keys.clear();
        self.support_keys
            .extend(support.iter().map(|s| s.key.clone()));
        // Keep original indices for input dispatch, even when a shorter
        // recharge moves a later registration to the front of the strip.
        self.support_order.clear();
        self.support_order.extend(0..support.len());
        let assets = self.assets.as_ref();
        self.support_order.sort_by_cached_key(|&index| {
            let item = &support[index];
            let name = assets
                .map(|a| support_display_name(Some(&a.rules_ini), Some(&a.csf), &item.key))
                .unwrap_or_else(|| item.key.clone());
            (
                item.total,
                name.encode_utf16().collect::<Vec<_>>(),
                std::cmp::Reverse(index),
            )
        });
    }

    fn draw_fallback_strip(&mut self, c: &mut Canvas) {
        c.rect(
            self.viewport.sidebar_x,
            0,
            SIDEBAR_W,
            CANVAS_H,
            [32, 32, 40, 255],
        );
        c.text("HUD", self.viewport.sidebar_x + 8, 12, 14, COLOR_GOLD);
        self.seed_contract_hits();
    }

    fn draw_credits_clock(
        &self,
        c: &mut Canvas,
        height: i32,
        credits: u32,
        readout: SidebarReadout,
    ) {
        let y = height / 2 - 3;
        let numbers = self.assets.as_ref().and_then(|a| a.game_font.as_ref());
        if let (SidebarReadout::Funds, Some(numbers)) = (readout, numbers) {
            numbers.draw(c, credits, self.viewport.sidebar_x + SIDEBAR_W / 2, true);
            return;
        }
        let ink = sidebar_ink(self.side);
        let label = |canvas: &mut Canvas, text: &str, right: Option<i32>| {
            let left = |width| {
                right.map_or(self.viewport.sidebar_x + (SIDEBAR_W - width) / 2, |x| {
                    x - width
                })
            };
            if let Some(font) = numbers
                && let Some(width) = font.width(text)
            {
                font.line(canvas, text, left(width), 2, ink);
                return;
            }
            canvas.text(text, left(text_width(text, 12)), y, 12, ink);
        };
        let text = match readout {
            SidebarReadout::Funds => credits.to_string(),
            SidebarReadout::Elapsed(seconds) => {
                let template = self
                    .assets
                    .as_ref()
                    .and_then(|a| a.csf.get("txt_time_format_hours"))
                    .map(String::as_str);
                observer_time(seconds, template)
            }
            SidebarReadout::Both(seconds) => {
                let clock = compact_time(seconds);
                let right = self.viewport.sidebar_x + SIDEBAR_W - CLOCK_TEXT_RIGHT;
                if let Some(numbers) = numbers {
                    numbers.draw(
                        c,
                        credits,
                        self.viewport.sidebar_x + CREDITS_TEXT_LEFT,
                        false,
                    );
                } else {
                    c.text(
                        &credits.to_string(),
                        self.viewport.sidebar_x + CREDITS_TEXT_LEFT,
                        y,
                        12,
                        ink,
                    );
                }
                label(c, &clock, Some(right));
                return;
            }
        };
        label(c, &text, None);
    }

    /// The selected building's readout stays attached to its projected footprint
    /// when the pointer moves away. It has no hit region or hover delay.
    pub(crate) fn draw_structure_readout(
        &mut self,
        c: &mut Canvas,
        session: &rera21_match::battle::BattleSession,
        id: u32,
        poses: &[crate::motion::Pose],
        power: &Power,
        ink: [u8; 4],
    ) {
        use rera21_match::battle::StructureReadout;
        let Some(kind) = session.structure_readout(id) else {
            return;
        };
        let Some((fw, _)) = session.structure_size(id) else {
            return;
        };
        let Some(pose) = crate::input::pose_by_id(poses, id) else {
            return;
        };
        let Some(assets) = self.assets.as_ref() else {
            return;
        };
        let title = match kind {
            StructureReadout::Primary if self.ui == crate::config::UiLanguage::English => {
                if fw == 1 { "Pri" } else { "Primary" }
            }
            StructureReadout::Primary => {
                let key = if fw == 1 { "txt_pri" } else { "txt_primary" };
                assets
                    .csf
                    .get(key)
                    .map_or(self.ui.text("主要", "Primary"), String::as_str)
            }
            StructureReadout::Grid => {
                if self
                    .grid_caption
                    .as_ref()
                    .is_none_or(|(previous, _)| previous != power)
                {
                    let format = assets.csf.get("txt_power_drain2").map(String::as_str);
                    let title = power_title(format, power).replace(['\r', '\n'], " ");
                    self.grid_caption = Some((power.clone(), title));
                }
                let Some((_, title)) = &self.grid_caption else {
                    return;
                };
                title.as_str()
            }
        };
        let panel = TextPanel::new(title, assets.game_font.as_ref());
        // The caption follows the projected object anchor. The artwork may
        // have an asymmetric foundation without moving the readout.
        let x = pose.x - panel.w / 2;
        let y = pose.y - panel.h + TIP_PAD_Y * 2;
        if x < self.viewport.sidebar_x && x + panel.w > 0 && y < CANVAS_H && y + panel.h > 0 {
            panel.draw(c, x, y, ink);
        }
    }

    fn draw_power_column(
        &mut self,
        c: &mut Canvas,
        (x, y, height): (i32, i32, i32),
        power: &Power,
        rated: i32,
        hover: (i32, i32),
        now: Instant,
    ) {
        let Some(assets) = self.assets.as_ref() else {
            return;
        };
        let Some(art) = assets.sheets.get("powerp.shp") else {
            let label = format!("PWR {}/{}", power.output, power.drain);
            c.text(&label, x, y + height.max(0) / 2, 10, COLOR_GOLD);
            return;
        };
        if height <= 0 || art.frames.is_empty() {
            return;
        }
        let slots = (height + 1) / (art.h.max(1) + 1);
        self.power_meter.update(power, rated, slots, now);
        self.power_meter.draw(c, art, x, y, height);
        let w = art.w;
        if point_in_box(hover, (x, y, w, height)) {
            let format = assets.csf.get("txt_power_drain").map(String::as_str);
            let title = power_title(format, power);
            self.push_hit(region(x, y, w, height, HitKind::Consume, "", &title));
        }
    }

    /// Tab and paging commands can precede the next presentation. Refresh only
    /// the existing slots, using the same ordering and geometry as painting.
    pub(crate) fn sync_catalog_input(&mut self, state: &BattleResponse) {
        let Some(grid) = self.catalog_grid else {
            return;
        };
        if self.menu
            || (grid.tab, grid.page, grid.inset)
                == (self.active_tab, self.page_offset, self.row_inset)
        {
            return;
        }
        let BattleResponse::State {
            catalog,
            queues,
            current,
            support,
            tick,
            ..
        } = state
        else {
            return;
        };
        let support = support.as_deref().unwrap_or_default();
        self.sync_support_cache(support);
        self.layout_catalog(
            None,
            grid,
            catalog,
            queues.as_deref(),
            current.as_deref(),
            support,
            *tick,
            None,
        );
    }

    fn set_slot(&mut self, at: usize, hit: HitRegion) {
        if at == self.hits.len() {
            self.push_hit(hit);
        } else {
            self.hits[at] = hit;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_catalog(
        &mut self,
        mut paint: Option<(&mut Canvas, &Library)>,
        grid: CatalogGrid,
        catalog: &[Card],
        queues: Option<&[QueueView]>,
        current: Option<&Current>,
        support: &[SupportView],
        tick: u32,
        session: Option<&rera21_match::battle::BattleSession>,
    ) {
        let CatalogGrid {
            first,
            slots,
            origin: (origin_x, origin_y),
            size: (width, height),
            ..
        } = grid;
        let support_items: &[SupportView] = if self.active_tab == TAB_DEFENSE {
            support
        } else {
            &[]
        };
        let tab = self.active_tab;
        // Non-empty `queues` owns tab state (multi-record same tab ok). Empty/absent keeps
        // legacy `current` fallback so other-tab current cannot paint onto recorded tabs.
        let queue_slice = queues.unwrap_or(&[]);
        let player_side = self.side;
        let items = {
            if let Some(assets) = self.assets.as_mut() {
                if assets.cameo_meta.is_empty() && !catalog.is_empty() {
                    self.cameo_strips = CameoStripOrder::default();
                }
                ensure_cameo_rules_meta(
                    &mut assets.cameo_meta,
                    &assets.rules_ini,
                    &assets.csf,
                    catalog,
                );
            }
            let meta = self.assets.as_ref().map(|a| &a.cameo_meta);
            reconcile_catalog_items(
                &mut self.cameo_strips,
                catalog,
                tab,
                queue_slice,
                current,
                |card| {
                    if let Some(map) = meta
                        && let Some(entry) = map.get(&normalize_type_id(&card.type_id))
                    {
                        return sort_key_for_card(card, entry, player_side);
                    }
                    fallback_sort_key(card)
                },
            )
        };
        let total = support_items.len() + items.len();
        let mobile = self.touch.as_ref().and_then(|s| s.layout);
        let columns = mobile.map_or(CAMEO_COLUMNS, |g| g.columns);
        // Reflow from the row containing the previous first item when zoom changes.
        self.page_offset = clamp_cameo_page_offset(self.page_offset, total, slots, columns);
        let last = cameo::cameo_page_max_offset(total, slots, columns);
        self.row_inset = if mobile.is_some() && self.page_offset < last {
            self.row_inset.resized(height)
        } else {
            RowInset::default()
        };
        self.catalog_grid = Some(CatalogGrid {
            tab,
            page: self.page_offset,
            inset: self.row_inset,
            total,
            ..grid
        });
        // A partial first row can expose one more row at the bottom. Reserve
        // stable hit indices so a drag between paints cannot overwrite the footer.
        let clip = origin_y..mobile.map_or(i32::MAX, |g| g.pages[0].y);
        let reserved_slots = if let Some(g) = mobile
            && slots > 0
        {
            (g.grid.h as usize + height as usize - 1).div_ceil(height as usize) * columns
        } else {
            slots
        };
        let (dx, dy) = if mobile.is_some() {
            (width, height)
        } else {
            (
                width + CAMEO_COLUMN_GAP + i32::from(self.side != 0),
                height + CAMEO_ROW_GAP,
            )
        };
        for slot in 0..reserved_slots {
            let col = (slot % columns) as i32;
            let row = (slot / columns) as i32;
            let x = origin_x + dx * col;
            let y = origin_y + dy * row - self.row_inset.pixels;
            let cell = CameoSlot {
                x,
                y,
                w: width,
                h: height,
                side: self.side,
            };
            let top = y.max(clip.start);
            let visible = CameoSlot {
                y: top,
                h: ((y + height).min(clip.end) - top).max(0),
                ..cell
            };
            if visible.h == 0 {
                self.set_slot(
                    first + slot,
                    region(x, top, width, 0, HitKind::Consume, "", ""),
                );
                continue;
            }
            let index = self.page_offset + slot;
            if index < support_items.len() {
                let key = self.support_order[index];
                let item = &support_items[key];
                let hit = self.support_hit(visible, key, item);
                if let Some((c, lib)) = paint.as_mut() {
                    self.paint_card(c, cell, clip.clone(), &hit.kind, |hud, c, tile| {
                        hud.blit_cameo_or_label(
                            c, lib, &item.icon, false, tile.x, tile.y, tile.w, tile.h,
                        );
                        if !item.ready {
                            hud.blit_cameo_clock(c, tile.x, tile.y, item.remaining, item.total);
                        }
                    });
                }
                self.set_slot(first + slot, hit);
                continue;
            }
            let Some(item) = items.get(index - support_items.len()) else {
                self.set_slot(
                    first + slot,
                    region(x, top, width, visible.h, HitKind::Consume, "", ""),
                );
                continue;
            };
            let type_id = item.type_id.clone();
            let overlay = cameo_queue_overlay(queue_slice, current, tab, &type_id);
            let is_head = overlay.is_head;
            let paused = overlay.paused;
            let queued_count = overlay.queued_count;
            let ready = overlay.head.is_some_and(|h| h.ready);
            let kind = HitKind::Build {
                ready,
                paused,
                is_head,
                queued: queued_count > 0,
                quantity: queued_count,
                enabled: item.enabled,
            };
            if let Some((c, lib)) = paint.as_mut() {
                self.paint_card(c, cell, clip.clone(), &kind, |hud, c, tile| {
                    let CameoSlot {
                        x, y, w: cw, h: ch, ..
                    } = tile;
                    let alternate = session.is_some_and(|s| s.veteran_cameo(&type_id));
                    hud.blit_cameo_or_label(c, lib, &type_id, alternate, x, y, cw, ch);
                    if icon_flash_active(&mut hud.icon_flashes, &type_id, tick) {
                        let flash = if tick & 4 == 0 {
                            [255, 240, 160, 110]
                        } else {
                            [255, 240, 160, 30]
                        };
                        c.rect(x, y, cw, ch, flash);
                    }
                    // The linked factory owns this slot until placement or delivery.
                    // Disabled neighbours use the original mask, never the ready item.
                    if !is_head
                        && !item.enabled
                        && let Some(mask) = hud.assets.as_ref().and_then(|a| a.unavailable.as_ref())
                    {
                        c.blit(mask, x, y);
                    }
                    if let Some(h) = overlay.head.filter(|h| !h.ready) {
                        hud.blit_cameo_clock(c, x, y, h.remaining, h.total);
                    }
                });
            }
            // Tip uses tech unlock, not queue-busy `enabled` (busy unlocked must not say 未解锁).
            let title = {
                let localized = self
                    .assets
                    .as_ref()
                    .and_then(|a| a.cameo_meta.get(&normalize_type_id(&type_id)))
                    .map(|m| m.name.as_str())
                    .filter(|n| !n.is_empty());
                let label = localized.unwrap_or(type_id.as_str());
                build_cameo_title(
                    label,
                    item.cost,
                    item.unlocked,
                    ready,
                    self.cameo_status_labels().0,
                )
            };
            self.set_slot(
                first + slot,
                HitRegion {
                    x,
                    y: top,
                    w: width,
                    h: visible.h,
                    kind,
                    type_id,
                    title,
                    catch_all: false,
                },
            );
        }

        // The two controls immediately follow the slots in both the painted
        // and input-only layouts. Use this tab's actual strip, including support.
        let pages = [
            self.page_offset < last,
            self.page_offset > 0 || self.row_inset.pixels != 0,
        ];
        if let (Some(g), Some((c, _))) = (mobile, paint.as_mut()) {
            self.draw_touch_pages(c, &g, pages);
        }
        let mut x = self.viewport.sidebar_x + PAGE_BUTTON_X;
        let y = grid.scroll_y;
        for (i, (name, kind, enabled, key, fallback)) in [
            (
                "r-dn.shp",
                HitKind::PageDown,
                pages[0],
                "tip:scrolldown",
                "Down Scroll Arrow",
            ),
            (
                "r-up.shp",
                HitKind::PageUp,
                pages[1],
                "tip:scrollup",
                "Up Scroll Arrow",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let (x0, y, w, h) = if let Some(g) = mobile {
                g.pages[i].tuple()
            } else {
                if let Some((c, _)) = paint.as_mut() {
                    self.blit_sheet(c, name, if enabled { 0 } else { 2 }, x, y);
                }
                (x, y, self.art_w(name, 24), self.art_h(name, 18))
            };
            let title = self.panel_text(key, fallback);
            let hit = if enabled {
                region(x0, y, w, h, kind, "", title)
            } else {
                let disabled =
                    self.panel_text("tip:disabled", self.ui.text("不可用", "Unavailable"));
                region(
                    x0,
                    y,
                    w,
                    h,
                    HitKind::Consume,
                    "",
                    &format!("{title}\n({disabled})"),
                )
            };
            self.set_slot(first + reserved_slots + i, hit);
            x += w;
        }
    }

    fn support_hit(&self, cell: CameoSlot, index: usize, item: &SupportView) -> HitRegion {
        let CameoSlot {
            x, y, w: cw, h: ch, ..
        } = cell;
        let (ready_word, hold_word) = self.cameo_status_labels();
        let title = {
            let (rules, csf) = self
                .assets
                .as_ref()
                .map(|a| (&a.rules_ini, &a.csf))
                .map_or((None, None), |(r, c)| (Some(r), Some(c)));
            support_cameo_title(rules, csf, item, ready_word, hold_word)
        };
        // Index + availability only — key lives in the support cache, not per hit.
        HitRegion {
            x,
            y,
            w: cw,
            h: ch,
            kind: HitKind::Support {
                index,
                ready: item.ready,
                paused: item.paused,
                remaining: item.remaining,
            },
            type_id: String::new(),
            title,
            catch_all: false,
        }
    }

    /// Blit cached `gclock2.shp` progress frame (0.5 α baked at load). No solid rect fallback.
    fn blit_cameo_clock(&mut self, c: &mut Canvas, x: i32, y: i32, remaining: u32, total: u32) {
        if total == 0 {
            return;
        }
        let Some(assets) = self.assets.as_mut() else {
            return;
        };
        let Some(art) = assets.sheets.get("gclock2.shp") else {
            return;
        };
        let frame = cameo_clock_frame(remaining, total, art.frames.len());
        if frame == 0 {
            return;
        }
        if let Some(img) = art.frames.get(frame) {
            let img = if self.touch.is_some() && !is_cell_sized(img) {
                assets
                    .cameos
                    .touch_clocks
                    .entry(frame)
                    .or_insert_with(|| fit_cameo(img))
            } else {
                img
            };
            c.blit(img, x, y);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn blit_cameo_or_label(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        type_id: &str,
        alternate: bool,
        x: i32,
        y: i32,
        cw: i32,
        ch: i32,
    ) {
        let key = type_id.trim();
        if let Some(assets) = self.assets.as_mut().filter(|_| !key.is_empty()) {
            for variant in (0..=usize::from(alternate)).rev() {
                let cache = &mut assets.cameos.variants[variant];
                let image = if let Some(slot) = cache.get(key) {
                    slot
                } else {
                    let name = if variant == 1 {
                        cameo::resolve_cameo_field(
                            &assets.art_ini,
                            &assets.rules_ini,
                            key,
                            "AltCameo",
                        )
                    } else {
                        resolve_cameo_shp_name(&assets.art_ini, &assets.rules_ini, key)
                            .or_else(|| guess_cameo_shp(key))
                    };
                    let decoded = name
                        .and_then(|file| CameoImage::load(lib, &file, assets.cameo_pal.as_ref()));
                    cache.entry(key.to_owned()).or_insert(decoded)
                };
                if let Some(img) = image {
                    let img = img.for_layout(self.touch.is_some());
                    if self.touch.is_none() {
                        assets
                            .cameo_size
                            .get_or_insert((img.w as i32, img.h as i32));
                    }
                    c.blit(img, x, y);
                    return;
                }
            }
            if let Some(img) = assets
                .missing_cameo
                .get_or_init(|| CameoImage::load(lib, "xxicon.shp", assets.cameo_pal.as_ref()))
            {
                c.blit(img.for_layout(self.touch.is_some()), x, y);
                return;
            }
        }
        draw_cameo_placeholder(c, type_id, x, y, cw, ch);
    }

    /// What the small map shows at a canvas position.
    pub(crate) fn radar_spot(&self, land: &Terrain, x: i32, y: i32) -> Option<radar::Spot> {
        let hit = self
            .hit_at(x, y)
            .filter(|hit| matches!(hit.kind, HitKind::Radar))?;
        let scale = (hit.w / crate::terrain::radar::WINDOW.0).max(1);
        self.radar_screen
            .spot(land, ((x - hit.x) / scale, (y - hit.y) / scale))
    }

    /// Blink one of the player's units on the small map.
    pub(crate) fn flash_dot(&mut self, id: u32, tick: u32) {
        self.radar_screen.flash(id, tick);
    }

    pub(crate) fn battle_alert(&mut self, kind: BattleAlert, x: i32, y: i32, tick: u32) -> bool {
        self.radar_events.notify(kind as u8, x, y, tick)
    }

    pub(crate) fn show_structure_announcements(
        &mut self,
        session: &mut rera21_match::battle::BattleSession,
    ) {
        for (x, y, tick) in session.drain_structure_announcements() {
            self.battle_alert(BattleAlert::ConstructionComplete, x, y, tick);
        }
    }

    pub(crate) fn bridge_repair_alert(&mut self, cue: BridgeRepairCue) -> bool {
        cue.local_alert.is_some_and(|(x, y)| {
            self.radar_events
                .notify(BridgeRepairCue::EVENT_TYPE, x, y, cue.tick)
        })
    }

    fn apply_mission_cues(&mut self, mission: &Option<Box<MissionStatus>>, tick: u32) {
        // Rewind clears alerts and restores lower cue-seq consumption.
        if self.radar_events.note_tick(tick) {
            self.transmission = transmission::Queue::default();
            self.last_cue_seq = 0;
            self.radar_cover = RadarCover::default();
            self.power_meter = PowerMeter::default();
            self.radar_screen.clear();
        }
        // Live alerts also exist outside scripted missions.
        self.radar_events.expire(tick);
        let Some(mission) = mission else {
            self.last_cue_seq = 0;
            return;
        };
        for cue in &mission.cues {
            if cue.seq <= self.last_cue_seq {
                continue;
            }
            self.last_cue_seq = self.last_cue_seq.max(cue.seq);
            if cue.kind == 100 {
                if let Ok(slot) = cue.value.trim().parse::<usize>() {
                    self.transmission.push(slot);
                }
            } else if cue.kind == CUE_TAB {
                if let Some(tab) = parse_mission_tab_slot(&cue.value)
                    && self.tabs.has_items(tab)
                {
                    self.active_tab = tab;
                    self.reset_catalog_scroll();
                }
            } else if cue.kind == CUE_ICON_FLASH {
                if let Some((type_id, until)) =
                    parse_mission_icon_flash(&cue.value, cue.duration, Some(cue.tick.max(tick)))
                {
                    self.icon_flashes.insert(type_id, until);
                }
            } else if cue.kind == CUE_RADAR_EVENT {
                let (Some(x), Some(y)) = (cue.x, cue.y) else {
                    continue;
                };
                // Original cue.tick as start_tick; age vs live battle tick.
                self.radar_events.ingest_cue(&cue.value, x, y, cue.tick);
            }
        }
    }
}

fn region(x: i32, y: i32, w: i32, h: i32, kind: HitKind, type_id: &str, title: &str) -> HitRegion {
    HitRegion {
        x,
        y,
        w,
        h,
        kind,
        type_id: type_id.to_string(),
        title: title.to_string(),
        catch_all: false,
    }
}

fn draw_cameo_placeholder(c: &mut Canvas, type_id: &str, x: i32, y: i32, cw: i32, ch: i32) {
    c.rect(x, y, cw, ch, [26, 26, 24, 255]);
    c.outline(x, y, cw, ch, [58, 58, 54, 255]);
    c.text(
        &truncate_label(type_id, 6),
        x + 2,
        y + ch / 2 - 4,
        10,
        COLOR_GOLD,
    );
}

fn sidebar_ink(side: u8) -> [u8; 4] {
    if side == 0 {
        [164, 210, 255, 255]
    } else {
        [255, 255, 0, 255]
    }
}

#[derive(Default)]
struct CameoCache {
    variants: [HashMap<String, Option<CameoImage>>; 2],
    touch_clocks: HashMap<usize, Image>,
}

struct CameoImage {
    original: Image,
    touch: std::cell::OnceCell<Box<Image>>,
}

impl CameoImage {
    fn load(lib: &Library, file: &str, pal: Option<&Palette>) -> Option<Self> {
        let sheet = load_shp_art(lib, file, pal)?;
        Some(Self {
            original: sheet.frames.into_iter().next()?,
            touch: Default::default(),
        })
    }

    fn for_layout(&self, mobile: bool) -> &Image {
        if !mobile || is_cell_sized(&self.original) {
            return &self.original;
        }
        self.touch
            .get_or_init(|| Box::new(fit_cameo(&self.original)))
    }
}

fn is_cell_sized(img: &Image) -> bool {
    img.w == CAMEO_FALLBACK_W as usize && img.h == CAMEO_FALLBACK_H as usize
}

/// Keep the complete sprite centred at its original aspect ratio. Sample from
/// pixel centres to preserve the source palette and any transparent margins.
fn fit_cameo(img: &Image) -> Image {
    let (w, h) = (CAMEO_FALLBACK_W as usize, CAMEO_FALLBACK_H as usize);
    let mut out = Image::new(w, h, Vec::new());
    if img.w == 0 || img.h == 0 {
        return out;
    }
    let (dw, dh) = if img.w * h >= img.h * w {
        (w, ((img.h * w + img.w / 2) / img.w).max(1))
    } else {
        (((img.w * h + img.h / 2) / img.h).max(1), h)
    };
    let (left, top) = ((w - dw) / 2, (h - dh) / 2);
    for y in 0..dh {
        let sy = (2 * y + 1) * img.h / (2 * dh);
        for x in 0..dw {
            let sx = (2 * x + 1) * img.w / (2 * dw);
            let src = 4 * (sy * img.w + sx);
            let dst = 4 * ((top + y) * w + left + x);
            out.pixels[dst..dst + 4].copy_from_slice(&img.pixels[src..src + 4]);
        }
    }
    out
}

/// Portion of the first row scrolled past the top edge, in canvas pixels.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct RowInset {
    pixels: i32,
    height: i32,
}

impl RowInset {
    fn resized(self, height: i32) -> Self {
        let pixels = if self.pixels == 0 || self.height == height {
            self.pixels
        } else {
            ((self.pixels * height + self.height / 2) / self.height).clamp(1, height - 1)
        };
        Self { pixels, height }
    }
}

#[derive(Clone, Copy)]
struct CatalogGrid {
    first: usize,
    slots: usize,
    scroll_y: i32,
    origin: (i32, i32),
    size: (i32, i32),
    tab: u8,
    page: usize,
    inset: RowInset,
    total: usize,
}

#[derive(Clone, Copy)]
struct CameoSlot {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    side: u8,
}

impl CameoSlot {
    fn label_metrics<'a>(
        &self,
        label: &str,
        preferred: u32,
        count_x: Option<i32>,
        font: Option<&'a counter::GameFont>,
    ) -> (i32, u32, Option<&'a counter::GameFont>) {
        let max_width = (self.w - 4).max(0);
        let limit = count_x.map_or(max_width, |x| x - 6);
        if let Some(font) = font
            && let Some(width) = font.width(label)
            && width <= max_width
            && font.height() <= self.h - 2
        {
            return (width, font.height() as u32, Some(font));
        }
        let mut size = preferred;
        loop {
            let width = text_width(label, size);
            if width <= limit || size == 10 {
                return (width.min(max_width), size, None);
            }
            size -= 1;
        }
    }

    fn badges(
        &self,
        c: &mut Canvas,
        status: Option<&str>,
        count: Option<usize>,
        font: Option<&counter::GameFont>,
    ) {
        let line = font.map_or(CAMEO_BADGE_LINE, |f| f.height() + 1);
        let count_x = count.map(|n| {
            let mut digits = [0; usize::MAX.ilog10() as usize + 1];
            let label = queue_digits(n, &mut digits);
            let metrics = self.label_metrics(label, CAMEO_COUNT_SIZE, None, font);
            // Packed advances include the trailing blank column. A system
            // font measures only its own advance, so reserve that column too.
            let advance = metrics.0 + i32::from(metrics.2.is_none());
            let pos = quantity_label_offset(self.w, advance);
            self.badge(c, label, metrics, pos, line);
            pos.0
        });
        if let Some(label) = status {
            let metrics = self.label_metrics(label, CAMEO_STATUS_SIZE, count_x, font);
            let (ox, oy) = status_label_offset(self.w, self.h, metrics.0, line, count_x);
            if count_x.is_none_or(|x| oy > 1 || ox + metrics.0 + 4 <= x) {
                self.badge(c, label, metrics, (ox, oy), line);
            }
        }
    }

    fn badge(
        &self,
        c: &mut Canvas,
        label: &str,
        (tw, size, font): (i32, u32, Option<&counter::GameFont>),
        (ox, oy): (i32, i32),
        line: i32,
    ) {
        let tx = self.x + ox;
        let ty = self.y + oy + (line - size as i32) / 2;
        let left = (ox - 2).max(0);
        let right = (ox + tw + 2).min(self.w);
        let height = (line + 2).min(self.h + 1 - oy);
        c.rect(
            self.x + left,
            self.y + oy - 1,
            right - left,
            height,
            [0, 0, 0, 175],
        );
        let ink = sidebar_ink(self.side);
        if let Some(font) = font {
            font.line(c, label, tx, ty, ink);
        } else {
            crate::menu::font::label(c, label, tx, ty, tw, size, false, ink);
        }
    }
}

fn queue_digits(mut count: usize, digits: &mut [u8; usize::MAX.ilog10() as usize + 1]) -> &str {
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (count % 10) as u8;
        count /= 10;
        if count == 0 {
            return std::str::from_utf8(&digits[start..]).expect("decimal digits are ASCII");
        }
    }
}

enum TipArea {
    Battlefield,
    Control,
}

/// The same framed text appears at the pointer, at a card corner or above a
/// selected building. Keep measurement and drawing on the same font and spacing.
struct TextPanel<'a> {
    text: &'a str,
    face: Option<&'a counter::GameFont>,
    w: i32,
    h: i32,
}

impl<'a> TextPanel<'a> {
    fn new(text: &'a str, face: Option<&'a counter::GameFont>) -> Self {
        const MAX_WIDTH: i32 = 280 - TIP_PAD_X * 2;
        if let Some(face) = face
            && let Some((w, h)) = text.lines().try_fold((0i32, 0i32), |(w, h), line| {
                Some((w.max(face.width(line.trim())?), h + face.height() + 1))
            })
            && w <= MAX_WIDTH
            && h <= crate::game::BAR_Y0 - TIP_PAD_Y * 2
        {
            return Self {
                text,
                face: Some(face),
                w: w + TIP_PAD_X * 2,
                h: h + TIP_PAD_Y * 2,
            };
        }
        // A mod may supply localized text outside the installed glyph table.
        let (w, h) = crate::menu::font::measure_wrap(text, MAX_WIDTH, TIP_FONT_SIZE);
        Self {
            text,
            face: None,
            w: w.min(MAX_WIDTH) + TIP_PAD_X * 2,
            h: (h + TIP_PAD_Y * 2).min(crate::game::BAR_Y0),
        }
    }

    fn pointer(
        &self,
        c: &mut Canvas,
        hover: (i32, i32),
        right: i32,
        area: TipArea,
        ink: [u8; 4],
    ) -> (i32, i32, i32, i32) {
        let x = hover.0.clamp(0, right - self.w);
        // Field labels clear the tactical cursor. A control tip drawn above
        // the mouse ends with its bottom border on the pointer pixel.
        let (bottom, above) = match area {
            TipArea::Battlefield => (crate::game::BAR_Y0, hover.1 - 16),
            TipArea::Control => (CANVAS_H, hover.1 + 1),
        };
        let y = if hover.1 + 16 + self.h <= bottom {
            hover.1 + 16
        } else {
            (above - self.h).max(0)
        };
        self.draw(c, x, y, ink)
    }

    fn draw(&self, c: &mut Canvas, x: i32, y: i32, ink: [u8; 4]) -> (i32, i32, i32, i32) {
        c.labels.cover(x, y, self.w, self.h, c.w as i32);
        c.rect(x, y, self.w, self.h, [0, 0, 0, 255]);
        c.outline(x, y, self.w, self.h, ink);
        if let Some(face) = self.face {
            let mut row = y + TIP_PAD_Y;
            for line in self.text.lines() {
                face.line(c, line.trim(), x + TIP_PAD_X, row, ink);
                row += face.height() + 1;
            }
        } else {
            crate::menu::font::label_wrap(
                c,
                self.text,
                x + TIP_PAD_X,
                y + TIP_PAD_Y,
                self.w - TIP_PAD_X * 2,
                self.h - TIP_PAD_Y * 2,
                TIP_FONT_SIZE,
                ink,
            );
        }
        (x, y, self.w, self.h)
    }
}

fn scale_image_alpha(img: &mut Image, num: u16, den: u16) {
    if den == 0 {
        return;
    }
    for px in as_pixels_mut(&mut img.pixels) {
        let a = u16::from(px[3]);
        px[3] = ((a * num) / den) as u8;
    }
}

fn contains(hit: &HitRegion, x: i32, y: i32) -> bool {
    x >= hit.x && y >= hit.y && x < hit.x + hit.w && y < hit.y + hit.h
}

/// Stable tip identity — ignores live title text (cost / timer lines).
fn tip_hover_id_from(hit: &HitRegion) -> TipHoverId {
    match hit.kind {
        HitKind::Build { .. } => TipHoverId::Build(hit.type_id.clone()),
        HitKind::Support { index, .. } => TipHoverId::Support(index),
        _ => TipHoverId::Other(hit.x, hit.y),
    }
}

fn tip_hover_matches(id: &TipHoverId, hit: &HitRegion) -> bool {
    match (id, &hit.kind) {
        (TipHoverId::Build(stored), HitKind::Build { .. }) => same_type_id(stored, &hit.type_id),
        (TipHoverId::Support(stored), HitKind::Support { index, .. }) => *stored == *index,
        (TipHoverId::Other(x, y), kind)
            if !matches!(kind, HitKind::Build { .. } | HitKind::Support { .. }) =>
        {
            *x == hit.x && *y == hit.y
        }
        _ => false,
    }
}

fn point_in_box(p: (i32, i32), box_: (i32, i32, i32, i32)) -> bool {
    let (x, y, w, h) = box_;
    w > 0 && h > 0 && p.0 >= x && p.1 >= y && p.0 < x + w && p.1 < y + h
}

/// Hit box from opaque SHP pixels when readable; else full frame.
fn visible_sheet_hit(
    art: Option<&ShpArt>,
    frame: usize,
    draw_x: i32,
    draw_y: i32,
    fallback_w: i32,
    fallback_h: i32,
) -> (i32, i32, i32, i32) {
    let Some(art) = art else {
        return (draw_x, draw_y, fallback_w.max(1), fallback_h.max(1));
    };
    let img = art.frames.get(frame).or_else(|| art.frames.first());
    if let Some(img) = img
        && let Some((min_x, min_y, max_x, max_y)) = opaque_bounds(img)
    {
        return (
            draw_x + min_x,
            draw_y + min_y,
            (max_x - min_x + 1).max(1),
            (max_y - min_y + 1).max(1),
        );
    }
    (draw_x, draw_y, art.w.max(1), art.h.max(1))
}

fn opaque_bounds(img: &Image) -> Option<(i32, i32, i32, i32)> {
    if img.w == 0 || img.h == 0 || img.pixels.len() < img.w * img.h * 4 {
        return None;
    }
    let mut min_x = img.w;
    let mut min_y = img.h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut any = false;
    for y in 0..img.h {
        for x in 0..img.w {
            let a = img.pixels[(y * img.w + x) * 4 + 3];
            if a == 0 {
                continue;
            }
            any = true;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    if !any {
        return None;
    }
    Some((min_x as i32, min_y as i32, max_x as i32, max_y as i32))
}

fn clip_hit_to_band(
    box_: (i32, i32, i32, i32),
    band_x: i32,
    band_y: i32,
    band_w: i32,
    band_h: i32,
) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = box_;
    let x0 = x.max(band_x);
    let y0 = y.max(band_y);
    let x1 = (x + w).min(band_x + band_w);
    let y1 = (y + h).min(band_y + band_h);
    if x1 <= x0 || y1 <= y0 {
        return (x0, y0, 0, 0);
    }
    (x0, y0, x1 - x0, y1 - y0)
}

fn hit_priority(hit: &HitRegion) -> u8 {
    if hit.catch_all {
        return 1;
    }
    match hit.kind {
        HitKind::Build { .. } | HitKind::Support { .. } => 5,
        HitKind::Repair | HitKind::Sell => 4,
        HitKind::Consume => 2,
        _ => 3,
    }
}

/// Transmissions fill the height of the radar art.
fn film_window(sx: i32, top: i32, radar_w: i32, radar_h: i32) -> (i32, i32, i32, i32) {
    let w = (radar_w - FILM_INSET_LEFT - FILM_INSET_RIGHT).max(1);
    (sx + FILM_INSET_LEFT, top, w, radar_h.max(1))
}

fn side_diplo_pos(side: u8) -> (i32, i32) {
    if side == 0 { (12, 4) } else { (14, 5) }
}

fn side_repair_pos(side: u8) -> (i32, i32) {
    if side == 0 { (20, 8) } else { (34, 7) }
}

fn side_tab_pos(side: u8) -> (i32, i32) {
    if side == 0 { (26, -3) } else { (20, -2) }
}

fn side_power_pos(side: u8) -> (i32, i32) {
    if side == 0 { (5, 2) } else { (0, 0) }
}

fn observer_time(seconds: u32, template: Option<&str>) -> String {
    let t = seconds.min(100 * 3600 - 1);
    let time = format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60);
    match template.and_then(|s| s.split_once("%02d:%02d:%02d")) {
        Some((prefix, suffix)) => format!("{prefix}{time}{suffix}"),
        None => time,
    }
}

fn compact_time(seconds: u32) -> String {
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    if h > 0 {
        format!("{h}:{:02}:{:02}", m, s)
    } else {
        format!("{m}:{:02}", s)
    }
}

fn text_width(s: &str, size: u32) -> i32 {
    crate::menu::font::line_width(s, size)
}

fn truncate_label(s: &str, max: usize) -> String {
    let u = normalize_type_id(s);
    if u.chars().count() <= max {
        u
    } else {
        u.chars().take(max).collect()
    }
}

fn load_pal(lib: &Library, name: &str) -> Option<Palette> {
    if !lib.has(name) {
        return None;
    }
    let bytes = lib.read(name).ok()?;
    Palette::parse(&bytes).ok()
}

/// Profile CSF for cameo UIName / Name:… labels.
/// Primary table wins; later files fill missing keys only.
fn load_hud_csf(lib: &Library) -> HashMap<String, String> {
    let files: &[&str] = if lib.uses_yuri_radar_events() {
        &["ra2md.csf", "ra2.csf", "stringtable00.csf"]
    } else {
        &["ra2.csf", "stringtable00.csf"]
    };
    let mut out = HashMap::new();
    for name in files {
        if !lib.has(name) {
            continue;
        }
        let Ok(bytes) = lib.read(name) else {
            continue;
        };
        let Ok(map) = parse_csf(&bytes) else {
            continue;
        };
        absorb_csf_entries(&mut out, map);
    }
    out
}

/// Merge one CSF map into `out`: existing keys keep the primary value.
fn absorb_csf_entries(
    out: &mut HashMap<String, String>,
    map: impl IntoIterator<Item = (String, String)>,
) {
    for (k, v) in map {
        if v.is_empty() {
            continue;
        }
        out.entry(k.to_ascii_lowercase()).or_insert(v);
    }
}

fn load_ini_chain(lib: &Library, names: &[&str]) -> Ini {
    for name in names {
        if !lib.has(name) {
            continue;
        }
        if let Ok(bytes) = lib.read(name)
            && let Ok(ini) = Ini::parse(&bytes)
        {
            return ini;
        }
    }
    Ini::default()
}

fn load_slot_mask(lib: &Library) -> Option<Image> {
    if !lib.has("darken.shp") {
        return None;
    }
    let bytes = lib.read("darken.shp").ok()?;
    let shp = Shp::parse(&bytes).ok()?;
    let fr = shp.frame(0).ok()?;
    Some(slot_mask(&fr))
}

fn slot_mask(frame: &rera21_assets::shp::Frame) -> Image {
    let w = CAMEO_FALLBACK_W as usize;
    let h = CAMEO_FALLBACK_H as usize;
    let mut pixels = vec![0u8; w * h * 4];

    let fx = frame.x;
    let fy = frame.y;
    let fw = frame.width as i32;
    let fh = frame.height as i32;

    for sy in 0..h as i32 {
        let fy_src = sy - fy;
        if fy_src < 0 || fy_src >= fh {
            continue;
        }
        for sx in 0..w as i32 {
            let fx_src = sx - fx;
            if fx_src < 0 || fx_src >= fw {
                continue;
            }
            let idx = (fy_src * fw + fx_src) as usize;
            if frame.pixels.get(idx).is_some_and(|&index| index != 0) {
                pixels[(sy as usize * w + sx as usize) * 4 + 3] = 128;
            }
        }
    }
    Image::new(w, h, pixels)
}

fn load_shp_art(lib: &Library, name: &str, pal: Option<&Palette>) -> Option<ShpArt> {
    if !lib.has(name) {
        return None;
    }
    let bytes = lib.read(name).ok()?;
    let shp = Shp::parse(&bytes).ok()?;
    let pal = pal?;
    let mut frames = Vec::with_capacity(shp.frame_count());
    for i in 0..shp.frame_count() {
        let fr = shp.frame(i).ok()?;
        frames.push(frame_to_image(&fr, shp.width, shp.height, pal));
    }
    if frames.is_empty() {
        return None;
    }
    Some(ShpArt {
        copies: Vec::new(),
        w: shp.width as i32,
        h: shp.height as i32,
        frames,
    })
}

fn frame_to_image(
    fr: &rera21_assets::shp::Frame,
    sheet_w: usize,
    sheet_h: usize,
    pal: &Palette,
) -> Image {
    let w = sheet_w.max(1);
    let h = sheet_h.max(1);
    let mut pixels = vec![0u8; w * h * 4];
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

fn parse_mission_tab_slot(value: &str) -> Option<u8> {
    let t = value.trim();
    if t.len() != 1 {
        return None;
    }
    match t.as_bytes()[0] {
        b'0' => Some(0),
        b'1' => Some(1),
        b'2' => Some(2),
        b'3' => Some(3),
        _ => None,
    }
}

fn parse_mission_icon_flash(
    value: &str,
    duration: Option<u32>,
    tick: Option<u32>,
) -> Option<(String, u32)> {
    let t = value.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("<none>") {
        return None;
    }
    let type_id = normalize_type_id(t);
    if type_id.is_empty() {
        return None;
    }
    let dur = duration.filter(|&d| d > 0)?;
    let start = tick.unwrap_or(0);
    let until = start.saturating_add(dur);
    if until == 0 {
        return None;
    }
    Some((type_id, until))
}

fn icon_flash_active(flashes: &mut HashMap<String, u32>, type_id: &str, tick: u32) -> bool {
    let key = normalize_type_id(type_id);
    let Some(&until) = flashes.get(&key) else {
        return false;
    };
    if tick >= until {
        flashes.remove(&key);
        return false;
    }
    true
}

#[cfg(test)]
mod tests;
