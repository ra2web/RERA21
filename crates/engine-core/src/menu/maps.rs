//! Map selection catalog for the 800×600 logical menu (left 632 only).
//!
//! Loads MultiMaps from profile `missions*.pkt`, CSF labels, and loose / campaign
//! paths from [`Library::maps`]. Keeps small preview images with spawn markers;
//! never retains raw map bytes or decodes the full battlefield.

mod list;
mod manager;
mod random;

use crate::canvas::{Canvas, Image};
use crate::config::{Config, default_map_for_profile};
use crate::library::{Library, ProfileId};
use crate::scenario::generated;
use crate::settings::SkirmishMap;
use list::MapList;
use rera21_assets::ini::Ini;
use rera21_assets::map;
use rera21_assets::pal::parse_csf;
use rera21_profiles::seats::RandomMap;
use rera21_profiles::seats::{CLASSIC_MAX_SEATS, SOLO_MAX_SEATS};
use std::collections::{BTreeMap, HashMap, HashSet};

type MapDialogs = HashMap<String, Vec<(String, String)>>;

const ROW_H: i32 = 19;
const TEXT_SIZE: u32 = 15;
const TITLE_SIZE: u32 = 18;

const SELECT: [u8; 4] = [255, 0, 0, 255];
const HOVER: [u8; 4] = [120, 36, 36, 255];
use super::YELLOW;

/// Logical preview box (upper-right). Markers are baked at this scale.
const PREVIEW_MAX_W: usize = 146;
const PREVIEW_MAX_H: usize = 112;
/// Spawn badge diameter on the logical preview image (16..=18).
const MARKER_DIAM: i32 = 17;
const MARKER_FILL: [u8; 4] = [140, 8, 16, 255];
/// Bright gold fill for spawn digits (solid after full black outline pass).
const MARKER_GOLD: [u8; 4] = [255, 230, 48, 255];
const MARKER_OUTLINE: [u8; 4] = [40, 8, 8, 255];
const DIGIT_INK: [u8; 4] = [0, 0, 0, 255];

#[derive(Debug)]
struct MapMode {
    label: String,
    filter: String,
}

fn map_modes(lib: &Library, csf: &HashMap<String, String>) -> Vec<MapMode> {
    let file = match lib.profile() {
        ProfileId::Ra2 => "mpmodes.ini",
        ProfileId::Yuri => "mpmodesmd.ini",
    };
    let ini = lib.read(file).ok().and_then(|data| Ini::parse(&data).ok());
    let mut modes = Vec::new();
    if let Some(ini) = ini {
        // Skirmish exposes the AI-capable battle and free-for-all lists.
        for section in ["Battle", "FreeForAll"] {
            for (id, spec) in ini.section(section).unwrap_or_default() {
                let Ok(id) = id.parse::<u32>() else { continue };
                let mut fields = spec.split(',').map(str::trim);
                let Some(label) = fields.next().filter(|v| !v.is_empty()) else {
                    continue;
                };
                let Some(filter) = fields.nth(2).filter(|v| !v.is_empty()) else {
                    continue;
                };
                let label = csf
                    .get(&label.to_ascii_lowercase())
                    .cloned()
                    .unwrap_or_else(|| label.trim_start_matches("GUI:").to_owned());
                modes.push((
                    id,
                    MapMode {
                        label,
                        filter: filter.to_owned(),
                    },
                ));
            }
        }
    }
    if modes.is_empty() {
        // A loose map pack may not supply a mode catalog.
        let mut defaults = vec![
            MapMode {
                label: "作戰".into(),
                filter: "standard".into(),
            },
            MapMode {
                label: "自由交戰".into(),
                filter: "standard".into(),
            },
        ];
        if lib.profile() == ProfileId::Yuri {
            defaults.push(MapMode {
                label: "小隊聯盟".into(),
                filter: "teamgame".into(),
            });
        }
        return defaults;
    }
    modes.sort_by_key(|(id, _)| *id);
    modes.into_iter().map(|(_, mode)| mode).collect()
}

/// One catalog row: logical map path, localized label, modes, seats, preview.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub label: String,
    pub modes: Vec<String>,
    pub players: usize,
    pub preview: Option<Image>,
}

/// Browse / commit map selection for skirmish or campaign.
#[derive(Debug)]
pub struct Catalog {
    pub(super) ui: crate::config::UiLanguage,
    captions: HashMap<&'static str, String>,
    pub campaign: bool,
    pub opened: bool,
    pub mode: usize,
    modes: Vec<MapMode>,
    pub(super) list: MapList,
    random: Option<random::Panel>,
    /// Exact recipe to resume when switching from the list back to the editor.
    random_draft: Option<String>,
    budget: generated::Budget,
    pub(super) manager: manager::Manager,
    pub selected: usize,
    pub skirmish: Vec<Entry>,
    dialogs: MapDialogs,
    pub campaigns: Vec<Entry>,
    pub(super) incomplete_campaign: bool,
    pub filtered: Vec<usize>,
    pub candidate_name: String,
    pub candidate_label: String,
    pub candidate_players: usize,
    pub candidate_preview: Option<Image>,
    pub committed_name: String,
    pub committed_label: String,
    pub committed_players: usize,
    pub committed_preview: Option<Image>,
    /// Last committed game-mode index (nameplate / cancel rollback).
    committed_mode: usize,
}

impl Catalog {
    #[cfg(test)]
    pub fn new(lib: &Library, cfg: &Config) -> Self {
        Self::with_csf(lib, cfg, load_csf(lib, &cfg.profile))
    }

