//! Optional host-shell hooks (safe Rust) for platforms without desktop crates
//! such as `arboard` or `rfd` (e.g. iOS).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicBool, Ordering};

// Hosts that only supply surface events retain surface-based playback.
#[cfg(target_os = "android")]
static ANDROID_RESUMED: AtomicBool = AtomicBool::new(true);

/// Publish Activity pause/resume independently of the native window lifetime.
#[cfg(target_os = "android")]
pub fn set_android_resumed(resumed: bool) {
    ANDROID_RESUMED.store(resumed, Ordering::Release);
}

#[cfg(target_os = "android")]
pub(crate) fn android_resumed() -> bool {
    ANDROID_RESUMED.load(Ordering::Acquire)
}

type ClipboardReader = fn() -> Option<String>;
type FilePicker = fn(bool, bool);

static CLIPBOARD_READER: Mutex<Option<ClipboardReader>> = Mutex::new(None);
static FILE_PICKER: Mutex<Option<FilePicker>> = Mutex::new(None);
#[cfg(any(target_os = "ios", target_os = "android"))]
static MAP_CHOICE: Mutex<Option<std::sync::mpsc::Sender<PathBuf>>> = Mutex::new(None);

#[cfg(any(target_os = "ios", target_os = "android"))]
static WEBSITE_OPENER: Mutex<Option<fn() -> bool>> = Mutex::new(None);

/// Register the host's action for visiting the project website.
#[cfg(any(target_os = "ios", target_os = "android"))]
pub fn set_website_opener(opener: fn() -> bool) {
    if let Ok(mut slot) = WEBSITE_OPENER.lock() {
        *slot = Some(opener);
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn open_website() -> bool {
    let opener = WEBSITE_OPENER.lock().ok().and_then(|slot| *slot);
    opener.is_some_and(|open| open())
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn pick_map(folder: bool) -> Option<std::sync::mpsc::Receiver<PathBuf>> {
    let picker = FILE_PICKER.lock().ok().and_then(|slot| *slot)?;
    let (tx, rx) = std::sync::mpsc::channel();
    *MAP_CHOICE.lock().ok()? = Some(tx);
    picker(folder, false);
    Some(rx)
}

static PICKED_PATHS: Mutex<VecDeque<PathBuf>> = Mutex::new(VecDeque::new());

/// Input event pushed from a native host shell (e.g. iPadOS trackpad, mouse,
/// or hardware keyboard) when `winit` does not expose those events directly.
#[cfg(any(target_os = "ios", test))]
pub use tactum::{HostInputEvent, MouseButton, PointerKind};
#[cfg(target_os = "ios")]
pub use tactum::{ScrollPhase, ScrollUnit};

/// Device changes share the input FIFO so a cancelled press cannot be
/// interpreted as a release on the next device.
#[cfg(any(target_os = "ios", test))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HostEvent {
    Input(HostInputEvent),
    CancelPointer,
    CancelKeys,
    HardwareChanged(bool),
}

#[cfg(any(target_os = "ios", test))]
impl From<HostInputEvent> for HostEvent {
    fn from(event: HostInputEvent) -> Self {
        Self::Input(event)
    }
}

#[cfg(target_os = "ios")]
static HARDWARE_INPUT_PRESENT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Publish whether a hardware keyboard, trackpad, or mouse is currently attached.
/// Used on iOS/iPadOS so devices with physical input default to the classic
/// desktop HUD instead of the floating mobile touch overlay.
#[cfg(target_os = "ios")]
pub fn set_hardware_input_present(present: bool) {
    let changed =
        HARDWARE_INPUT_PRESENT.swap(present, std::sync::atomic::Ordering::AcqRel) != present;
    if changed {
        push_host_input(HostEvent::HardwareChanged(present));
    }
}

#[cfg(target_os = "ios")]
pub(crate) fn hardware_input_present() -> bool {
    HARDWARE_INPUT_PRESENT.load(std::sync::atomic::Ordering::Acquire)
}

#[cfg(any(target_os = "ios", test))]
static HOST_INPUTS: Mutex<VecDeque<HostEvent>> = Mutex::new(VecDeque::new());

#[cfg(target_os = "ios")]
static WAKE_LOOP: Mutex<Option<winit::event_loop::EventLoopProxy<()>>> = Mutex::new(None);

#[cfg(target_os = "ios")]
static CURSOR_VISIBILITY_HOOK: Mutex<Option<fn(bool)>> = Mutex::new(None);

#[cfg(target_os = "ios")]
static POINTER_LOCK_HOOK: Mutex<Option<fn(bool)>> = Mutex::new(None);

#[cfg(target_os = "ios")]
static APP_EXIT_HOOK: Mutex<Option<fn()>> = Mutex::new(None);

#[cfg(target_os = "ios")]
pub(crate) fn set_event_loop_proxy(proxy: winit::event_loop::EventLoopProxy<()>) {
    if let Ok(mut slot) = WAKE_LOOP.lock() {
        *slot = Some(proxy);
    }
}

#[cfg(target_os = "ios")]
fn wake_event_loop() {
    if let Ok(slot) = WAKE_LOOP.lock()
        && let Some(proxy) = slot.as_ref()
    {
        let _ = proxy.send_event(());
    }
}

#[cfg(not(target_os = "ios"))]
fn wake_event_loop() {}

/// Register a host callback notified when the in-game software cursor should
/// hide or show the system pointer (used on iPadOS).
#[cfg(target_os = "ios")]
pub fn set_cursor_visibility_hook(hook: fn(bool)) {
    if let Ok(mut slot) = CURSOR_VISIBILITY_HOOK.lock() {
        *slot = Some(hook);
    }
}

/// Notify the host shell whether the software cursor is currently hiding the
/// system pointer.
#[cfg(target_os = "ios")]
pub(crate) fn notify_cursor_hidden(hidden: bool) {
    if let Ok(slot) = CURSOR_VISIBILITY_HOOK.lock()
        && let Some(hook) = *slot
    {
        hook(hidden);
    }
}

/// Register a host callback notified when the battle view should request or
/// release OS pointer lock (used on iPadOS with `GCMouse` + `prefersPointerLocked`).
#[cfg(target_os = "ios")]
pub fn set_pointer_lock_hook(hook: fn(bool)) {
    if let Ok(mut slot) = POINTER_LOCK_HOOK.lock() {
        *slot = Some(hook);
    }
}

/// Notify the host shell whether pointer lock is currently requested.
#[cfg(target_os = "ios")]
pub(crate) fn notify_pointer_lock(locked: bool) {
    if let Ok(slot) = POINTER_LOCK_HOOK.lock()
        && let Some(hook) = *slot
    {
        hook(locked);
    }
}

/// Register a host callback invoked when the user chooses to exit the app on iOS
/// (`winit::event_loop::ActiveEventLoop::exit` is a no-op on iOS).
#[cfg(target_os = "ios")]
pub fn set_app_exit_hook(hook: fn()) {
    if let Ok(mut slot) = APP_EXIT_HOOK.lock() {
        *slot = Some(hook);
    }
}

/// Notify the iOS host shell to cleanly deactivate services and exit the process.
#[cfg(target_os = "ios")]
pub(crate) fn notify_app_exit() {
    if let Ok(slot) = APP_EXIT_HOOK.lock()
        && let Some(hook) = *slot
    {
        hook();
    }
}

/// Enqueue a native host input event and wake the event loop immediately.
#[cfg(any(target_os = "ios", test))]
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub fn push_host_input(event: impl Into<HostEvent>) {
    if let Ok(mut queue) = HOST_INPUTS.lock() {
        queue.push_back(event.into());
    }
    wake_event_loop();
}

/// Drain all host input events queued since the last poll.
#[cfg(any(target_os = "ios", test))]
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub(crate) fn take_host_inputs() -> Vec<HostEvent> {
    let Ok(mut queue) = HOST_INPUTS.lock() else {
        return Vec::new();
    };
    queue.drain(..).collect()
}

/// Register a host clipboard text reader (used when `arboard` is unavailable).
#[allow(dead_code)] // Consumed by platform shells (e.g. iOS UIPasteboard) via library entry.
pub fn set_clipboard_reader(reader: ClipboardReader) {
    if let Ok(mut slot) = CLIPBOARD_READER.lock() {
        *slot = Some(reader);
    }
}

/// Read text from the registered host clipboard reader, if any.
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) fn read_clipboard() -> Option<String> {
    let reader = CLIPBOARD_READER.lock().ok().and_then(|slot| *slot)?;
    reader()
}

/// Register a host file/folder picker trigger `(folder, zip_only)`.
#[allow(dead_code)] // Consumed by platform shells (e.g. iOS UIDocumentPicker) via library entry.
pub fn set_file_picker(picker: FilePicker) {
    if let Ok(mut slot) = FILE_PICKER.lock() {
        *slot = Some(picker);
    }
}

/// Trigger the host file/folder picker if one is registered.
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) fn open_file_picker(folder: bool, zip_only: bool) -> bool {
    let Some(picker) = FILE_PICKER.lock().ok().and_then(|slot| *slot) else {
        return false;
    };
    #[cfg(any(target_os = "ios", target_os = "android"))]
    if let Ok(mut destination) = MAP_CHOICE.lock() {
        destination.take();
    }
    picker(folder, zip_only);
    true
}

