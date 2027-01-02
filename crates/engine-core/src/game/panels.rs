//! Keep modal input separate from selection, production and battlefield orders.
use super::Game;
use crate::commands::Chord;
use crate::hud::PanelCommand;
use crate::menu::MenuAction;

impl Game {
    pub(super) fn panel_chord(&mut self, chord: Chord) -> bool {
        if !self.hud.menu {
            return false;
        }
        let key = [
            "Escape",
            "Enter",
            "ArrowUp",
            "ArrowDown",
            "PageUp",
            "PageDown",
            "Home",
            "End",
            "Backspace",
            "Delete",
            "ArrowLeft",
            "ArrowRight",
            "Ctrl+KeyA",
            "KeyY",
            "KeyN",
            "Digit0",
            "Digit1",
            "Digit2",
            "Digit3",
            "Digit4",
            "Digit5",
            "Digit6",
            "Digit7",
            "Digit8",
            "Digit9",
            "Numpad0",
            "Numpad1",
            "Numpad2",
            "Numpad3",
            "Numpad4",
            "Numpad5",
            "Numpad6",
            "Numpad7",
            "Numpad8",
            "Numpad9",
        ]
        .into_iter()
        .find(|s| Chord::script(s) == Some(chord))
        .unwrap_or("");
        if let Some(cmd) = self.hud.dialog_key(key) {
            self.panel_action(cmd);
            return true;
        }
        if chord.reserved() == Some(crate::commands::Command::Options) {
            if self.hud.sound_open()
                && let Err(err) = self.audio.persist()
            {
                self.hud.panel_error(err);
                return true;
            }
            self.on_escape();
            return true;
        }
        self.hud.panel_chord(chord)
    }
    pub(super) fn panel_pointer(&mut self, action: &str, x: i32, y: i32) {
        self.press_origin = None;
        self.input.hover = (x, y);
        let mut speed = self.clock.speed();
        let rate = self.hud.panel_scroll_rate();
        let command = self.hud.panel_pointer(action, x, y, &mut speed);
        if rate != self.hud.panel_scroll_rate() {
            self.mouse_scroll.set_rate(self.hud.panel_scroll_rate());
        }
        if self.cfg.setup.lan_humans == 0 && speed != self.clock.speed() {
            self.clock.set_local_speed(speed);
            self.cfg.set_local_speed(speed);
        }
        self.panel_action(command);
    }

    pub(super) fn prepare_options(&mut self) {
        #[cfg(any(test, target_arch = "wasm32"))]
        self.hud
            .set_browser_fullscreen(self.display.browser_fullscreen());
        // Browsers have no local slot directory. Report this only when
        // the player explicitly asks to load or save a game.
        if !cfg!(target_arch = "wasm32") && self.hud.needs_slots() {
            self.refresh_slots();
        }
    }

    fn refresh_slots(&mut self) {
        match self.list_saves() {
            Ok(rows) => self.hud.load_slots(rows),
            Err(err) => {
                self.hud.load_slots(Vec::new());
                self.hud.panel_error(err)
            }
        }
    }

    pub(crate) fn text_input_area(&self) -> Option<crate::menu::dialogs::Rect> {
        if let Some(page) = &self.asset_page {
            return page.text_area();
        }
        if self.is_loading() {
            None
        } else if self.in_shell() {
            self.menu.as_ref()?.player_name_area()
        } else {
            self.hud.save_edit_area()
        }
    }