    /// Build skirmish + campaign lists from MIX / loose assets; seed from `cfg`.
    pub(super) fn with_csf(lib: &Library, cfg: &Config, mut csf: HashMap<String, String>) -> Self {
        let profile = cfg.profile.as_str();
        let mut dialogs = MapDialogs::new();
        let (campaigns, incomplete_campaign) = collect_campaign(lib, profile, &csf);
        let mut skirmish = collect_skirmish(lib, profile, &csf, &mut dialogs);
        let campaign_names: HashSet<_> = campaigns
            .iter()
            .map(|entry| basename_key(&entry.name))
            .collect();
        skirmish.retain(|entry| !campaign_names.contains(&basename_key(&entry.name)));

        let captions = [
            "gui:loadingex",
            "gui:campaignmenu",
            "gui:difficulty",
            "txt_easy",
            "txt_normal",
            "txt_hard",
            "stt:campaignanimallied",
            "stt:campaignanimtutorial",
            "stt:campaignanimsoviet",
            "stt:alliedcampaignicon",
            "stt:sovietcampaignicon",
            "stt:campaignsliderdifficulty",
            "gui:audiooptions",
            "gui:loadmissionmenu",
            "gui:musicvolume",
            "gui:soundvolume",
            "gui:voicevolume",
            "gui:loadsavedgame",
            "gui:load",
            "gui:back",
            "gui:optionsmenu",
            "stt:mainoptslidermusic",
            "stt:mainoptslidersound",
            "stt:mainoptslidervoice",
            "stt:loadlist",
            "stt:singlebuttonloadsavedgame",
            "stt:loadbuttonload",
            "stt:loadbuttonback",
        ]
        .into_iter()
        .filter_map(|k| csf.remove(k).map(|text| (k, text)))
        .collect();

        // Always seed the skirmish directory + committed pick first. A campaign
        // launch cfg must not poison the skirmish lobby after returning to menu.
        let mut cat = Self {
            ui: cfg.lobby_launch.ui,
            captions,
            campaign: false,
            opened: false,
            mode: 0,
            modes: map_modes(lib, &csf),
            list: MapList::new(lib),
            random: None,
            random_draft: None,
            budget: generated::Budget::read(lib, profile),
            manager: manager::Manager::new(lib.profile()),
            selected: 0,
            skirmish,
            dialogs,
            campaigns,
            incomplete_campaign,
            filtered: Vec::new(),
            candidate_name: String::new(),
            candidate_label: String::new(),
            candidate_players: 0,
            candidate_preview: None,
            committed_name: String::new(),
            committed_label: String::new(),
            committed_players: 0,
            committed_preview: None,
            committed_mode: 0,
        };
        let initial = cfg
            .setup
            .skirmish_map
            .as_ref()
            .map_or(cfg.map.as_str(), |m| &m.name);
        if crate::map_store::is_managed(initial)
            && let Ok(item) = crate::map_store::lookup(lib.profile(), initial)
            && let Ok(entry) = manager::Installed::read(lib.profile(), item)
        {
            cat.register(entry);
        }
        if let Some(saved) = &cfg.setup.skirmish_map {
            cat.restore_map(saved, profile);
        } else {
            cat.rebuild_filter();
            let name = if cfg.campaign || cfg.map.is_empty() {
                default_map_for_profile(profile)
            } else {
                &cfg.map
            };
            cat.apply_name(name, true);
        }
        cat.opened = false;
        cat
    }

    /// Resolve the actual advertised map, including maps outside the current
    /// offline mode. A missing local map must never show a different preview.
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(super) fn select_lan_map(&mut self, name: &str, capacity: usize) {
        self.leave_campaign_browse();
        self.mode = self
            .skirmish
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .and_then(|entry| {
                self.modes
                    .iter()
                    .position(|m| mode_matches(&entry.modes, &m.filter))
            })
            .unwrap_or_default();
        self.committed_mode = self.mode;
        self.rebuild_filter();
        if !self.apply_name(name, true) {
            self.committed_players = capacity;
        }
    }

    pub(super) fn restore_map(&mut self, saved: &SkirmishMap, profile: &str) {
        // Only accept a saved pick from the current skirmish catalog. An
        // imported map may be gone or the profile may now use another pack.
        self.mode = saved.mode;
        if self.mode < self.modes.len() {
            self.rebuild_filter();
            if self.apply_name(&saved.name, true) {
                self.committed_mode = self.mode;
                return;
            }
        }
        self.mode = 0;
        self.committed_mode = 0;
        self.rebuild_filter();
        if !self.apply_name(default_map_for_profile(profile), true) {
            self.apply_name("", true);
        }
    }

    pub(super) fn skirmish_map(&self) -> SkirmishMap {
        SkirmishMap {
            name: self.committed_name.clone(),
            mode: self.committed_mode,
        }
    }