/// Enqueue a path delivered asynchronously by the host file/folder picker.
#[allow(dead_code)] // Consumed by platform shells (e.g. iOS UIDocumentPicker) via library entry.
pub fn push_picked_path(path: PathBuf) {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    if let Ok(mut destination) = MAP_CHOICE.lock()
        && let Some(tx) = destination.take()
    {
        // A closed map dialog drops the receiver. Do not forward late results
        // to a different import flow.
        let _ = tx.send(path);
        wake_event_loop();
        return;
    }
    if let Ok(mut queue) = PICKED_PATHS.lock() {
        queue.push_back(path);
    }
    wake_event_loop();
}

/// Leave later results queued while the client processes an earlier selection.
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) fn next_picked_path() -> Option<PathBuf> {
    PICKED_PATHS.lock().ok()?.pop_front()
}

// Insets can arrive from another thread. Publish the complete layout together.
#[cfg(any(target_os = "ios", target_os = "android"))]
static TOUCH_INSETS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Visible control margins in logical canvas pixels, in left/top/right/bottom order.
#[cfg(any(target_os = "ios", target_os = "android"))]
pub fn set_touch_insets(insets: [i32; 4]) {
    let bytes = insets.map(|edge| edge.clamp(0, 240) as u8);
    TOUCH_INSETS.store(
        u32::from_le_bytes(bytes),
        std::sync::atomic::Ordering::Relaxed,
    );
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn touch_insets() -> [i32; 4] {
    TOUCH_INSETS
        .load(std::sync::atomic::Ordering::Relaxed)
        .to_le_bytes()
        .map(i32::from)
}
