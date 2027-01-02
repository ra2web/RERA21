//! Shared game client. Each build links one platform adapter. The native
//! executable and the browser worker drive the same Game, UI and renderer.
mod art;
#[cfg_attr(target_arch = "wasm32", path = "browser/asset_setup.rs")]
mod asset_setup;
mod audio;
mod bottom;
#[cfg(not(target_arch = "wasm32"))]
mod branding;
mod campaign;
mod canvas;
mod clipboard;
mod commands;
mod config;
mod cursor;
mod decor;
mod display;
mod fog;
mod game;
#[cfg(not(target_arch = "wasm32"))]
mod host_hooks;
mod hud;
mod input;
mod lan;
mod library;
mod lighting;
#[cfg(any(test, not(target_arch = "wasm32")))]
mod map_export;
mod map_store;
mod menu;
#[cfg_attr(target_arch = "wasm32", path = "browser/mod_session.rs")]
mod mod_session;
#[cfg_attr(target_arch = "wasm32", path = "browser/mods.rs")]
mod mods;
mod motion;
mod pips;
mod placement;
#[cfg(not(target_arch = "wasm32"))]
mod platform;
mod present;
mod scenario;
mod scene;
mod seat_color;
mod settings;
mod terrain;
#[cfg(target_arch = "wasm32")]
mod web_hash;
mod website;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(any(target_os = "macos", target_os = "ios", target_arch = "wasm32", test))]
mod pointer;
#[cfg(target_arch = "wasm32")]
pub use browser::Client;
#[cfg(target_arch = "wasm32")]
use browser::{host_audio, host_files, host_font, host_read};
#[cfg(target_os = "android")]
pub use host_hooks::set_android_resumed;
#[cfg(target_os = "ios")]
pub use host_hooks::{
    HostEvent, HostInputEvent, MouseButton, PointerKind, ScrollPhase, ScrollUnit, push_host_input,
    set_app_exit_hook, set_cursor_visibility_hook, set_hardware_input_present,
    set_pointer_lock_hook,
};
#[cfg(not(target_arch = "wasm32"))]
pub use host_hooks::{push_picked_path, set_clipboard_reader, set_file_picker};
#[cfg(any(target_os = "ios", target_os = "android"))]
pub use host_hooks::{set_touch_insets, set_website_opener};
#[cfg(not(target_arch = "wasm32"))]
pub use menu::font::{FontMetrics, PlatformFont, RasterGlyph, set_platform_font};
#[cfg(all(target_arch = "wasm32", feature = "web-threads"))]
pub use rera21_match::init_thread_pool;

pub const BUILD_LABEL: &str = env!("RERA21_BUILD_LABEL");

/// Launch from the activity thread with the platform-provided event source.
#[cfg(target_os = "android")]
pub fn run_android(app: winit::platform::android::activity::AndroidApp) -> Result<(), String> {
    config::Config::parse().and_then(|cfg| platform::run(cfg, None, app))
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub fn run_desktop() -> Result<(), String> {
    config::Config::parse().and_then(|cfg| platform::run(cfg, None))
}

#[cfg(target_os = "ios")]
pub fn run_native_with_window_hook(hook: fn(usize)) -> Result<(), String> {
    config::Config::parse().and_then(|cfg| platform::run(cfg, Some(hook)))
}