    pub(super) fn caption<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.captions
            .get(key)
            .map(String::as_str)
            .unwrap_or(fallback)
    }

    /// Only shell controls have a host-language alternative. Mission names,
    /// voice, map titles and other game data keep their own language.
    pub(super) fn control<'a>(&'a self, key: &str, zh: &'a str, en: &'a str) -> &'a str {
        if self.ui == crate::config::UiLanguage::Automatic {
            self.caption(key, zh)
        } else {
            self.ui.text(zh, en)
        }
    }

    pub(super) fn committed_dialog(&self) -> &[(String, String)] {
        self.dialogs
            .get(&self.committed_name)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Leave campaign browse without touching the skirmish committed pick.
    pub(super) fn leave_campaign_browse(&mut self) {
        self.campaign = false;
        self.opened = false;
        self.clear_candidate();
    }

    /// Open the authored list even when the room uses a generated map.
    /// Preview-only: does not rewrite `committed_*` (cancel keeps skirmish pick).
    pub fn open(&mut self, cfg: &Config, campaign: bool) {
        self.manager.close();
        self.random_draft = None;
        self.campaign = campaign;
        self.opened = true;
        if campaign {
            // Campaign UI does not rewrite skirmish mode / committed slots.
            self.mode = 0;
            self.rebuild_filter();
            let want = if cfg.campaign && !cfg.map.is_empty() {
                cfg.map.clone()
            } else {
                String::new()
            };
            self.apply_name(&want, false);
        } else {
            self.mode = self.committed_mode.min(self.modes.len().saturating_sub(1));
            self.rebuild_filter();
            // Prefer the skirmish committed path; never re-apply a campaign cfg.map.
            let want = if !self.committed_name.is_empty() {
                self.committed_name.clone()
            } else if !cfg.campaign {
                cfg.map.clone()
            } else {
                String::new()
            };
            if generated::parse(&want).is_some() {
                self.random_draft = Some(want);
                self.select_index(self.selected);
            } else {
                self.apply_name(&want, false);
            }
        }
    }

    pub fn draw(&mut self, c: &mut Canvas, hover: (i32, i32), now: u128) {
        if !self.opened {
            return;
        }
        self.poll_manager();
        if self.manager.open {
            self.manager.draw(c, self.list.layout, hover);
            return;
        }
        if let Some(panel) = &self.random {
            panel.draw(c, hover);
            self.manager.draw_notice(c);
            return;
        }
        self.list.tick(now);
        let layout = self.list.layout;
        let (mx, top, w, _) = layout.maps;
        let mode_x = layout.mode.0;
        let label = super::font::label;
        label(
            c,
            self.ui.text("選擇地圖", "Select Map"),
            (mode_x + mx + w) / 2 - 100,
            top - 93,
            200,
            TITLE_SIZE,
            true,
            YELLOW,
        );
        label(
            c,
            self.ui.text("遊戲類型", "Game Type"),
            mode_x,
            top - 27,
            w,
            TEXT_SIZE,
            true,
            YELLOW,
        );
        label(
            c,
            self.ui.text("遊戲地圖", "Game Map"),
            mx,
            top - 27,
            w,
            TEXT_SIZE,
            true,
            YELLOW,
        );

        for (rect, scrolling, first, selected, count) in [
            (layout.mode, false, 0, self.mode, self.modes.len()),
            (
                layout.maps,
                self.list.scrolling(),
                self.list.first,
                self.selected,
                self.filtered.len(),
            ),
        ] {
            layout.frame(c, rect);
            let (x, y, w, _) = layout.rows(rect, scrolling);
            let hot = layout.row(rect, scrolling, hover);
            for idx in first..(first + layout.visible()).min(count) {
                let row = idx - first;
                let top = y + row as i32 * ROW_H;
                if idx == selected {
                    c.rect(x, top, w, ROW_H, SELECT);
                } else if Some(row) == hot {
                    c.rect(x, top, w, ROW_H, HOVER);
                }
                let text = if rect == layout.mode {
                    self.modes[idx].label.as_str()
                } else {
                    self.entry_at(idx).map_or("", |e| e.label.as_str())
                };
                label(c, text, x + 2, top + 1, w - 4, TEXT_SIZE, false, YELLOW);
            }
        }
        self.list.draw(c);
        self.manager.draw_notice(c);
    }

    pub fn press(&mut self, xy: (i32, i32), now: u128) {
        if !self.opened {
            return;
        }
        if self.manager.open {
            self.manager
                .press(xy, &self.committed_name, &self.candidate_name);
            return;
        }
        if self.manager.busy() {
            return;
        }
        self.manager.notice.clear();
        if let Some(panel) = &mut self.random {
            if panel.edit(xy) {
                return;
            }
            let current = panel.map;
            match panel.pick(xy) {
                Some(random::Action::Set(players)) => self.choose_random(
                    RandomMap {
                        players,
                        legacy_fields: false,
                        ..current
                    },
                    None,
                ),
                Some(random::Action::Change(map)) => self.choose_random(
                    RandomMap {
                        legacy_fields: false,
                        ..map
                    },
                    None,
                ),
                Some(random::Action::Browse) => {
                    self.park_random();
                    self.select_index(self.selected);
                }
                None => {}
            }
            return;
        }
        if self.list.press(xy, now) {
            return;
        }
        let layout = self.list.layout;
        if let Some(mode) = layout.row(layout.mode, false, xy) {
            if mode < self.modes.len() && self.mode != mode {
                self.mode = mode;
                let keep = self.candidate_name.clone();
                self.rebuild_filter();
                if !self.apply_name(&keep, false) {
                    self.select_index(0);
                }
            }
        } else if let Some(row) = layout.row(layout.maps, self.list.scrolling(), xy) {
            let idx = self.list.first + row;
            if idx < self.filtered.len() {
                self.select_index(idx);
            }
        }
    }

    fn park_random(&mut self) {
        if self.random.take().is_some() {
            self.random_draft = Some(std::mem::take(&mut self.candidate_name));
        }
    }

    /// Only request a seed for a new map or an explicit reroll.
    pub(super) fn random_action(&mut self, next_seed: impl FnOnce() -> u32) {
        if !self.opened || self.campaign {
            return;
        }
        if let Some(name) = self.random_draft.take() {
            self.apply_name(&name, false);
            return;
        }
        let seed = next_seed();
        let map = self.random.as_ref().map_or_else(
            || RandomMap::new(SOLO_MAX_SEATS, seed),
            |panel| RandomMap {
                seed,
                legacy_fields: false,
                ..panel.map
            },
        );
        self.choose_random(map, None);
    }

    fn choose_random(&mut self, map: RandomMap, legacy: Option<&str>) {
        self.list.cancel();
        self.manager.notice.clear();
        self.random_draft = None;
        self.random = Some(random::Panel::new(self.list.layout, map, legacy.is_some()));
        self.candidate_name = legacy.map_or_else(|| map.name(), str::to_owned);
        self.candidate_label = random::nameplate(&self.candidate_name, map.players);
        self.candidate_players = map.players;
        self.candidate_preview = random::image(&self.candidate_name, self.budget);
    }

    pub(super) fn field_area(&self) -> Option<super::dialogs::Rect> {
        if self.manager.open {
            return self.manager.area();
        }
        let panel = self.random.as_ref()?;
        panel.draft.as_ref().map(|_| panel.seed_rect())
    }

    pub(super) fn input_text(&mut self, text: &str) {
        if self.manager.open {
            self.manager.input(text);
            return;
        }
        if let Some(draft) = self.random.as_mut().and_then(|p| p.draft.as_mut()) {
            if text.bytes().all(|b| b.is_ascii_digit()) && draft.len() + text.len() <= 10 {
                draft.push_str(text);
                self.manager.notice.clear();
            } else {
                self.manager.notice = self
                    .ui
                    .text(
                        "種子僅接受 10 位以內的十進位數字",
                        "Enter up to 10 decimal digits.",
                    )
                    .into();
            }
        }
    }

    pub(super) fn field_key(&mut self, key: &str) -> bool {
        if self.manager.open {
            self.manager.key(key);
            return true;
        }
        let Some(panel) = &mut self.random else {
            return false;
        };
        let previous = panel.map;
        let Some(draft) = panel.draft.as_mut() else {
            return false;
        };
        match key {
            "Ctrl+KeyA" => draft.clear(),
            "Backspace" => {
                draft.pop();
            }
            "Escape" => {
                panel.draft = None;
                self.manager.notice.clear();
            }
            "Enter" | "NumpadEnter" => match draft.parse::<u32>() {
                Ok(seed) => self.choose_random(
                    RandomMap {
                        seed,
                        legacy_fields: false,
                        ..previous
                    },
                    None,
                ),
                Err(_) => {
                    self.manager.notice = self
                        .ui
                        .text("請輸入有效的種子", "Enter a valid seed.")
                        .into()
                }
            },
            _ => {}
        }
        true
    }

    pub(super) fn is_random(&self) -> bool {
        self.random.is_some()
    }

    fn register(&mut self, installed: manager::Installed) {
        let name = &installed.entry.name;
        if let Some(values) = installed.dialog {
            self.dialogs.insert(name.clone(), values);
        }
        if let Some(entry) = self.skirmish.iter_mut().find(|e| &e.name == name) {
            *entry = installed.entry;
        } else {
            self.skirmish.push(installed.entry);
        }
    }

    fn poll_manager(&mut self) {
        match self.manager.poll() {
            Some(manager::Change::Select(installed)) => {
                let name = installed.entry.name.clone();
                let Some(mode) = self
                    .modes
                    .iter()
                    .position(|mode| mode_matches(&installed.entry.modes, &mode.filter))
                else {
                    self.manager.notice = self
                        .ui
                        .text(
                            "此地圖沒有可用的遊戲模式",
                            "No game modes available for this map.",
                        )
                        .into();
                    return;
                };
                if !mode_matches(&installed.entry.modes, &self.modes[self.mode].filter) {
                    self.mode = mode;
                }
                self.register(*installed);
                self.rebuild_filter();
                self.park_random();
                self.apply_name(&name, false);
                self.manager.close();
                self.manager.notice = self
                    .ui
                    .text(
                        "已選取，按「使用地圖」返回房間",
                        "Map selected. Choose Use Map to return.",
                    )
                    .into();
            }
            Some(manager::Change::Removed(name)) => {
                self.skirmish.retain(|e| e.name != name);
                self.dialogs.remove(&name);
                let selected = self.candidate_name.clone();
                self.rebuild_filter();
                self.apply_name(&selected, false);
            }
            None => {}
        }
    }

    fn commit_pick(&mut self) {
        self.committed_name.clone_from(&self.candidate_name);
        self.committed_label.clone_from(&self.candidate_label);
        self.committed_players = self.candidate_players;
        self.committed_preview.clone_from(&self.candidate_preview);
    }

    /// Apply the browsing candidate to `cfg`. Returns false when nothing to commit.
    ///
    /// Skirmish commits update the skirmish `committed_*` slots and normalize
    /// `cfg.setup` for the new seat count. Campaign commits only set `cfg.map` /
    /// `cfg.campaign` so the skirmish lobby pick stays intact.
    pub fn commit(&mut self, cfg: &mut Config) -> bool {
        if self.candidate_name.is_empty() {
            return false;
        }
        cfg.map = self.candidate_name.clone();
        cfg.campaign = self.campaign;
        if self.campaign {
            return true;
        }
        self.commit_pick();
        self.committed_mode = self.mode.min(self.modes.len().saturating_sub(1));
        // A network room keeps its human rows and existing AI choices.
        // The host can explicitly fill all remaining slots with Co-op vs AI.
        if cfg.setup.lan_humans == 0
            && (generated::parse(&cfg.map).is_some() || self.committed_players > CLASSIC_MAX_SEATS)
        {
            cfg.setup.populate_generated(self.committed_players);
        }
        normalize_setup(cfg, self.committed_players);
        true
    }

    /// Cancel keeps the last applied label.
    pub(super) fn selected_mode_label(&self) -> &str {
        &self.modes[self.committed_mode].label
    }

    /// `browsing == true` → candidate path; `false` → last committed path.
    pub fn name(&self, browsing: bool) -> &str {
        if browsing {
            self.candidate_name.as_str()
        } else {
            self.committed_name.as_str()
        }
    }

    /// Localized label for candidate (`true`) or committed (`false`) map.
    /// Paths stay on [`Self::name`].
    pub fn display_label(&self, browsing: bool) -> &str {
        if browsing {
            self.candidate_label.as_str()
        } else {
            self.committed_label.as_str()
        }
    }

    /// Seat count for candidate (`true`) or committed (`false`) map.
    pub fn players(&self, browsing: bool) -> usize {
        if browsing {
            self.candidate_players
        } else {
            self.committed_players
        }
    }

    /// Preview image for skin scaling; spawn markers are already baked in.
    pub fn preview(&self, browsing: bool) -> Option<&Image> {
        if browsing && self.manager.open {
            return self.manager.preview.as_ref();
        }
        if browsing {
            self.candidate_preview.as_ref()
        } else {
            self.committed_preview.as_ref()
        }
    }

    fn rebuild_filter(&mut self) {
        self.filtered.clear();
        let tag = &self.modes[self.mode].filter;
        let source = if self.campaign {
            &self.campaigns
        } else {
            &self.skirmish
        };
        for (i, entry) in source.iter().enumerate() {
            if self.campaign || mode_matches(&entry.modes, tag) {
                self.filtered.push(i);
            }
        }
        if self.selected >= self.filtered.len() {
            self.selected = 0;
        }
        self.list.reset(self.filtered.len());
    }

    fn entry_at(&self, filtered_idx: usize) -> Option<&Entry> {
        let src_idx = *self.filtered.get(filtered_idx)?;
        let source = if self.campaign {
            &self.campaigns
        } else {
            &self.skirmish
        };
        source.get(src_idx)
    }

    pub(super) fn select_index(&mut self, filtered_idx: usize) {
        if filtered_idx >= self.filtered.len() {
            self.clear_candidate();
            return;
        }
        self.random = None;
        self.selected = filtered_idx;
        self.list.reveal(self.selected);
        let Some((name, label, players, preview)) = self.entry_at(filtered_idx).map(|entry| {
            (
                entry.name.clone(),
                entry.label.clone(),
                entry.players,
                entry.preview.clone(),
            )
        }) else {
            self.clear_candidate();
            return;
        };
        self.candidate_name = name;
        self.candidate_label = label;
        self.candidate_players = players;
        self.candidate_preview = preview;
    }

    pub(super) fn apply_name(&mut self, name: &str, commit: bool) -> bool {
        if !self.campaign
            && let Some((players, seed)) = generated::parse(name)
        {
            if let Some(map) = RandomMap::parse(name) {
                self.choose_random(map, None);
            } else {
                self.choose_random(RandomMap::new(players, seed), Some(name));
            }
            if commit {
                self.commit_pick();
            }
            return true;
        }
        self.random = None;
        let key = basename_key(name);
        if key.is_empty() && self.filtered.is_empty() {
            self.clear_candidate();
            if commit {
                self.committed_name.clear();
                self.committed_label.clear();
                self.committed_players = 0;
                self.committed_preview = None;
            }
            return false;
        }
        let requested = name.replace('\\', "/");
        for (fi, &si) in self.filtered.iter().enumerate() {
            let source = if self.campaign {
                &self.campaigns
            } else {
                &self.skirmish
            };
            let Some(entry) = source.get(si) else {
                continue;
            };
            if entry.name.eq_ignore_ascii_case(&requested)
                || (!requested.contains('/') && basename_key(&entry.name) == key)
            {
                self.select_index(fi);
                if commit {
                    self.commit_pick();
                }
                return true;
            }
        }
        // Explicit / already-selected / mission paths must not be silently swapped.
        if !key.is_empty() {
            self.selected = 0;
            self.candidate_name = name.to_string();
            self.candidate_label = basename_display(name);
            self.candidate_players = 0;
            self.candidate_preview = None;
            if commit {
                self.commit_pick();
            }
            return false;
        }
        if !self.filtered.is_empty() {
            self.select_index(0);
            if commit {
                self.commit_pick();
            }
            return !self.candidate_name.is_empty();
        }
        self.clear_candidate();
        false
    }

    fn clear_candidate(&mut self) {
        self.random = None;
        self.selected = 0;
        self.candidate_name.clear();
        self.candidate_label.clear();
        self.candidate_players = 0;
        self.candidate_preview = None;
    }
}

