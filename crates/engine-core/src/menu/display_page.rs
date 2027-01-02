//! Display choices are edited locally until the player presses Apply.
use super::{Canvas, YELLOW, dialogs, font};
use crate::config::UiLanguage;
use crate::display::{DisplayChoice, DisplayState, MAX_ZOOM, MIN_ZOOM, WheelMode, ZOOM_STEP};
use std::fmt::Write;

const LEFT: i32 = 205;
const RIGHT: i32 = 586;
const ARROW: i32 = 34;
const HEIGHT: i32 = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Mode,
    Monitor,
    Resolution,
    Aspect,
    Zoom,
    Wheel,
}

const ROWS: [(Field, i32, &str); 6] = [
    (Field::Mode, 108, "顯示模式"),
    (Field::Monitor, 158, "顯示器"),
    (Field::Resolution, 208, "解析度"),
    (Field::Aspect, 328, "畫面比例"),
    (Field::Zoom, 378, "初始倍率"),
    (Field::Wheel, 428, "滾輪縮放"),
];

impl Field {
    fn enabled(self, display: &DisplayState, next: bool) -> bool {
        match self {
            // The page owns fullscreen and scales a fixed logical canvas.
            #[cfg(target_arch = "wasm32")]
            Self::Mode | Self::Resolution | Self::Aspect => false,
            Self::Monitor => display.monitor_count() > 1,
            Self::Zoom if next => display.draft().zoom_percent < MAX_ZOOM,
            Self::Zoom => display.draft().zoom_percent > MIN_ZOOM,
            _ => true,
        }
    }

    fn adjust(self, display: &mut DisplayState, next: bool) {
        if !self.enabled(display, next) {
            return;
        }
        let choice = display.draft();
        match self {
            Self::Mode => display.toggle_fullscreen(),
            Self::Monitor => display.cycle_monitor(next),
            Self::Resolution => display.cycle_resolution(next),
            Self::Aspect => display.draft_mut().widescreen = !choice.widescreen,
            Self::Zoom => {
                display.draft_mut().zoom_percent = if next {
                    (choice.zoom_percent + ZOOM_STEP).min(MAX_ZOOM)
                } else {
                    choice.zoom_percent.saturating_sub(ZOOM_STEP).max(MIN_ZOOM)
                };
            }
            Self::Wheel => {
                use WheelMode::*;
                display.draft_mut().wheel = match (choice.wheel, next) {
                    (Ctrl, true) | (Off, false) => Always,
                    (Always, true) | (Ctrl, false) => Off,
                    (Off, true) | (Always, false) => Ctrl,
                };
            }
        }
    }

