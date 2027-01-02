//! Display preferences live outside the simulation and the mounted game data.
//! The options page edits a draft. Only an accepted choice reaches the window.
use serde::{Deserialize, Serialize};
#[cfg(any(test, not(target_arch = "wasm32")))]
use std::io::{self, Write};
use std::path::Path;

pub(crate) const MIN_ZOOM: u16 = 50;
pub(crate) const MAX_ZOOM: u16 = 400;
pub(crate) const ZOOM_STEP: u16 = 25;

const FILE: &str = "display.json";
type Resolution = (u32, u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WheelMode {
    #[default]
    Ctrl,
    Always,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DisplayChoice {
    pub fullscreen: bool,
    pub monitor: usize,
    pub resolution: Option<Resolution>,
    pub widescreen: bool,
    pub zoom_percent: u16,
    pub wheel: WheelMode,
}

impl Default for DisplayChoice {
    fn default() -> Self {
        Self {
            fullscreen: false,
            monitor: 0,
            resolution: None,
            widescreen: true,
            zoom_percent: if cfg!(any(target_os = "ios", target_os = "android")) {
                200
            } else {
                100
            },
            wheel: WheelMode::Ctrl,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    #[serde(flatten)]
    choice: DisplayChoice,
    #[serde(default)]
    monitor_name: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Screen {
    name: String,
    resolutions: Vec<Resolution>,
}

impl Screen {
    pub(crate) fn new(
        name: String,
        extent: Resolution,
        modes: impl IntoIterator<Item = Resolution>,
    ) -> Self {
        // Include useful window sizes even when the OS offers only the native mode.
        let presets = [
            (640, 480),
            (800, 600),
            (1024, 768),
            (1280, 720),
            (1280, 800),
            (1280, 960),
            (1366, 768),
            (1440, 900),
            (1600, 900),
            (1680, 1050),
            (1920, 1080),
            (1920, 1200),
            (2560, 1440),
            (2560, 1600),
            (3440, 1440),
            (3840, 2160),
        ];
        let mut resolutions: Vec<_> = modes
            .into_iter()
            .chain(presets)
            .chain([extent])
            .filter(|&(w, h)| (640..=extent.0).contains(&w) && (480..=extent.1).contains(&h))
            .collect();
        resolutions.sort_unstable();
        resolutions.dedup();
        Self { name, resolutions }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DisplayState {
    applied: DisplayChoice,
    draft: DisplayChoice,
    screens: Vec<Screen>,
    saved_name: Option<String>,
    pending: Option<DisplayChoice>,
    #[cfg(any(test, target_arch = "wasm32"))]
    browser_fullscreen_supported: bool,
}

impl Default for DisplayState {
    fn default() -> Self {
        Self {
            applied: DisplayChoice::default(),
            draft: DisplayChoice::default(),
            // Headless scripts have no physical monitors to query.
            screens: vec![Screen::new("1".into(), (3840, 2160), [])],
            saved_name: None,
            pending: None,
            #[cfg(any(test, target_arch = "wasm32"))]
            browser_fullscreen_supported: false,
        }
    }
}

impl DisplayState {
    pub(crate) fn load() -> Self {
        crate::settings::directory()
            .map(|dir| Self::read(&dir))
            .unwrap_or_default()
    }

    fn read(dir: &Path) -> Self {
        let Some(Stored {
            mut choice,
            monitor_name,
        }) = std::fs::read(dir.join(FILE))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
        else {
            return Self::default();
        };
        choice.zoom_percent = choice.zoom_percent.clamp(MIN_ZOOM, MAX_ZOOM);
        if choice.resolution.is_some_and(|(w, h)| {
            w < 640 || h < 480 || w > u32::from(u16::MAX) || h > u32::from(u16::MAX)
        }) {
            choice.resolution = None;
        }
        Self {
            draft: choice,
            applied: choice,
            saved_name: monitor_name,
            ..Self::default()
        }
    }

    /// Offscreen sessions never receive native monitor events. Validate the
    /// stored choice before the first frame, just as for a newly attached screen.
    pub(crate) fn use_virtual_screen(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            let surface = (
                crate::present::CONTENT_WIDTH,
                crate::present::CONTENT_HEIGHT,
            );
            self.screens = vec![Screen {
                name: "Web".into(),
                resolutions: vec![surface],
            }];
            self.applied.resolution = Some(surface);
            self.applied.widescreen = false;
        }
        self.applied = self.valid(self.applied);
        self.draft = self.applied;
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    fn write(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(
            &mut file,
            &Stored {
                choice: self.applied,
                monitor_name: self.saved_name.clone(),
            },
        )?;
        file.write_all(b"\n")?;
        file.as_file().sync_all()?;
        file.persist(dir.join(FILE)).map_err(|e| e.error)?;
        Ok(())
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn save(&self) {
        if let Some(dir) = crate::settings::directory()
            && let Err(error) = self.write(&dir)
        {
            eprintln!("Unable to save display settings: {error}");
        }
    }

    pub(crate) fn applied(&self) -> DisplayChoice {
        self.applied
    }
    pub(crate) fn draft(&self) -> DisplayChoice {
        self.draft
    }
    pub(crate) fn draft_mut(&mut self) -> &mut DisplayChoice {
        &mut self.draft
    }
    pub(crate) fn monitor_count(&self) -> usize {
        self.screens.len()
    }
    pub(crate) fn monitor_name(&self) -> &str {
        self.screens
            .get(self.draft.monitor)
            .map_or("1", |s| &s.name)
    }

    /// Keep a monitor by name when another display is disconnected or reordered.
    /// If the selected screen is gone, fall back to the primary desktop.
    #[cfg(any(
        test,
        not(any(target_arch = "wasm32", target_os = "ios", target_os = "android"))
    ))]
    pub(crate) fn install(&mut self, screens: Vec<Screen>, primary: usize) {
        if screens.is_empty() {
            return;
        }
        let next_index = |old: usize, name: Option<&str>| {
            let Some(name) = name else { return primary };
            if screens.get(old).is_some_and(|s| s.name == name) {
                old
            } else {
                screens
                    .iter()
                    .position(|s| s.name == name)
                    .unwrap_or(primary)
            }
        };
        let applied = next_index(self.applied.monitor, self.saved_name.as_deref());
        let draft = if self.draft.monitor == self.applied.monitor {
            applied
        } else {
            next_index(self.draft.monitor, Some(self.monitor_name()))
        };
        self.screens = screens;
        self.applied.monitor = applied;
        self.draft.monitor = draft;
        self.applied = self.valid(self.applied);
        self.draft = self.valid(self.draft);
        self.saved_name = Some(self.screens[self.applied.monitor].name.clone());
    }

    fn valid(&self, mut choice: DisplayChoice) -> DisplayChoice {
        if choice.monitor >= self.screens.len() {
            choice.monitor = 0;
        }
        if choice
            .resolution
            .is_some_and(|size| !self.screens[choice.monitor].resolutions.contains(&size))
        {
            choice.resolution = None;
        }
        choice.zoom_percent = choice.zoom_percent.clamp(MIN_ZOOM, MAX_ZOOM);
        choice
    }

    /// Browser mode is observed, never requested via Apply. Keep other
    /// edits intact even if Escape changes fullscreen during a settings edit.
    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn observe_browser_fullscreen(&mut self, active: bool, supported: bool) {
        self.browser_fullscreen_supported = supported;
        self.applied.fullscreen = active;
        self.draft.fullscreen = active;
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn browser_fullscreen(&self) -> Option<bool> {
        self.browser_fullscreen_supported
            .then_some(self.applied.fullscreen)
    }

    pub(crate) fn toggle_fullscreen(&mut self) {
        self.draft.fullscreen = !self.draft.fullscreen;
    }

    pub(crate) fn cycle_monitor(&mut self, next: bool) {
        self.draft.monitor = cycle(self.draft.monitor, self.screens.len(), next);
        self.draft = self.valid(self.draft);
    }

    pub(crate) fn cycle_resolution(&mut self, next: bool) {
        let Some(screen) = self.screens.get(self.draft.monitor) else {
            return;
        };
        let entries = &screen.resolutions;
        // Slot zero is automatic, including on a screen with no usable modes.
        let current = self
            .draft
            .resolution
            .and_then(|size| entries.iter().position(|r| *r == size))
            .map_or(0, |i| i + 1);
        let index = cycle(current, entries.len() + 1, next);
        self.draft.resolution = index.checked_sub(1).map(|i| entries[i]);
    }

    pub(crate) fn apply(&mut self) {
        self.draft = self.valid(self.draft);
        if self.draft != self.applied {
            self.pending.get_or_insert(self.applied);
            self.applied = self.draft;
            self.saved_name = Some(self.monitor_name().to_owned());
        }
    }

    pub(crate) fn cancel(&mut self) {
        self.draft = self.applied;
    }

    /// A keyboard shortcut only commits the window mode, even while a menu is open.
    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn shortcut(&mut self) {
        self.pending.get_or_insert(self.applied);
        self.applied.fullscreen = !self.applied.fullscreen;
        self.draft.fullscreen = self.applied.fullscreen;
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn take_change(&mut self) -> Option<DisplayChoice> {
        self.pending.take()
    }

    /// Native window controls and dragging between monitors can update the
    /// active mode independently of any unsaved changes in the dialog.
    #[cfg(any(
        test,
        not(any(target_arch = "wasm32", target_os = "ios", target_os = "android"))
    ))]
    pub(crate) fn observe(&mut self, fullscreen: bool, monitor: Option<usize>) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let previous = self.applied;
        self.applied.fullscreen = fullscreen;
        if let Some(index) = monitor.filter(|&i| i < self.screens.len()) {
            self.applied.monitor = index;
        }
        if previous == self.applied {
            return false;
        }
        self.applied = self.valid(self.applied);
        if self.draft.fullscreen == previous.fullscreen {
            self.draft.fullscreen = fullscreen;
        }
        if self.draft.monitor == previous.monitor {
            self.draft.monitor = self.applied.monitor;
            self.draft = self.valid(self.draft);
        }
        self.saved_name = Some(self.screens[self.applied.monitor].name.clone());
        true
    }
}

fn cycle(index: usize, len: usize, next: bool) -> usize {
    let index = index % len;
    if next {
        (index + 1) % len
    } else {
        (index + len - 1) % len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitors() -> Vec<Screen> {
        vec![
            Screen::new(
                "Wide".into(),
                (1920, 1080),
                [(1920, 1080), (4096, 2160), (100, 100)],
            ),
            Screen::new("Small".into(), (1024, 768), []),
        ]
    }

    #[test]
    fn a_draft_does_not_reconfigure_the_window_until_applied() {
        let mut display = DisplayState::default();
        display.install(monitors(), 0);
        assert_eq!(display.monitor_count(), 2);
        display.cycle_resolution(false);
        assert_eq!(display.draft().resolution, Some((1920, 1080)));
        display.cycle_resolution(true);
        assert_eq!(display.draft().resolution, None);
        display.cycle_resolution(false);
        display.toggle_fullscreen();
        display.cycle_monitor(true);
        assert_eq!(display.monitor_name(), "Small");
        assert_eq!(display.draft().resolution, None);
        display.cancel();
        assert_eq!(display.draft(), DisplayChoice::default());
        assert_eq!(display.take_change(), None);
        display.toggle_fullscreen();
        display.apply();
        display.draft_mut().zoom_percent = 175;
        display.apply();
        assert_eq!(display.take_change(), Some(DisplayChoice::default()));
        assert_eq!(display.take_change(), None);
        assert_eq!(display.applied().zoom_percent, 175);
        assert!(display.applied().fullscreen);
    }

    #[test]
    fn monitor_identity_survives_reordering_and_falls_back_after_unplug() {
        let dir = tempfile::tempdir().unwrap();
        let mut display = DisplayState::default();
        display.install(monitors(), 1);
        display.cycle_monitor(false);
        display.cycle_resolution(false);
        display.draft_mut().wheel = WheelMode::Always;
        display.apply();
        display.write(dir.path()).unwrap();
        let mut restored = DisplayState::read(dir.path());
        assert_eq!(restored.applied(), display.applied());
        let mut screens = monitors();
        screens.reverse();
        restored.install(screens, 0);
        assert_eq!(restored.monitor_name(), "Wide");
        assert_eq!(restored.applied().monitor, 1);
        assert_eq!(restored.applied().resolution, Some((1920, 1080)));
        restored.install(vec![monitors().remove(1)], 0);
        assert_eq!(restored.monitor_name(), "Small");
        assert_eq!(restored.applied().resolution, None);
        assert_eq!(restored.draft(), restored.applied());
    }

    #[test]
    fn invalid_preferences_have_safe_defaults_and_can_be_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, b"invalid").unwrap();
        assert_eq!(
            DisplayState::read(dir.path()).applied(),
            DisplayChoice::default()
        );
        std::fs::write(&path, br#"{"resolution":[0,0],"zoom_percent":65535}"#).unwrap();
        let restored = DisplayState::read(dir.path());
        assert_eq!(restored.applied().resolution, None);
        assert_eq!(restored.applied().zoom_percent, MAX_ZOOM);
        assert!(restored.applied().widescreen);
        restored.write(dir.path()).unwrap();
        assert_eq!(DisplayState::read(dir.path()).applied(), restored.applied());
        std::fs::write(&path, br#"{"monitor":22,"resolution":[65535,65535]}"#).unwrap();
        let mut headless = DisplayState::read(dir.path());
        headless.use_virtual_screen();
        assert_eq!(headless.draft(), DisplayChoice::default());
    }

    #[test]
    fn native_changes_and_shortcuts_keep_unrelated_dialog_edits_private() {
        let mut display = DisplayState::default();
        display.install(monitors(), 0);
        display.draft_mut().wheel = WheelMode::Off;
        display.shortcut();
        assert!(!display.observe(false, Some(0)));
        assert!(display.applied().fullscreen);
        assert_eq!(display.applied().wheel, WheelMode::Ctrl);
        assert_eq!(display.take_change(), Some(DisplayChoice::default()));
        assert!(display.observe(false, Some(1)));
        assert!(!display.draft().fullscreen);
        assert_eq!(display.draft().wheel, WheelMode::Off);
        assert_eq!(display.monitor_name(), "Small");
        display.cancel();
        assert_eq!(display.draft().wheel, WheelMode::Ctrl);
        assert_eq!(display.draft().monitor, 1);
    }
}