fn mode_matches(modes: &[String], tag: &str) -> bool {
    if modes.is_empty() {
        return tag.eq_ignore_ascii_case("standard");
    }
    modes.iter().any(|m| m.eq_ignore_ascii_case(tag))
}

fn promote_default_map(order: &mut [String], profile: &str) {
    let prefer = basename_key(default_map_for_profile(profile));
    if let Some(pos) = order.iter().position(|n| basename_key(n) == prefer) {
        order[..=pos].rotate_right(1);
    }
}

fn catalog_entries(pkt: &Ini) -> impl Iterator<Item = (u32, &str)> {
    pkt.section("MultiMaps")
        .unwrap_or_default()
        .iter()
        .filter_map(|(index, value)| {
            let n = index.parse().ok()?;
            let stem = value.trim();
            is_valid_multimap_stem(stem).then_some((n, stem))
        })
}

fn skirmish_modes(pkt: &Ini, stem: &str, path: &str) -> Option<Vec<String>> {
    let modes = parse_modes(pkt.get(stem, "GameMode").unwrap_or(""));
    (!is_coop_only_modes(&modes) && !is_coop_map(path)).then_some(modes)
}

fn collect_skirmish(
    lib: &Library,
    profile: &str,
    csf: &HashMap<String, String>,
    dialogs: &mut MapDialogs,
) -> Vec<Entry> {
    let exts = map_exts(profile);
    let mut order: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut meta: HashMap<String, (String, Vec<String>, usize)> = HashMap::new();

    if let Some(pkt) = read_missions(lib, profile) {
        let mut keys: Vec<_> = catalog_entries(&pkt).collect();
        keys.sort_by_key(|(n, _)| *n);
        for (_, stem) in keys {
            let Some(path) = resolve_stem(lib, stem, exts) else {
                continue;
            };
            let key = basename_key(&path);
            if seen.contains(&key) {
                continue;
            }
            let Some(modes) = skirmish_modes(&pkt, stem, &path) else {
                continue;
            };
            let label = catalog_title(&pkt, stem, &path, csf);
            let players = pkt
                .get(stem, "MaxPlayers")
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0)
                .min(CLASSIC_MAX_SEATS);
            seen.insert(key.clone());
            order.push(path.clone());
            meta.insert(path, (label, modes, players));
        }
    }

    for name in lib.maps() {
        let key = basename_key(&name);
        if seen.contains(&key) {
            continue;
        }
        if is_coop_map(&name) || is_campaign_path(&name, profile) {
            continue;
        }
        if !lib.has(&name) {
            continue;
        }
        seen.insert(key);
        order.push(name.clone());
        meta.insert(name.clone(), (String::new(), Vec::new(), 0));
    }

    promote_default_map(&mut order, profile);

    order
        .into_iter()
        .filter_map(|name| {
            let (label, mut modes, mut players) = meta.remove(&name)?;
            let MapPreview {
                image: preview,
                seats,
                title,
                game_mode,
            } = load_preview(lib, &name, Some(&mut *dialogs));
            let label = if label.is_empty() {
                // Only loose maps supply their own tags. Registered maps use
                // the catalog even when the embedded metadata disagrees.
                modes = parse_modes(game_mode.as_deref().unwrap_or_default());
                if is_coop_only_modes(&modes) {
                    return None;
                }
                loose_title(&name, title.as_deref(), csf)
            } else {
                label
            };
            if seats > 0 {
                players = seats;
            }
            Some(Entry {
                name,
                label,
                modes,
                players,
                preview,
            })
        })
        .collect()
}