    fn value(self, display: &DisplayState, out: &mut String, ui: UiLanguage) {
        let choice = display.draft();
        out.clear();
        match self {
            Self::Mode => out.push_str(if choice.fullscreen {
                ui.text("全螢幕", "Fullscreen")
            } else {
                ui.text("視窗", "Windowed")
            }),
            Self::Monitor => {
                let name = display.monitor_name();
                if display.monitor_count() > 1 {
                    let _ = write!(
                        out,
                        "{} / {}    ",
                        choice.monitor + 1,
                        display.monitor_count()
                    );
                }
                out.push_str(name);
            }
            Self::Resolution => match choice.resolution {
                Some((w, h)) => {
                    let _ = write!(out, "{w} × {h}");
                }
                None => out.push_str(ui.text("自動", "Auto")),
            },
            Self::Aspect => out.push_str(if choice.widescreen {
                ui.text("寬螢幕", "Widescreen")
            } else {
                ui.text("經典 4:3", "Classic 4:3")
            }),
            Self::Zoom => {
                let _ = write!(out, "{}%", choice.zoom_percent);
            }
            Self::Wheel => out.push_str(match choice.wheel {
                WheelMode::Ctrl => ui.text("Ctrl + 滾輪", "Ctrl + Wheel"),
                WheelMode::Always => ui.text("直接滾動", "Wheel"),
                WheelMode::Off => ui.text("關閉", "Off"),
            }),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Hit {
    row: usize,
    next: bool,
}

fn hit(pos: (i32, i32)) -> Option<Hit> {
    let row = ROWS.iter().position(|&(_, center, _)| {
        dialogs::contains(pos, (LEFT, center - HEIGHT / 2, RIGHT - LEFT, HEIGHT))
    })?;
    Some(Hit {
        row,
        next: pos.0 >= LEFT + ARROW,
    })
}

pub(super) fn hint(pos: (i32, i32), ui: UiLanguage) -> &'static str {
    match hit(pos).map(|hit| ROWS[hit.row].0) {
        Some(Field::Mode) => ui.text(
            "在視窗與全螢幕之間切換",
            "Use the browser fullscreen button.",
        ),
        Some(Field::Monitor) => ui.text(
            "選擇遊戲所在的顯示器",
            "Move the browser window to another display.",
        ),
        Some(Field::Resolution) => ui.text(
            "切換解析度，選擇自動可配合目前的螢幕",
            "The browser scales the game to fit.",
        ),
        Some(Field::Aspect) => ui.text(
            "戰場可選用寬螢幕，選單維持經典比例",
            "The browser uses the classic aspect ratio.",
        ),
        Some(Field::Zoom) => ui.text(
            "設定進入戰場時的畫面倍率",
            "Choose the initial battlefield zoom.",
        ),
        Some(Field::Wheel) => ui.text(
            "選擇在戰場上如何使用滾輪縮放",
            "Choose how the wheel controls zoom.",
        ),
        None => ui.text(
            "上下鍵選擇項目，左右鍵調整，Enter 套用，Esc 取消",
            "Up/Down to select, Left/Right to adjust. Enter applies, Esc cancels.",
        ),
    }
}

#[derive(Default)]
pub(super) struct Page {
    focus: usize,
    pressed: Option<Hit>,
    label: String,
}

impl Page {
    pub(super) fn cancel_press(&mut self) {
        self.pressed = None;
    }

    pub(super) fn pointer(&mut self, action: &str, pos: (i32, i32), display: &mut DisplayState) {
        match action {
            "down" => {
                self.pressed = hit(pos);
                if let Some(p) = self.pressed {
                    self.focus = p.row;
                }
            }
            "up" => {
                if let Some(p) = self.pressed.take()
                    && hit(pos) == Some(p)
                {
                    ROWS[p.row].0.adjust(display, p.next);
                }
            }
            "right" => self.cancel_press(),
            _ => {}
        }
    }

    pub(super) fn key(&mut self, key: &str, display: &mut DisplayState) {
        self.cancel_press();
        match key {
            "ArrowUp" => self.focus = (self.focus + ROWS.len() - 1) % ROWS.len(),
            "ArrowDown" | "Tab" => self.focus = (self.focus + 1) % ROWS.len(),
            "ArrowLeft" | "ArrowRight" => ROWS[self.focus].0.adjust(display, key == "ArrowRight"),
            _ => {}
        }
    }

    pub(super) fn reset_zoom(&mut self, display: &mut DisplayState) {
        display.draft_mut().zoom_percent = DisplayChoice::default().zoom_percent;
        self.focus = ROWS.iter().position(|r| r.0 == Field::Zoom).unwrap();
    }

    pub(super) fn draw(
        &mut self,
        c: &mut Canvas,
        display: &DisplayState,
        hover: (i32, i32),
        ui: UiLanguage,
    ) {
        for (title, y) in [
            (ui.text("顯示器設定", "Display"), 42),
            (ui.text("戰場視野", "Battlefield"), 262),
        ] {
            font::label(c, title, 44, y, 150, 21, false, YELLOW);
            c.rect(LEFT, y + 11, RIGHT - LEFT, 1, dialogs::TRACK);
        }
        let hot = hit(hover);
        for (row, (field, center, name)) in ROWS.into_iter().enumerate() {
            let top = center - HEIGHT / 2;
            let focus = row == self.focus;
            let ink = if focus || hot.is_some_and(|h| h.row == row) {
                [255; 4]
            } else {
                YELLOW
            };
            let name = ui.text(
                name,
                match field {
                    Field::Mode => "Display Mode",
                    Field::Monitor => "Monitor",
                    Field::Resolution => "Resolution",
                    Field::Aspect => "Aspect Ratio",
                    Field::Zoom => "Initial Zoom",
                    Field::Wheel => "Wheel Zoom",
                },
            );
            font::label(c, name, 44, center - 9, 148, 17, false, ink);
            c.rect(
                LEFT,
                top,
                RIGHT - LEFT,
                HEIGHT,
                if focus {
                    [86, 0, 0, 255]
                } else {
                    [0, 0, 0, 255]
                },
            );
            dialogs::bevel(c, (LEFT, top, RIGHT - LEFT, HEIGHT));
            for (x, next) in [(LEFT, false), (RIGHT - ARROW, true)] {
                let pick = Some(Hit { row, next });
                let enabled = field.enabled(display, next);
                let pressed = enabled && hot == pick && self.pressed == pick;
                let color = if !enabled {
                    dialogs::TRACK
                } else if hot == pick {
                    [255; 4]
                } else {
                    YELLOW
                };
                if enabled {
                    c.rect(
                        x + 2,
                        top + 2,
                        ARROW - 4,
                        HEIGHT - 4,
                        if pressed {
                            [205, 0, 0, 255]
                        } else {
                            [122, 0, 0, 255]
                        },
                    );
                }
                dialogs::bevel(c, (x, top, ARROW, HEIGHT));
                for i in 0..8 {
                    let dx = if next { 4 - i } else { i - 4 };
                    c.rect(x + ARROW / 2 + dx, center - i, 1, 2 * i + 1, color);
                }
            }
            field.value(display, &mut self.label, ui);
            font::label(
                c,
                &self.label,
                LEFT + ARROW + 5,
                center - 9,
                RIGHT - LEFT - 2 * ARROW - 10,
                17,
                true,
                ink,
            );
        }
        font::label(
            c,
            ui.text(
                "在戰場上按 Ctrl + Shift + 0 重設縮放。",
                "Press Ctrl + Shift + 0 to reset zoom in battle.",
            ),
            44,
            480,
            540,
            15,
            false,
            YELLOW,
        );
    }
}

#[test]
fn zoom_controls_only_act_on_matching_release_and_stop_at_limits() {
    let mut page = Page::default();
    let mut display = DisplayState::default();
    let plus = (RIGHT - 10, 378);
    let minus = (LEFT + 10, 378);
    page.pointer("down", plus, &mut display);
    page.cancel_press();
    page.pointer("up", plus, &mut display);
    page.pointer("down", plus, &mut display);
    page.pointer("up", minus, &mut display);
    assert_eq!(display.draft().zoom_percent, 100);
    for (pos, limit) in [(minus, MIN_ZOOM), (plus, MAX_ZOOM)] {
        for _ in 0..20 {
            page.pointer("down", pos, &mut display);
            page.pointer("up", pos, &mut display);
        }
        assert_eq!(display.draft().zoom_percent, limit);
        assert_eq!(display.applied().zoom_percent, 100);
    }
}
