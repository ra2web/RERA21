//! The shell owns text editing, selection and a temporary copy of the game
//! settings. Only a confirmed room snapshot can take us into a multiplayer game.
use super::{
    Catalog, Config, Menu, MenuAction, Panel,
    dialogs::{List, Name, Pick, Rect, contains},
    maps,
};
use crate::lan::{Action, Room, View};
use crate::settings::SkirmishMap;
use rera21_profiles::seats::SessionKind;

const PLAYER: Rect = (176, 77, 404, 28);
const LIST: Rect = (52, 154, 528, 193);
const ADDRESS: Rect = (176, 369, 404, 28);
const PASSWORD: Rect = (176, 410, 404, 28);
const PASSWORD_BYTES: usize = 64;
const TEXT: u32 = 15;
mod addresses;
mod view;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Address,
    Password,
}

pub(super) struct Lobby {
    english: bool,
    view: View,
    list: List,
    addresses: addresses::Addresses,
    pressed: Option<Pick>,
    field: Option<Field>,
    address: Name,
    password: Name,
    solo: Option<(Config, SkirmishMap)>,
}

impl Lobby {
    pub(super) fn new(maps: &Catalog) -> Self {
        let english = std::env::var("RERA21_LANGUAGE").ok().map_or_else(
            || maps.caption("gui:back", "返回").is_ascii(),
            |locale| locale.to_ascii_lowercase().starts_with("en"),
        );
        Self {
            english: maps.ui.english_or(english),
            view: View::default(),
            list: List::default(),
            addresses: addresses::Addresses::default(),
            pressed: None,
            field: None,
            address: Name::new(ADDRESS, TEXT, Some(128)),
            // Keep one extra character to detect oversized pastes instead of
            // silently hosting with a truncated password.
            password: Name::new(PASSWORD, TEXT, Some(PASSWORD_BYTES + 1)).masked(),
            solo: None,
        }
    }

    pub(super) fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    pub(super) fn area(&self, panel: &Panel) -> Option<Rect> {
        if panel.name.is_some() {
            return Some(PLAYER);
        }
        self.field.map(|field| match field {
            Field::Address => ADDRESS,
            Field::Password => PASSWORD,
        })
    }

    pub(super) fn editor<'a>(&'a mut self, panel: &'a mut Panel) -> Option<&'a mut Name> {
        match self.field {
            Some(Field::Address) => Some(&mut self.address),
            Some(Field::Password) => Some(&mut self.password),
            None => panel.name.as_mut(),
        }
    }

    pub(super) fn cancel_press(&mut self) {
        self.pressed = None;
        self.addresses.cancel();
    }

    pub(super) fn copy_pointer(&mut self, action: &str, xy: (i32, i32), now: u128) -> bool {
        self.addresses
            .pointer(action, xy, now, crate::clipboard::write)
    }

    pub(super) fn scroll(&mut self, lines: f32) {
        let pick = if lines > 0.0 { Pick::Up } else { Pick::Down };
        self.list.scroll(pick, self.view.servers.len(), LIST);
    }
}

fn ready(room: &Room) -> bool {
    room.players.iter().any(|p| p.row == room.local && p.ready)
}

impl Menu {
    pub(super) fn lan_action(&mut self, action: Action) {
        self.error = None;
        self.pending_action = Some(MenuAction::Lan(action));
    }

    pub(super) fn lan_row(&mut self, row: usize, cfg: &mut Config) {
        if self.page == "multiplayer" {
            if row == 8 {
                self.navigate_back(cfg);
            } else {
                self.lan.field = (row == 1).then_some(Field::Address);
                self.set_page("lan");
                self.lan_action(Action::Browse);
            }
            return;
        }
        if !self.row_enabled(row, cfg) {
            return;
        }
        match row {
            0 | 1 => {
                let password = self.lan.password.text().to_owned();
                if password.len() > PASSWORD_BYTES {
                    self.lan.field = Some(Field::Password);
                    self.show_error(
                        self.lan
                            .t(
                                "密码不能超过 64 个 UTF-8 字节",
                                "Password cannot exceed 64 UTF-8 bytes.",
                            )
                            .into(),
                    );
                    return;
                }
                let action = if row == 0 {
                    self.lan.solo = Some((cfg.clone(), self.maps.skirmish_map()));
                    cfg.map = self.maps.name(false).to_owned();
                    cfg.campaign = false;
                    self.prepare_setup(cfg);
                    self.prepare_online(cfg);
                    Action::Host(password)
                } else {
                    Action::Join(self.lan.address.text().to_owned(), password)
                };
                self.lan.field = None;
                self.lan_action(action);
            }
            2 => self.lan_action(Action::Browse),
            3 => {
                self.lan.field = Some(Field::Address);
                if let Some(address) = clipboard().filter(|v| !v.trim().is_empty()) {
                    self.lan.address.select_initial(address.trim());
                    self.error = None;
                } else {
                    self.show_error(
                        self.lan
                            .t("剪贴板中没有可用的地址", "No address on clipboard.")
                            .into(),
                    );
                }
            }
            8 => {
                self.restore_solo(cfg);
                self.lan = Lobby::new(&self.maps);
                self.set_page("multiplayer");
                self.lan_action(Action::Close);
            }
            _ => {}
        }
    }