fn collect_campaign(
    lib: &Library,
    profile: &str,
    csf: &HashMap<String, String>,
) -> (Vec<Entry>, bool) {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mission = super::campaign_catalog::mission_ini(lib, profile);
    let battle = super::campaign_catalog::battle_ini(lib, profile);
    let registrations = super::campaign_catalog::scenarios(&battle);
    // Resolve registered paths before loose names can claim their display slot.
    let candidates = registrations.iter().cloned().chain(
        lib.maps()
            .into_iter()
            .filter(|name| !registrations.contains(name)),
    );
    for name in candidates {
        let key = basename_key(&name);
        let exact = registrations.contains(&name);
        let registered = exact || registrations.contains(&key);
        if !registered && !is_campaign_path(&name, profile) {
            continue;
        }
        if is_coop_map(&name) {
            continue;
        }
        let section = super::campaign_catalog::mission_section(&mission, &name);
        if !registered
            && mission.section(section).is_none()
            && !name.to_ascii_lowercase().contains("campaign/")
            && (profile == "yuri") != is_yuri_exclusive_campaign(&name)
        {
            continue;
        }
        if !lib.has(&name) || (!seen.insert(key) && !exact) {
            continue;
        }
        let label = mission
            .get_text(section, "UIName")
            .and_then(|k| csf.get(&k.to_ascii_lowercase()))
            .cloned()
            .unwrap_or_else(|| campaign_label(&name, profile, csf));
        let (preview, players) = (None, 1);
        out.push(Entry {
            name,
            label,
            modes: Vec::new(),
            players,
            preview,
        });
    }
    out.sort_by_key(|a| campaign_ord(&a.name));
    // Releases may also register demo/debug scenarios that have no mission
    // metadata. An add-on can deliberately offer a subset of the base game.
    let incomplete = !lib.mod_active()
        && registrations
            .iter()
            .any(|path| mission.section(path).is_some() && !seen.contains(&basename_key(path)));
    (out, incomplete)
}

#[derive(Default)]
pub(super) struct MapPreview {
    pub image: Option<Image>,
    pub seats: usize,
    pub title: Option<String>,
    game_mode: Option<String>,
}

