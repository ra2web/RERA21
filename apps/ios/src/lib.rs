//! C ABI bridge for the iOS application shell.
//!
//! `winit` calls `UIApplicationMain` inside `EventLoop::run_app`, so the Swift
//! entry point configures sandbox directories, CJK fonts, and `AVAudioSession`
//! first and then invokes [`rera21_ios_main`] before any `UIApplication` exists.

#[cfg(target_os = "ios")]
mod ios_bridge {
    use core::ffi::{c_char, c_void};
    use rera21_engine_core::{FontMetrics, PlatformFont, RasterGlyph};
    use std::ffi::CStr;
    use std::path::PathBuf;
    use std::sync::Arc;

    unsafe extern "C" {
        fn rera21_ios_attach_view(ui_view: *mut c_void);
        fn rera21_ios_font_metrics(
            bold: bool,
            ppem: f32,
            out_ascent: *mut f32,
            out_descent: *mut f32,
        );
        fn rera21_ios_font_has_glyph(bold: bool, codepoint: u32) -> bool;
        fn rera21_ios_font_advance(
            bold: bool,
            codepoint: u32,
            size: f32,
            out_advance: *mut f32,
        ) -> bool;
        fn rera21_ios_font_rasterize(
            bold: bool,
            codepoint: u32,
            ppem: u32,
            out_left: *mut i32,
            out_top: *mut i32,
            out_width: *mut u32,
            out_height: *mut u32,
            out_buf: *mut u8,
            buf_cap: u32,
        ) -> i32;
        fn rera21_ios_paste_text(out_buf: *mut u8, buf_cap: u32) -> i32;
        fn rera21_ios_pick_path(folder: bool, zip_only: bool);
        fn rera21_ios_open_website() -> bool;
        fn rera21_ios_set_cursor_hidden(hidden: bool);
        fn rera21_ios_set_pointer_lock(locked: bool);
        fn rera21_ios_exit_app();
    }

    struct CoreTextPlatformFont;

    impl PlatformFont for CoreTextPlatformFont {
        fn metrics(&self, bold: bool, ppem: f32) -> FontMetrics {
            let mut ascent = ppem * 0.8;
            let mut descent = ppem * 0.2;
            unsafe {
                rera21_ios_font_metrics(bold, ppem, &mut ascent, &mut descent);
            }
            FontMetrics { ascent, descent }
        }

        fn has_glyph(&self, bold: bool, ch: char) -> bool {
            unsafe { rera21_ios_font_has_glyph(bold, ch as u32) }
        }

        fn advance(&self, bold: bool, ch: char, size: f32) -> Option<f32> {
            let mut adv = 0.0f32;
            let ok = unsafe { rera21_ios_font_advance(bold, ch as u32, size, &mut adv) };
            ok.then_some(adv)
        }

        fn rasterize(&self, bold: bool, ch: char, ppem: u32) -> Option<RasterGlyph> {
            let mut left = 0i32;
            let mut top = 0i32;
            let mut width = 0u32;
            let mut height = 0u32;
            let needed = unsafe {
                rera21_ios_font_rasterize(
                    bold,
                    ch as u32,
                    ppem,
                    &mut left,
                    &mut top,
                    &mut width,
                    &mut height,
                    core::ptr::null_mut(),
                    0,
                )
            };
            if needed < 0 {
                return None;
            }
            if needed == 0 {
                return Some(RasterGlyph {
                    mask: Vec::new(),
                    left: 0,
                    top: 0,
                    width: 0,
                    height: 0,
                });
            }
            let len = needed as usize;
            let mut mask = vec![0u8; len];
            let written = unsafe {
                rera21_ios_font_rasterize(
                    bold,
                    ch as u32,
                    ppem,
                    &mut left,
                    &mut top,
                    &mut width,
                    &mut height,
                    mask.as_mut_ptr(),
                    len as u32,
                )
            };
            if written != needed {
                return None;
            }
            Some(RasterGlyph {
                mask,
                left,
                top,
                width,
                height,
            })
        }
    }

    fn read_clipboard() -> Option<String> {
        let needed = unsafe { rera21_ios_paste_text(core::ptr::null_mut(), 0) };
        if needed <= 0 {
            return None;
        }
        let len = (needed as usize).min(64 * 1024);
        let mut buf = vec![0u8; len];
        let written = unsafe { rera21_ios_paste_text(buf.as_mut_ptr(), len as u32) };
        if written <= 0 {
            return None;
        }
        buf.truncate((written as usize).min(len));
        String::from_utf8(buf).ok()
    }