    pub(super) fn lan_key(&mut self, key: &str, cfg: &mut Config) {
        if key == "Escape" {
            if self.panel.name.take().is_none() && self.lan.field.take().is_none() {
                self.lan_row(8, cfg);
            }
            return;
        }
        if self.lan.view.busy {
            return;
        }
        if key == "Tab" {
            self.commit_player_name();
            self.lan.field = match self.lan.field {
                Some(Field::Address) => Some(Field::Password),
                _ => Some(Field::Address),
            };
            return;
        }
        if matches!(key, "Enter" | "NumpadEnter") {
            if self.panel.name.is_some() {
                self.commit_player_name();
            } else {
                self.lan_row(1, cfg);
            }
            return;
        }
        if let Some(field) = self.lan.editor(&mut self.panel) {
            field.key(key);
        } else if let Some(row) = self
            .lan
            .list
            .move_key(key, self.lan.view.servers.len(), LIST)
        {
            self.choose_server(row, false, cfg);
        }
    }

    pub(super) fn lan_pointer(&mut self, action: &str, xy: (i32, i32), cfg: &mut Config) {
        if self.lan.view.busy {
            return;
        }
        let len = self.lan.view.servers.len();
        if matches!(action, "move" | "up")
            && let Some(Pick::Thumb(anchor)) = self.lan.pressed
        {
            self.lan.list.drag(anchor, xy.1, len, LIST);
            if action == "up" {
                self.lan.cancel_press();
            }
            return;
        }
        let hit = self.lan.list.hit(xy, len, LIST);
        match action {
            "down" => {
                self.lan.pressed = hit;
                if !contains(xy, PLAYER) {
                    self.commit_player_name();
                }
                let field = if contains(xy, ADDRESS) {
                    Some(Field::Address)
                } else if contains(xy, PASSWORD) {
                    Some(Field::Password)
                } else {
                    None
                };
                self.lan.field = field;
                if contains(xy, PLAYER) && self.panel.name.is_none() {
                    let mut name = Name::new(PLAYER, TEXT, None);
                    name.select_initial(&self.panel.local_name);
                    self.panel.name = Some(name);
                } else if let Some(editor) = self.lan.editor(&mut self.panel) {
                    editor.click(xy.0);
                }
            }
            "up" => {
                if let Some(pick) = self.lan.pressed.take()
                    && Some(pick) == hit
                {
                    if let Pick::Row(row) = pick {
                        self.choose_server(row, true, cfg);
                    } else {
                        self.lan.list.scroll(pick, len, LIST);
                    }
                }
            }
            "right" => {
                self.lan.cancel_press();
                self.lan.field = None;
            }
            _ => {}
        }
    }

