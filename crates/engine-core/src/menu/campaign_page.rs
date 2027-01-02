use super::{
    campaign_catalog,
    dialogs::{Rect, contains},
    font,
    maps::Catalog,
    skin,
};
use crate::{
    canvas::{Canvas, Image},
    config::Difficulty,
    library::Library,
};

const INK: [u8; 4] = [255, 255, 0, 255];
const ROWS: usize = 14;
const PAGE: usize = ROWS * 2;
struct Emblem {
    frames: Vec<Image>,
    bounds: Rect,
    entry: Option<usize>,
}

#[derive(Default)]
struct Hover {
    slot: Option<usize>,
    due: u128,
    voice_after: Option<u128>,
    next: usize,
    frame: usize,
}
impl Hover {
    const PERIOD: u128 = 100;
    const VOICE_DELAY_MS: u128 = 500;

    fn enter(&mut self, slot: Option<usize>, now: u128) {
        if self.slot != slot {
            *self = Self {
                slot,
                due: now + Self::PERIOD,
                voice_after: slot.map(|_| now + Self::VOICE_DELAY_MS),
                ..Self::default()
            };
        }
    }

    // A quick selection consumes the same pending cue as a sustained hover.
    fn take_voice(&mut self) -> Option<&'static str> {
        self.voice_after.take()?;
        Some(
            [
                "alliedcampaignselect",
                "bootcampselect",
                "sovietcampaignselect",
            ][self.slot?],
        )
    }

    fn advance(&mut self, slot: Option<usize>, now: u128, count: usize, looping: bool) -> usize {
        self.enter(slot, now);
        if self.next < count && now >= self.due {
            self.frame = self.next;
            self.next += 1;
            if looping && self.next == count {
                self.next = 0;
            }
            self.due = now + Self::PERIOD - (now - self.due) % Self::PERIOD;
        }
        self.frame
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Emblem(usize),
    Map(usize),
    Slider,
    Previous,
    Next,
}

pub(super) struct Page {
    backdrop: Option<Image>,
    emblems: [Emblem; 3],
    yr: bool,
    missing_hint: String,
    show_folder_hint: bool,
    hover: Hover,
    press: Option<Pick>,
    pub levels: bool,
    offset: usize,
    count: usize,
}
impl Page {
    pub fn new(lib: &Library, profile: &str, maps: &Catalog) -> Self {
        let yr = profile == "yuri";
        let load = |name: &str| {
            let palette = format!("{name}.pal");
            let pal = skin::load_pal(lib, if yr { &palette } else { "fsscrn.pal" });
            skin::load_frames(lib, &format!("{name}.shp"), pal.as_ref())
        };
        let starts = campaign_catalog::openings(lib, profile);
        let emblems = std::array::from_fn(|slot| {
            let entry = starts[slot].as_ref().and_then(|name| {
                maps.campaigns
                    .iter()
                    .position(|row| row.name.eq_ignore_ascii_case(name))
                    .or_else(|| {
                        maps.campaigns
                            .iter()
                            .position(|row| campaign_catalog::matches_registration(&row.name, name))
                    })
            });
            let frames = if slot == 1 && yr {
                Vec::new()
            } else {
                load(["fsalg", "fsbclg", "fsslg"][slot])
            };
            let y = if yr { [58, 0, 365] } else { [25, 187, 301] }[slot];
            let bounds = frames.first().map_or((0, 0, 0, 0), |img| {
                ((632 - img.w as i32) / 2, y, img.w as i32, img.h as i32)
            });
            Emblem {
                frames,
                bounds,
                entry,
            }
        });
        Self {
            backdrop: load("fsbkgdlg").pop(),
            yr,
            show_folder_hint: !lib.mod_active(),
            missing_hint: if !maps.campaigns.is_empty()
                && !maps.incomplete_campaign
                && !emblems
                    .iter()
                    .enumerate()
                    .any(|(i, e)| starts[i].is_some() && e.entry.is_none())
            {
                String::new()
            } else if maps.ui.english_or(false) {
                format!(
                    "Missing campaign files. Select {} to play.",
                    lib.profile().campaign_archives().join(", ")
                )
            } else if lib.mod_active() {
                "戰役地圖未安裝。請在「MOD 管理」檢查此 MOD 的戰役設定。".into()
            } else {
                format!(
                    "戰役不全。請在主選單「遊戲資源」選擇含 {} 的目錄。",
                    lib.profile().campaign_archives().join("、")
                )
            },
            emblems,
            hover: Hover::default(),
            press: None,
            levels: false,
            offset: 0,
            count: maps.campaigns.len(),
        }
    }
    pub fn cancel_press(&mut self) {
        self.press = None;
    }