pub(super) fn load_preview(
    lib: &Library,
    name: &str,
    dialogs: Option<&mut MapDialogs>,
) -> MapPreview {
    if let Some((seats, _)) = generated::parse(name) {
        return MapPreview {
            image: random::image(name, generated::Budget::read(lib, lib.profile().name())),
            seats,
            title: Some(random::nameplate(name, seats)),
            game_mode: None,
        };
    }
    let Ok(bytes) = lib.read(name) else {
        return MapPreview::default();
    };
    if let Some(dialogs) = dialogs
        && let Some(rows) = super::setup::map_dialog(&bytes)
    {
        dialogs.insert(name.to_owned(), rows);
    }
    let Ok((p, title)) = map::preview_with_name(&bytes) else {
        return MapPreview::default();
    };
    let seats = if crate::map_store::is_managed(name) {
        map::exported_seats(&bytes).filter(|&n| n <= SOLO_MAX_SEATS)
    } else {
        None
    }
    .unwrap_or_else(|| consecutive_starts(&p.waypoints));
    MapPreview {
        image: preview_to_image(&p, seats),
        seats,
        title,
        game_mode: p.game_mode,
    }
}

fn preview_to_image(p: &map::Preview, seats: usize) -> Option<Image> {
    if p.width == 0 || p.height == 0 || p.rgb.len() < p.width * p.height * 3 {
        return None;
    }
    let (dst_w, dst_h) = fit_preview_size(p.width, p.height);
    let mut pixels = vec![0u8; dst_w * dst_h * 4];
    for y in 0..dst_h {
        let sy = y * p.height / dst_h;
        for x in 0..dst_w {
            let sx = x * p.width / dst_w;
            let si = (sy * p.width + sx) * 3;
            let di = (y * dst_w + x) * 4;
            pixels[di] = p.rgb[si];
            pixels[di + 1] = p.rgb[si + 1];
            pixels[di + 2] = p.rgb[si + 2];
            pixels[di + 3] = 255;
        }
    }
    blit_spawn_markers(&mut pixels, dst_w, dst_h, p, seats);
    Some(Image::new(dst_w, dst_h, pixels))
}

/// Fit into 146×112; upscale when the source is smaller, downscale when larger.
fn fit_preview_size(src_w: usize, src_h: usize) -> (usize, usize) {
    if src_w == 0 || src_h == 0 {
        return (1, 1);
    }
    let by_w_h = (src_h * PREVIEW_MAX_W) / src_w.max(1);
    if by_w_h <= PREVIEW_MAX_H && by_w_h > 0 {
        return (PREVIEW_MAX_W, by_w_h.max(1));
    }
    let by_h_w = (src_w * PREVIEW_MAX_H) / src_h.max(1);
    (by_h_w.max(1), PREVIEW_MAX_H)
}

fn consecutive_starts(wp: &BTreeMap<u32, (i32, i32)>) -> usize {
    // Later waypoints on authored maps may describe mission actions.
    (0..CLASSIC_MAX_SEATS as u32)
        .take_while(|id| wp.contains_key(id))
        .count()
}

fn blit_spawn_markers(
    pixels: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    p: &map::Preview,
    seats: usize,
) {
    for (&idx, &(cx, cy)) in p.waypoints.iter().take(seats) {
        let Some((preview_x, preview_y)) = waypoint_to_preview_xy(
            cx,
            cy,
            p.width,
            p.height,
            p.map_width,
            p.map_height,
            p.local,
        ) else {
            continue;
        };
        let dx = preview_x * dst_w as i32 / p.width as i32;
        let dy = preview_y * dst_h as i32 / p.height as i32;
        if seats <= CLASSIC_MAX_SEATS {
            draw_spawn_badge(pixels, dst_w, dst_h, dx, dy, (idx + 1) as u8);
        } else {
            // A numbered badge would cover several bases at this scale.
            for y in -1..=1 {
                for x in -1..=1 {
                    put_px(pixels, dst_w, dst_h, dx + x, dy + y, MARKER_OUTLINE);
                }
            }
            put_px(pixels, dst_w, dst_h, dx, dy, MARKER_GOLD);
        }
    }
}

/// Project a Waypoints cell through LocalSize / native full-preview rules.
fn waypoint_to_preview_xy(
    cx: i32,
    cy: i32,
    preview_w: usize,
    preview_h: usize,
    map_w: usize,
    map_h: usize,
    local: [i32; 4],
) -> Option<(i32, i32)> {
    if preview_w == 0 || preview_h == 0 || map_w == 0 {
        return None;
    }
    let local_x = local[0];
    let local_y = local[1];
    let local_w = local[2];
    let local_h = local[3];
    if local_w <= 0 || local_h <= 0 {
        return None;
    }
    let native_full = map_h > 0 && preview_w == 2 * map_w && preview_h == map_h;
    let origin_x = if native_full { 0 } else { local_x };
    let origin_y = if native_full { 0 } else { local_y };
    let proj_w = if native_full { map_w as i32 } else { local_w };
    let proj_h = if native_full { map_h as i32 } else { local_h };
    if proj_w <= 0 || proj_h <= 0 {
        return None;
    }
    let preview_x = ((cx - cy + map_w as i32 - 2 * origin_x) * preview_w as i32) / (2 * proj_w);
    let preview_y = ((cx + cy - map_w as i32 - 2 * origin_y) * preview_h as i32) / (2 * proj_h);
    if preview_x < 0
        || preview_y < 0
        || preview_x as usize > preview_w
        || preview_y as usize > preview_h
    {
        return None;
    }
    Some((preview_x, preview_y))
}

fn draw_spawn_badge(pixels: &mut [u8], w: usize, h: usize, cx: i32, cy: i32, digit: u8) {
    let diam = MARKER_DIAM.clamp(16, 18);
    let r = diam / 2;
    let r2 = r * r;
    for oy in -r..=r {
        for ox in -r..=r {
            let d2 = ox * ox + oy * oy;
            if d2 > r2 {
                continue;
            }
            let color = if d2 >= (r - 1) * (r - 1) {
                MARKER_OUTLINE
            } else {
                MARKER_FILL
            };
            put_px(pixels, w, h, cx + ox, cy + oy, color);
        }
    }
    draw_digit(pixels, w, h, cx, cy, digit, MARKER_GOLD);
}