    pub(crate) fn input_text(&mut self, text: &str) {
        if let Some(page) = &mut self.asset_page {
            return page.input(text);
        }
        if self.text_input_area().is_none() {
            return;
        }
        if self.in_shell() {
            if let Some(menu) = self.menu.as_mut() {
                menu.input_player_name(text);
            }
        } else {
            self.hud.input_name(text);
        }
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn select_all_text(&mut self) {
        if self.text_input_area().is_none() {
            return;
        }
        if self.in_shell() {
            self.shell_key("Ctrl+KeyA");
        } else {
            let _ = self.hud.dialog_key("Ctrl+KeyA");
        }
    }

    pub(super) fn show_load_error(&mut self, error: String) {
        if let Some(menu) = self.menu.as_mut() {
            menu.show_error(error);
        } else {
            self.hud.panel_error(error);
        }
    }

    pub(super) fn apply_menu_action(&mut self) {
        if let Some(saved) = self.menu.as_mut().and_then(|menu| menu.take_skirmish())
            && let Some(folder) = crate::settings::directory()
            && let Err(error) = saved.save(&folder, &self.cfg)
        {
            self.show_load_error(error.to_string());
        }
        let Some(action) = self.menu.as_mut().and_then(|m| m.take_action()) else {
            return;
        };
        match action {
            #[cfg(not(target_arch = "wasm32"))]
            MenuAction::Lan(action) => self.lan_action(action),
            #[cfg(target_arch = "wasm32")]
            MenuAction::Lan(_action) => {
                self.show_load_error("LAN requires the desktop client.".into())
            }
            MenuAction::Visit(page) => {
                if self.cfg.interactive()
                    && !page.open()
                    && let Some(menu) = &mut self.menu
                {
                    menu.website_error();
                }
            }
            MenuAction::GameData => self.manage_assets(),
            MenuAction::Mods => self.manage_mods(None),
            MenuAction::SaveAssists => {
                if let Err(error) = crate::settings::save_assists(self.cfg.setup.assists) {
                    self.show_load_error(error.to_string());
                }
            }
            MenuAction::SavePlayerName(name) => {
                if let Err(error) = self.lib.set_player_name(name) {
                    self.show_load_error(error.to_string());
                }
                if let Some(menu) = self.menu.as_mut() {
                    menu.refresh_player_name(&self.lib);
                }
            }
            MenuAction::List => {
                let rows = self.list_saves();
                if let Some(menu) = self.menu.as_mut() {
                    menu.load_slots(rows)
                }
            }
            MenuAction::Load(id) => {
                if let Err(err) = self.load_game(&id) {
                    self.show_load_error(err)
                }
            }
            MenuAction::Sound => {
                if let Some(menu) = self.menu.as_mut() {
                    menu.sound_settings(self.audio.settings());
                }
            }
            MenuAction::Preview(settings) => self.audio.adjust(settings),
            MenuAction::Persist => {
                if let Err(err) = self.audio.persist() {
                    self.show_load_error(err)
                }
            }
        }
    }

    fn panel_action(&mut self, command: PanelCommand) {
        match command {
            PanelCommand::None => (),
            PanelCommand::Lines(_) | PanelCommand::ShowHidden(_) | PanelCommand::ToggleTips => {
                self.audio.general("guicheckboxsound")
            }
            PanelCommand::Preview(settings) => {
                let old = self.audio.settings();
                if old.shuffle != settings.shuffle || old.repeat != settings.repeat {
                    self.audio.general("guicheckboxsound");
                }
            }
            _ => self.audio.general("guimainbuttonsound"),
        }
        match command {
            PanelCommand::None | PanelCommand::Click | PanelCommand::ToggleTips => {}
            PanelCommand::Resume => self.close_battle_menu(),
            PanelCommand::ShowHidden(enabled) => {
                if let Err(err) = self.lib.save_hidden_preference(enabled) {
                    self.show_load_error(err.to_string());
                }
            }
            PanelCommand::Lines(value) => self.show_action_lines = value,
            PanelCommand::Leave => {
                self.close_battle_menu();
                if !self.resign_skirmish() {
                    self.hud.return_to_menu = true;
                    self.handle_return_to_menu();
                }
            }
            PanelCommand::Restart => {
                if self.cfg.campaign
                    && let Err(err) = self.begin_battle()
                {
                    self.message = Some(err);
                    self.close_battle_menu();
                }
            }
            PanelCommand::Save => {
                let id = self.hud.save_id().map(str::to_owned);
                let title = self.hud.save_name().to_owned();
                match self.save_game(&title, id.as_deref()) {
                    Ok(()) => self.hud.saved_ok(),
                    Err(err) => self.hud.panel_error(err),
                }
            }
            PanelCommand::RefreshSlots => self.refresh_slots(),
            PanelCommand::Load => {
                if let Some(id) = self.hud.save_id().map(str::to_owned)
                    && let Err(err) = self.load_game(&id)
                {
                    self.show_load_error(err)
                }
            }
            PanelCommand::Delete => {
                if let Some(id) = self.hud.save_id() {
                    match self.delete_save(id) {
                        Ok(()) => {
                            self.hud.deleted_ok();
                            self.refresh_slots();
                        }
                        Err(err) => self.hud.panel_error(err),
                    }
                }
            }
            PanelCommand::OpenSound => self.hud.open_sound(
                self.audio.settings(),
                self.audio.tracks(),
                self.audio.current(),
            ),
            PanelCommand::Listen(index) => {
                self.audio.play_track(index);
            }
            PanelCommand::StopMusic => {
                self.audio.stop_music();
            }
            PanelCommand::Preview(settings) => self.audio.adjust(settings),
            PanelCommand::Persist => {
                if let Err(err) = self.audio.persist() {
                    self.hud.panel_error(err)
                }
            }
            PanelCommand::OpenKeys => self.hud.load_keyboard(self.bindings.rows(), None),
            PanelCommand::Assign(command, key) => {
                let error = self.remap(command, key).err();
                self.hud.load_keyboard(self.bindings.rows(), error);
            }
            PanelCommand::Reset => {
                let error = self.reset_bindings().err();
                self.hud.load_keyboard(self.bindings.rows(), error);
            }
        }
    }
}