    pub fn cancel_hover(&mut self) {
        self.hover = Hover::default();
    }

    pub fn take_hover_sound(&mut self, now: u128) -> Option<&'static str> {
        if now > self.hover.voice_after? {
            self.hover.take_voice()
        } else {
            None
        }
    }

    pub fn take_selection_sound(&mut self) -> Option<&'static str> {
        self.hover.take_voice()
    }

    pub fn emblem_click_sound(&self) -> bool {
        self.yr && matches!(self.press, Some(Pick::Emblem(_)))
    }

    pub fn adjust(&mut self, difficulty: &mut Difficulty, up: bool) {
        use Difficulty::*;
        *difficulty = match (*difficulty, up) {
            (Easy, true) | (Hard, false) => Normal,
            (_, true) => Hard,
            (_, false) => Easy,
        }
    }

    pub fn switch(&mut self, levels: bool) {
        self.press = None;
        self.cancel_hover();
        self.levels = levels;
        self.offset = 0;
    }
    fn bar(&self) -> Rect {
        if self.levels {
            (176, 502, 274, 24)
        } else if self.yr {
            (175, 263, 276, 26)
        } else {
            (176, 508, 274, 23)
        }
    }
    fn cell(&self, i: usize) -> Rect {
        let rows = (self.count - self.offset).min(PAGE).div_ceil(2).max(1);
        (
            21 + (i / rows) as i32 * 298,
            50 + (i % rows) as i32 * 30,
            292,
            28,
        )
    }
    fn emblem_at(&self, p: (i32, i32)) -> Option<usize> {
        self.emblems.iter().position(|e| contains(p, e.bounds))
    }
    fn hit(&self, p: (i32, i32)) -> Option<Pick> {
        if contains(p, self.bar()) {
            return Some(Pick::Slider);
        }
        if self.levels {
            if self.offset > 0 && contains(p, (28, 477, 90, 32)) {
                return Some(Pick::Previous);
            }
            if self.offset + PAGE < self.count && contains(p, (516, 477, 90, 32)) {
                return Some(Pick::Next);
            }
            return (0..PAGE.min(self.count.saturating_sub(self.offset)))
                .find(|&i| contains(p, self.cell(i)))
                .map(|i| Pick::Map(i + self.offset));
        }
        self.emblem_at(p).map(Pick::Emblem)
    }
    pub fn pointer(
        &mut self,
        action: &str,
        p: (i32, i32),
        difficulty: &mut Difficulty,
        now: u128,
    ) -> Option<usize> {
        let pick = self.hit(p);
        let slot = match pick {
            Some(Pick::Emblem(i)) => Some(i),
            _ => None,
        };
        self.hover.enter(slot, now);
        if action == "down" {
            self.press = pick
        }
        if self.press == Some(Pick::Slider) && matches!(action, "down" | "move" | "up") {
            let (x, _, w, _) = self.bar();
            *difficulty = match ((p.0 - x) * 4 / w).clamp(0, 3) {
                0 => Difficulty::Easy,
                3 => Difficulty::Hard,
                _ => Difficulty::Normal,
            };
        }
        if action == "right" {
            self.press = None
        }
        if action == "up" && self.press.take() == pick {
            match pick? {
                Pick::Map(i) => return Some(i),
                Pick::Emblem(slot) => {
                    if let Some(entry) = self.emblems[slot].entry {
                        return Some(entry);
                    }
                    self.switch(true);
                }
                Pick::Previous => self.offset = self.offset.saturating_sub(PAGE),
                Pick::Next => self.offset += PAGE,
                Pick::Slider => {}
            }
        }
        None
    }
    pub fn hint<'a>(&self, p: (i32, i32), maps: &'a Catalog) -> Option<&'a str> {
        if contains(p, self.bar()) {
            return Some(maps.caption("stt:campaignsliderdifficulty", ""));
        }
        if self.levels {
            return None;
        }
        let key = match (self.yr, self.hover.slot?) {
            (false, 0) => "stt:campaignanimallied",
            (false, 1) => "stt:campaignanimtutorial",
            (false, 2) => "stt:campaignanimsoviet",
            (true, 0) => "stt:alliedcampaignicon",
            (true, 2) => "stt:sovietcampaignicon",
            _ => return None,
        };
        Some(maps.caption(key, ""))
    }
    pub fn draw(
        &mut self,
        c: &mut Canvas,
        maps: &Catalog,
        p: (i32, i32),
        now: u128,
        difficulty: Difficulty,
        grip: Option<&Image>,
    ) {
        if let Some(img) = &self.backdrop {
            c.blit(img, 0, 0)
        }
        if self.levels {
            c.rect(14, 14, 604, 540, [0, 0, 0, 196]);
            font::label(
                c,
                maps.ui.text("選擇任務", "Select Mission"),
                20,
                21,
                592,
                18,
                true,
                INK,
            );
            if self.count == 0 {
                font::label(
                    c,
                    maps.ui.text("目前沒有可用的戰役", "No campaigns available"),
                    20,
                    195,
                    592,
                    23,
                    true,
                    INK,
                );
                font::label(c, &self.missing_hint, 20, 242, 592, 15, true, INK);
                if self.show_folder_hint {
                    font::label(
                        c,
                        maps.ui.text(
                            "若 game 與 maps 分開存放，請選擇包含這兩個資料夾的上層目錄。",
                            "Select the MIX files from both the game and maps folders.",
                        ),
                        20,
                        274,
                        592,
                        15,
                        true,
                        INK,
                    );
                }
                font::label(
                    c,
                    maps.ui.text(
                        "已有基礎資源，仍可進行遭遇戰。",
                        "You can still play Skirmish.",
                    ),
                    20,
                    if self.show_folder_hint { 318 } else { 286 },
                    592,
                    16,
                    true,
                    INK,
                );
            }
            for (i, m) in maps
                .campaigns
                .iter()
                .skip(self.offset)
                .take(PAGE)
                .enumerate()
            {
                let r = self.cell(i);
                let (x, y, w, h) = r;
                if contains(p, r) {
                    c.rect(x, y, w, h, [150, 12, 0, 255])
                }
                font::label(c, &m.label, x + 6, y + 5, w - 12, 15, false, INK);
            }
            if self.offset > 0 {
                font::label(
                    c,
                    maps.ui.text("上一頁", "Previous"),
                    28,
                    484,
                    90,
                    16,
                    true,
                    INK,
                )
            }
            if self.offset + PAGE < self.count {
                font::label(
                    c,
                    maps.ui.text("下一頁", "Next"),
                    516,
                    484,
                    90,
                    16,
                    true,
                    INK,
                )
            }
        } else {
            // The artwork and its hover animation are independent of whether
            // this installation contains the corresponding opening mission.
            let active = self.emblem_at(p);
            let frame = self.hover.advance(
                active,
                now,
                active.map_or(0, |i| self.emblems[i].frames.len()),
                !self.yr,
            );
            for (i, e) in self.emblems.iter().enumerate() {
                if let Some(img) = e.frames.get(if Some(i) == active { frame } else { 0 }) {
                    c.blit(img, e.bounds.0, e.bounds.1);
                    if e.entry.is_none() && active != Some(i) {
                        c.rect(
                            e.bounds.0,
                            e.bounds.1,
                            e.bounds.2,
                            e.bounds.3,
                            [0, 0, 0, 100],
                        )
                    }
                }
            }
            if self.yr {
                for (key, y) in [
                    ("stt:alliedcampaignicon", 199),
                    ("stt:sovietcampaignicon", 506),
                ] {
                    font::label(c, maps.caption(key, ""), 10, y, 610, 16, true, INK);
                }
            }
        }
        if (!self.levels || self.count != 0) && !self.missing_hint.is_empty() {
            font::label(c, &self.missing_hint, 12, 545, 608, 15, true, INK);
        }
        let (x, y, w, h) = self.bar();
        c.rect(x, y, w, h, [0, 0, 0, 160]);
        c.outline(
            x,
            y,
            w,
            h,
            if self.yr {
                [119, 131, 135, 255]
            } else {
                [173, 0, 0, 255]
            },
        );
        let n = difficulty as i32;
        if let Some(img) = grip {
            c.blit(
                img,
                x + 2 + (w - 4 - img.w as i32) * n / 2,
                y + (h - img.h as i32) / 2,
            );
        }
        let label_y = if self.yr || self.levels {
            y + h + 3
        } else {
            y - 31
        };
        font::label(
            c,
            maps.control("gui:difficulty", "困難度", "Difficulty"),
            x,
            label_y,
            130,
            16,
            false,
            INK,
        );
        let label = maps.control(
            ["txt_easy", "txt_normal", "txt_hard"][n as usize],
            if maps.ui == crate::config::UiLanguage::Chinese {
                ["簡單", "普通", "困難"][n as usize]
            } else {
                difficulty.key()
            },
            ["Easy", "Normal", "Hard"][n as usize],
        );
        font::label(
            c,
            label,
            x + w - font::line_width(label, 16),
            label_y,
            130,
            16,
            false,
            INK,
        );
    }
}