    fn choose_server(&mut self, row: usize, click: bool, cfg: &mut Config) {
        let Some(server) = self.lan.view.servers.get(row) else {
            return;
        };
        let repeated = server.address == self.lan.address.text();
        self.lan.address.select_initial(&server.address);
        self.lan.field = None;
        let at = click.then(|| self.capture_time.unwrap_or_else(web_time::Instant::now));
        if self
            .lan
            .list
            .choose(row, self.lan.view.servers.len(), LIST, at)
            && repeated
        {
            self.lan_row(1, cfg);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn lan_english(&self) -> bool {
        self.lan.english
    }

    pub(crate) fn lan_capacity(&self) -> usize {
        let slots = self.maps.players(false);
        // The map can hold more AI seats than connected players.
        SessionKind::Solo.capacity(slots, slots)
    }

    fn prepare_online(&mut self, cfg: &mut Config) {
        maps::normalize_setup(cfg, self.lan_capacity());
        cfg.setup.skirmish_map = None;
        cfg.setup.lan_humans |= 1;
    }

    pub(super) fn setup_players(&self) -> usize {
        self.panel.room.as_ref().map_or_else(
            || self.maps.players(false).max(2),
            |room| room.capacity.min(SessionKind::Solo.limit()),
        )
    }

    pub(super) fn confirm_room_map(&mut self, cfg: &mut Config) {
        let Some(room) = &self.panel.room else { return };
        let n = self.maps.players(true);
        if room.local != 0 || self.maps.manager.open || self.maps.field_area().is_some() {
            return;
        }
        if n < 2
            || room
                .players
                .iter()
                .any(|p| p.row >= SessionKind::Online.capacity(n, n))
        {
            self.show_error(
                self.lan
                    .t(
                        "地图无法容纳当前玩家，请选择更大的地图",
                        "Choose a map with room for all occupied player slots.",
                    )
                    .into(),
            );
            return;
        }
        if self.maps.commit(cfg) {
            self.prepare_setup(cfg);
            self.prepare_online(cfg);
            self.set_page("setup");
            self.lan_action(Action::Configure);
        }
    }

    pub(super) fn configure_room(&mut self, cfg: &Config) {
        let Some(room) = &self.panel.room else { return };
        if room.local == 0 {
            self.lan_action(Action::Configure);
        } else if let Some(&seat) = cfg.setup.rows.get(room.local) {
            self.lan_action(Action::ChangeSeat(seat));
        }
    }

    pub(super) fn confirm_room(&mut self) {
        let Some(room) = &self.panel.room else { return };
        let action = if room.local == 0 {
            Action::Start
        } else {
            Action::Ready(!ready(room))
        };
        self.lan_action(action);
    }

    pub(super) fn leave_room(&mut self, cfg: &mut Config) {
        self.restore_solo(cfg);
        self.set_page("lan");
        self.lan_action(Action::Leave);
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn take_solo_config(&mut self) -> Option<Config> {
        let (saved, _) = self.lan.solo.take()?;
        // A remote start can arrive mid-click. Retire the room and all input,
        // keeping the committed map and seat art for the loading screen.
        self.cancel_press();
        self.panel.close();
        self.panel.room = None;
        self.pending_action = None;
        self.lan = Lobby::new(&self.maps);
        self.nav = super::NavAnim::idle();
        self.apply_page("main");
        Some(saved)
    }

    fn restore_solo(&mut self, cfg: &mut Config) {
        self.panel.close();
        self.panel.room = None;
        self.setup_press = None;
        if let Some((saved, map)) = self.lan.solo.take() {
            *cfg = saved;
            self.maps.manager.close();
            self.maps.leave_campaign_browse();
            self.maps.restore_map(&map, &cfg.profile);
        }
    }

    /// A server update can arrive between the two halves of a click. Do not
    /// let an old editor modify a newly occupied row or a replacement map.
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn update_lan(&mut self, mut view: View, cfg: &mut Config) {
        let entering = self.panel.room.is_none();
        if let Some(room) = view.room.take() {
            if entering {
                self.lan
                    .solo
                    .get_or_insert_with(|| (cfg.clone(), self.maps.skirmish_map()));
                self.lan.password.select_initial("");
                self.lan.field = None;
                self.lan.cancel_press();
                self.set_page("setup");
            }
            if self
                .panel
                .room
                .as_ref()
                .is_none_or(|old| old.address != room.address)
            {
                self.lan.addresses = addresses::Addresses::new(&room.address);
            }
            let map_changed = self.maps.name(false) != room.map;
            let reset = entering
                || map_changed
                || self
                    .panel
                    .room
                    .as_ref()
                    .is_some_and(|old| old.map != room.map || old.capacity != room.capacity);
            let changed = reset
                || (self.setup_press.is_none()
                    && (cfg.setup != room.setup || cfg.speed != room.speed))
                || self.panel.room.as_ref().is_some_and(|old| {
                    old.setup != room.setup
                        || old.speed != room.speed
                        || old.local != room.local
                        || ready(old) != ready(&room)
                });
            if changed {
                self.lan.cancel_press();
                self.panel.close();
                self.setup_press = None;
                self.press_rail = false;
                self.press_row = None;
                if map_changed {
                    self.maps.select_lan_map(&room.map, room.capacity);
                }
                cfg.map.clone_from(&room.map);
                cfg.campaign = false;
                cfg.setup = room.setup.clone();
                cfg.speed = room.speed;
                self.panel
                    .sync_room(self.maps.committed_dialog(), reset, &room, self.lan.english);
            }
            self.panel.room = Some(room);
        } else {
            if self.panel.room.is_some() {
                // Disconnection may also interrupt a transition to the map picker.
                self.nav = super::NavAnim::idle();
                self.apply_page("lan");
            }
            if self.lan.solo.is_some() && !view.busy {
                self.restore_solo(cfg);
            }
            if let Some(Pick::Row(index)) = self.lan.pressed
                && self.lan.view.servers.get(index).map(|s| &s.address)
                    != view.servers.get(index).map(|s| &s.address)
            {
                self.lan.cancel_press();
            }
            if let Some(index) = view
                .servers
                .iter()
                .position(|s| s.address == self.lan.address.text())
            {
                self.lan.list.index = index;
            }
            self.lan.list.reveal(view.servers.len(), LIST);
        }
        self.lan.view = view;
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn clipboard() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

#[cfg(all(
    not(target_arch = "wasm32"),
    not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
))]
fn clipboard() -> Option<String> {
    crate::host_hooks::read_clipboard()
}

#[cfg(target_arch = "wasm32")]
fn clipboard() -> Option<String> {
    None
}