fn draw_digit(pixels: &mut [u8], w: usize, h: usize, cx: i32, cy: i32, digit: u8, color: [u8; 4]) {
    let glyph = DIGITS[digit as usize % 10];
    // scale 2 → 6×10 body, close to a normal digit inside the 17px badge.
    let scale = 2i32;
    let gw = 3i32 * scale;
    let gh = 5i32 * scale;
    let x0 = cx - gw / 2;
    let y0 = cy - gh / 2;
    // Pass 1: full black outline for every body pixel (must not interleave with fill).
    for gy in 0..5 {
        for gx in 0..3 {
            let bit = glyph[gy as usize] & (1 << (2 - gx));
            if bit == 0 {
                continue;
            }
            for sy in 0..scale {
                for sx in 0..scale {
                    let px = x0 + gx * scale + sx;
                    let py = y0 + gy * scale + sy;
                    for oy in -1i32..=1 {
                        for ox in -1i32..=1 {
                            if ox == 0 && oy == 0 {
                                continue;
                            }
                            put_px(pixels, w, h, px + ox, py + oy, DIGIT_INK);
                        }
                    }
                }
            }
        }
    }
    // Pass 2: solid bright gold body (overwrites any outline that landed on body).
    for gy in 0..5 {
        for gx in 0..3 {
            let bit = glyph[gy as usize] & (1 << (2 - gx));
            if bit == 0 {
                continue;
            }
            for sy in 0..scale {
                for sx in 0..scale {
                    let px = x0 + gx * scale + sx;
                    let py = y0 + gy * scale + sy;
                    put_px(pixels, w, h, px, py, color);
                }
            }
        }
    }
}

/// Count solid glyph body pixels for a digit at the badge scale (effective gold area).
#[cfg(test)]
fn digit_body_pixel_count(digit: u8) -> usize {
    let glyph = DIGITS[digit as usize % 10];
    let scale = 2usize;
    let mut bits = 0usize;
    for row in glyph {
        bits += row.count_ones() as usize;
    }
    bits * scale * scale
}

/// Shrink / repair skirmish seats when confirming a map with fewer player slots.
///
/// - Hidden seats retain country and color only, clearing map-specific assignments.
/// - Starts outside `1..=players` or duplicated among active seats become random.
/// - Team numbers depend on the map capacity. Player colors do not.
pub(super) fn normalize_setup(cfg: &mut Config, players: usize) {
    use rera21_profiles::seats::{CLASSIC_COLORS, CLASSIC_MAX_SEATS, SessionKind, team_limit};
    let n = SessionKind::Solo.capacity(players, players).max(2);
    cfg.setup
        .rows
        .resize(n.max(CLASSIC_MAX_SEATS), crate::config::Seat::default());
    if n <= CLASSIC_MAX_SEATS {
        for seat in &mut cfg.setup.rows {
            if seat.color as usize >= CLASSIC_COLORS {
                seat.color = crate::seat_color::RANDOM_COLOR;
            }
        }
    }
    for seat in &mut cfg.setup.rows[n..] {
        seat.cpu = 0;
        seat.start = 0;
        seat.team = 0;
    }
    let max_team = team_limit(n) as u8;
    for seat in &mut cfg.setup.rows[..n] {
        if seat.start > n as u8 {
            seat.start = 0;
        }
        if seat.team > max_team {
            seat.team = 0;
        }
    }
    let mut used = vec![false; n + 1];
    for (i, seat) in cfg.setup.rows[..n].iter_mut().enumerate() {
        let active = i == 0 || seat.cpu > 0 || super::setup::human(cfg.setup.lan_humans, i);
        if !active {
            continue;
        }
        let start = seat.start;
        if start == 0 {
            continue;
        }
        let idx = start as usize;
        if idx >= used.len() || used[idx] {
            seat.start = 0;
        } else {
            used[idx] = true;
        }
    }
}

fn put_px(pixels: &mut [u8], w: usize, h: usize, x: i32, y: i32, c: [u8; 4]) {
    if x < 0 || y < 0 {
        return;
    }
    let x = x as usize;
    let y = y as usize;
    if x >= w || y >= h {
        return;
    }
    let i = (y * w + x) * 4;
    pixels[i..i + 4].copy_from_slice(&c);
}

/// 3×5 bit glyphs for digits 0–9 (rows top→bottom, MSB = left).
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b001, 0b001, 0b001],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// Resolve a direct launch without loading every preview from the catalog.
pub(crate) fn battlefield_label(
    lib: &Library,
    cfg: &Config,
    csf: &HashMap<String, String>,
    embedded: Option<&str>,
) -> String {
    if !cfg.campaign
        && let Some((players, _)) = generated::parse(&cfg.map)
    {
        return random::nameplate(&cfg.map, players);
    }
    let pkt = read_missions(lib, &cfg.profile);
    let stem = stem_of(&cfg.map);
    if cfg.campaign {
        let desc = pkt
            .as_ref()
            .and_then(|ini| ini.get_text(&stem, "Description"))
            .unwrap_or_default();
        return resolve_label(&desc, &cfg.map, csf, true);
    }
    if let Some(pkt) = pkt.as_ref()
        && catalog_entries(pkt).any(|(_, name)| name.eq_ignore_ascii_case(&stem))
        && skirmish_modes(pkt, &stem, &cfg.map).is_some()
        && resolve_stem(lib, &stem, map_exts(&cfg.profile))
            .is_some_and(|name| basename_key(&name) == basename_key(&cfg.map))
    {
        return catalog_title(pkt, &stem, &cfg.map, csf);
    }
    loose_title(&cfg.map, embedded, csf)
}

fn display_text(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()
        && !value.contains(char::is_control)
        && !value.contains(char::REPLACEMENT_CHARACTER))
    .then_some(value)
}

fn catalog_title(pkt: &Ini, stem: &str, path: &str, csf: &HashMap<String, String>) -> String {
    if let Some(title) = pkt.get_text(stem, "DescriptionText") {
        return title.into_owned();
    }
    let description = pkt.get_text(stem, "Description").unwrap_or_default();
    resolve_label(&description, path, csf, false)
}

/// Loose maps carry a literal title. The display name is never used as a path.
fn loose_title(path: &str, embedded: Option<&str>, csf: &HashMap<String, String>) -> String {
    match embedded.and_then(display_text) {
        Some(title) => title.to_owned(),
        None => {
            let fallback = skirmish_fallback_label(path, csf);
            if fallback == basename_display(path)
                && path.rsplit_once('.').is_some_and(|(_, ext)| {
                    ext.eq_ignore_ascii_case("yrm") || ext.eq_ignore_ascii_case("mpr")
                })
            {
                return "No Name".to_owned();
            }
            fallback
        }
    }
}

fn read_missions(lib: &Library, profile: &str) -> Option<Ini> {
    let name = missions_pkt(profile);
    if !lib.has(name) {
        return None;
    }
    let bytes = lib.read(name).ok()?;
    Ini::parse(&bytes).ok()
}