#[test]
fn hover_coalesces_stalls_holds_last_frame_and_resets_on_leave() {
    let mut h = Hover::default();
    for (t, expected) in [(0, 0), (100, 0), (200, 1), (900, 2), (1000, 2)] {
        assert_eq!(h.advance(Some(0), t, 3, false), expected);
    }
    assert_eq!(h.advance(None, 1001, 0, false), 0);
    assert_eq!(h.advance(Some(0), 1002, 3, false), 0);
}

#[test]
fn classic_hover_loops_the_asset_and_restarts_when_crossing_emblems() {
    let mut h = Hover::default();
    for (t, expected) in [(0, 0), (100, 0), (200, 1), (300, 2), (400, 0), (500, 1)] {
        assert_eq!(h.advance(Some(0), t, 3, true), expected);
    }
    assert_eq!(h.advance(Some(2), 501, 3, true), 0);
    assert_eq!(h.advance(None, 700, 0, true), 0);
}

#[cfg(test)]
fn page(yr: bool) -> Page {
    Page {
        backdrop: None,
        emblems: std::array::from_fn(|slot| Emblem {
            frames: Vec::new(),
            bounds: if yr && slot == 1 {
                (0, 0, 0, 0)
            } else {
                (10, 10 + slot as i32 * 30, 50, 20)
            },
            entry: (slot == 2).then_some(0),
        }),
        yr,
        missing_hint: String::new(),
        show_folder_hint: true,
        hover: Hover::default(),
        press: None,
        levels: false,
        offset: 0,
        count: 1,
    }
}