    fn trigger_file_picker(folder: bool, zip_only: bool) {
        unsafe {
            rera21_ios_pick_path(folder, zip_only);
        }
    }

    fn open_website() -> bool {
        unsafe { rera21_ios_open_website() }
    }

    fn attach_winit_view(view_ptr: usize) {
        unsafe {
            rera21_ios_attach_view(view_ptr as *mut c_void);
        }
    }

    fn set_cursor_hidden(hidden: bool) {
        unsafe {
            rera21_ios_set_cursor_hidden(hidden);
        }
    }

    fn set_pointer_lock(locked: bool) {
        unsafe {
            rera21_ios_set_pointer_lock(locked);
        }
    }

    fn exit_app() {
        unsafe {
            rera21_ios_exit_app();
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_cursor_moved(x: f64, y: f64) {
        rera21_engine_core::push_host_input(rera21_engine_core::HostInputEvent::CursorMoved {
            x,
            y,
            kind: rera21_engine_core::PointerKind::Unknown,
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_cursor_left() {
        rera21_engine_core::push_host_input(rera21_engine_core::HostInputEvent::CursorLeft);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_cancel_pointer() {
        rera21_engine_core::push_host_input(rera21_engine_core::HostEvent::CancelPointer);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_cancel_keys() {
        rera21_engine_core::push_host_input(rera21_engine_core::HostEvent::CancelKeys);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_pointer_delta(dx: f64, dy: f64) {
        rera21_engine_core::push_host_input(rera21_engine_core::HostInputEvent::PointerDelta {
            dx,
            dy,
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_pointer_lock_changed(locked: bool) {
        rera21_engine_core::push_host_input(
            rera21_engine_core::HostInputEvent::PointerLockChanged { locked },
        );
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_mouse_button(button: u8, pressed: bool) {
        rera21_engine_core::push_host_input(rera21_engine_core::HostInputEvent::MouseButton {
            button: rera21_engine_core::MouseButton::from_index(button),
            pressed,
            kind: rera21_engine_core::PointerKind::Unknown,
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_scroll(dx: f64, dy: f64, continuous: bool) {
        rera21_engine_core::push_host_input(rera21_engine_core::HostInputEvent::Scroll {
            dx,
            dy,
            unit: if continuous {
                rera21_engine_core::ScrollUnit::ContinuousPixels
            } else {
                rera21_engine_core::ScrollUnit::DiscreteLines
            },
            phase: rera21_engine_core::ScrollPhase::Changed,
            kind: if continuous {
                rera21_engine_core::PointerKind::Trackpad
            } else {
                rera21_engine_core::PointerKind::Mouse
            },
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_pinch_zoom(ratio: f64, x: f64, y: f64) {
        rera21_engine_core::push_host_input(rera21_engine_core::HostInputEvent::PinchZoom {
            ratio,
            x,
            y,
            kind: rera21_engine_core::PointerKind::Trackpad,
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_modifiers(flags: u8) {
        rera21_engine_core::push_host_input(rera21_engine_core::HostInputEvent::Modifiers {
            flags,
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_key(hid_usage: u32, pressed: bool) {
        rera21_engine_core::push_host_input(rera21_engine_core::HostInputEvent::Key {
            hid_usage,
            pressed,
            repeat: false,
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_update_touch_insets(left: i32, top: i32, right: i32, bottom: i32) {
        rera21_engine_core::set_touch_insets([left, top, right, bottom]);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_set_hardware_input_present(present: bool) {
        rera21_engine_core::set_hardware_input_present(present);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_deliver_picked_path(path: *const c_char) {
        if path.is_null() {
            return;
        }
        let cstr = unsafe { CStr::from_ptr(path) };
        if let Ok(text) = cstr.to_str()
            && !text.is_empty()
        {
            rera21_engine_core::push_picked_path(PathBuf::from(text));
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rera21_ios_main() {
        rera21_engine_core::set_platform_font(Arc::new(CoreTextPlatformFont));
        rera21_engine_core::set_clipboard_reader(read_clipboard);
        rera21_engine_core::set_file_picker(trigger_file_picker);
        rera21_engine_core::set_website_opener(open_website);
        rera21_engine_core::set_cursor_visibility_hook(set_cursor_hidden);
        rera21_engine_core::set_pointer_lock_hook(set_pointer_lock);
        rera21_engine_core::set_app_exit_hook(exit_app);
        if let Err(err) = rera21_engine_core::run_native_with_window_hook(attach_winit_view) {
            eprintln!("rera21_ios_main failed: {err}");
        }
    }
}