pub(crate) fn load_csf(lib: &Library, profile: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for name in csf_files(profile) {
        if !lib.has(name) {
            continue;
        }
        let Ok(bytes) = lib.read(name) else {
            continue;
        };
        let Ok(map) = parse_csf(&bytes) else {
            continue;
        };
        for (k, v) in map {
            if v.is_empty() {
                continue;
            }
            out.entry(k.to_ascii_lowercase()).or_insert(v);
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

fn resolve_label(desc: &str, path: &str, csf: &HashMap<String, String>, campaign: bool) -> String {
    let raw = desc.trim();
    if !raw.is_empty() {
        if let Some(text) = lookup_csf(csf, raw) {
            return text;
        }
        let stripped = raw.trim_start_matches('$');
        if let Some(text) = lookup_csf(csf, stripped) {
            return text;
        }
        if !stripped.to_ascii_lowercase().starts_with("name:")
            && let Some(text) = lookup_csf(csf, &format!("Name:{stripped}"))
        {
            return text;
        }
        if raw.chars().any(|c| c.is_whitespace() || !c.is_ascii())
            || !raw
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '$' | '-'))
        {
            return raw.to_string();
        }
    }
    if campaign {
        campaign_label(path, "", csf)
    } else {
        skirmish_fallback_label(path, csf)
    }
}

fn skirmish_fallback_label(path: &str, csf: &HashMap<String, String>) -> String {
    let stem = stem_of(path);
    if let Some(text) = lookup_csf(csf, &stem) {
        return text;
    }
    if let Some(text) = lookup_csf(csf, &format!("Name:{stem}")) {
        return text;
    }
    basename_display(path)
}

fn campaign_label(path: &str, profile: &str, csf: &HashMap<String, String>) -> String {
    let base = basename_display(path);
    if let Some(key) = campaign_csf_key(&base, profile)
        && let Some(text) = lookup_csf(csf, &key)
    {
        return text;
    }
    let stem = stem_of(path);
    if let Some(rest) = stem.strip_prefix("all") {
        let n: u32 = rest
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        if n > 0 {
            return format!("盟军第{n}关");
        }
    }
    if let Some(rest) = stem.strip_prefix("sov") {
        let n: u32 = rest
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        if n > 0 {
            return format!("苏军第{n}关");
        }
    }
    base
}

fn campaign_csf_key(base: &str, profile: &str) -> Option<String> {
    let upper = base.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or(&upper);
    let bytes = stem.as_bytes();
    if bytes.len() < 5 {
        return None;
    }
    let side = stem.get(..3)?;
    if side != "ALL" && side != "SOV" {
        return None;
    }
    let digits: String = stem[3..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.len() < 2 {
        return None;
    }
    let code = format!("{side}{digits}");
    if profile == "yuri" {
        Some(format!("Name:{code}MD"))
    } else {
        Some(format!("Name:{code}"))
    }
}

fn lookup_csf(csf: &HashMap<String, String>, key: &str) -> Option<String> {
    csf.get(&key.to_ascii_lowercase()).cloned()
}

fn parse_modes(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_coop_only_modes(modes: &[String]) -> bool {
    if modes.is_empty() {
        return false;
    }
    modes.iter().all(|m| m == "cooperative" || m == "coop")
}

fn is_coop_map(name: &str) -> bool {
    let stem = stem_of(name);
    if stem.len() >= 6 {
        let b = stem.as_bytes();
        if b[0] == b'c'
            && (b'1'..=b'4').contains(&b[1])
            && b[2].is_ascii_alphabetic()
            && stem.ends_with("md")
            && stem[3..stem.len().saturating_sub(2)]
                .chars()
                .all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    if stem.len() >= 5 && stem.as_bytes()[0] == b'c' {
        let mut chars = stem.chars().skip(1);
        let mut saw_digit = false;
        while let Some(c) = chars.next() {
            if c.is_ascii_digit() {
                saw_digit = true;
                continue;
            }
            if c == 'm' && saw_digit {
                let mut nums = false;
                while let Some(d) = chars.next() {
                    if d.is_ascii_digit() {
                        nums = true;
                        continue;
                    }
                    return nums && matches!(d, 'a'..='c') && chars.next().is_none();
                }
            }
            break;
        }
    }
    false
}

fn is_campaign_path(name: &str, _profile: &str) -> bool {
    let lower = name.to_ascii_lowercase().replace('\\', "/");
    if lower.contains("campaign/") {
        return true;
    }
    let stem = stem_of(&lower);
    campaign_side_number(&stem).is_some()
}

fn campaign_side_number(stem: &str) -> Option<(u8, u32)> {
    let (side, rest) = stem
        .strip_prefix("all")
        .map(|r| (0u8, r))
        .or_else(|| stem.strip_prefix("sov").map(|r| (1u8, r)))
        .or_else(|| stem.strip_prefix("trn").map(|r| (2u8, r)))?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let n = digits.parse::<u32>().ok()?;
    Some((side, n))
}

fn is_yuri_exclusive_campaign(name: &str) -> bool {
    let stem = stem_of(name);
    let rest = if let Some(r) = stem.strip_prefix("all") {
        r
    } else if let Some(r) = stem.strip_prefix("sov") {
        r
    } else if let Some(r) = stem.strip_prefix("trn") {
        r
    } else {
        return false;
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return false;
    }
    let tail = &rest[digits.len()..];
    let mut chars = tail.chars();
    matches!(
        (chars.next(), chars.as_str()),
        (Some(c), md) if c.is_ascii_alphabetic() && md.eq_ignore_ascii_case("md")
    )
}

fn campaign_ord(name: &str) -> (u8, u32, String) {
    let stem = stem_of(name);
    if let Some((side, n)) = campaign_side_number(&stem) {
        return (side, n, stem);
    }
    (2, 0, stem)
}

fn missions_pkt(profile: &str) -> &'static str {
    if profile == "ra2" {
        "missions.pkt"
    } else {
        "missionsmd.pkt"
    }
}

fn csf_files(profile: &str) -> &'static [&'static str] {
    if profile == "ra2" {
        &["ra2.csf"]
    } else {
        &["ra2md.csf", "ra2.csf"]
    }
}

fn map_exts(profile: &str) -> &'static [&'static str] {
    if profile == "ra2" {
        &["map", "mpr"]
    } else {
        &["map", "mpr", "yrm"]
    }
}

fn is_valid_multimap_stem(stem: &str) -> bool {
    if stem.is_empty() || stem.contains(['/', '\\', '.']) || stem.contains("..") {
        return false;
    }
    stem.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn resolve_stem(lib: &Library, stem: &str, exts: &[&str]) -> Option<String> {
    for ext in exts {
        let path = format!("{}.{}", stem.to_ascii_lowercase(), ext);
        if lib.has(&path) {
            return Some(path);
        }
    }
    None
}

fn stem_of(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase();
    match base.rfind('.') {
        Some(i) => base[..i].to_string(),
        None => base,
    }
}

fn basename_key(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase()
}

fn basename_display(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or(name).to_string()
}

#[cfg(test)]
mod tests;