#[test]
fn missing_opening_keeps_emblem_hover_but_never_starts_another_campaign() {
    let mut page = page(false);
    let mut difficulty = Difficulty::Normal;
    assert_eq!(page.emblem_at((11, 11)), Some(0));
    page.pointer("down", (11, 11), &mut difficulty, 0);
    assert_eq!(page.pointer("up", (11, 71), &mut difficulty, 0), None);
    assert!(!page.levels);
    page.pointer("down", (11, 11), &mut difficulty, 0);
    assert_eq!(page.pointer("up", (11, 11), &mut difficulty, 0), None);
    assert!(page.levels);
    page.switch(false);
    page.pointer("down", (11, 71), &mut difficulty, 0);
    assert_eq!(page.pointer("up", (11, 71), &mut difficulty, 0), Some(0));
}

#[test]
fn emblem_voice_waits_for_an_unbroken_hover_and_does_not_loop_with_the_art() {
    for yr in [false, true] {
        let mut p = page(yr);
        let mut difficulty = Difficulty::Normal;
        p.pointer("move", (11, 11), &mut difficulty, 1);
        p.pointer("move", (35, 11), &mut difficulty, 451);
        assert_eq!(p.take_hover_sound(501), None);
        assert_eq!(p.take_hover_sound(502), Some("alliedcampaignselect"));
        p.hover.advance(Some(0), 503, 1, !yr);
        assert_eq!(p.take_hover_sound(2000), None);
        p.pointer("move", (0, 0), &mut difficulty, 2000);
        p.pointer("move", (11, 11), &mut difficulty, 2000);
        p.pointer("move", (11, 71), &mut difficulty, 2320);
        assert_eq!(p.take_hover_sound(2501), None);
        assert_eq!(p.take_hover_sound(2821), Some("sovietcampaignselect"));
        p.pointer("move", (11, 41), &mut difficulty, 3000);
        assert_eq!(p.take_hover_sound(3501), (!yr).then_some("bootcampselect"));
        p.pointer("move", (11, 11), &mut difficulty, 3600);
        p.switch(true);
        assert_eq!(p.take_hover_sound(5000), None);
    }
}

#[test]
fn matching_emblem_release_uses_only_an_unplayed_voice() {
    for yr in [false, true] {
        let mut p = page(yr);
        let mut difficulty = Difficulty::Easy;
        p.pointer("down", (11, 71), &mut difficulty, 0);
        assert_eq!(p.emblem_click_sound(), yr);
        assert_eq!(p.pointer("up", (11, 71), &mut difficulty, 10), Some(0));
        assert_eq!(p.take_selection_sound(), Some("sovietcampaignselect"));
        assert_eq!(p.take_hover_sound(800), None);
        p.cancel_hover();
        p.pointer("move", (11, 71), &mut difficulty, 900);
        assert_eq!(p.take_hover_sound(1500), Some("sovietcampaignselect"));
        p.pointer("down", (11, 71), &mut difficulty, 1600);
        assert_eq!(p.pointer("up", (11, 71), &mut difficulty, 1610), Some(0));
        assert_eq!(p.take_selection_sound(), None);
        p.switch(true);
        p.pointer("down", (25, 51), &mut difficulty, 2000);
        assert!(!p.emblem_click_sound());
        assert_eq!(p.pointer("up", (25, 51), &mut difficulty, 2010), Some(0));
        assert_eq!(p.take_selection_sound(), None);
    }
}
