//! Wayland is the default Linux window system; never silently use XWayland.

use std::{env, ffi::OsStr};
use winit::event_loop::EventLoopBuilder;
use winit::platform::{wayland::EventLoopBuilderExtWayland, x11::EventLoopBuilderExtX11};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Backend {
    Wayland,
    X11,
}

impl Backend {
    pub(super) fn from_env() -> Result<Self, String> {
        let set = |name| env::var_os(name).is_some_and(|value| !value.is_empty());
        Self::select(
            env::var_os("RERA21_WINDOW_BACKEND").as_deref(),
            set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET"),
            set("DISPLAY"),
        )
    }

    fn select(requested: Option<&OsStr>, wayland: bool, x11: bool) -> Result<Self, String> {
        match requested.unwrap_or_else(|| OsStr::new("wayland")).to_str() {
            Some("wayland") if wayland => Ok(Self::Wayland),
            Some("wayland") => Err(
                "no Wayland session (WAYLAND_DISPLAY and WAYLAND_SOCKET are unset); \
                 for X11/XWayland, set RERA21_WINDOW_BACKEND=x11 and DISPLAY"
                    .into(),
            ),
            Some("x11") if x11 => Ok(Self::X11),
            Some("x11") => Err("RERA21_WINDOW_BACKEND=x11 requires DISPLAY".into()),
            _ => Err("RERA21_WINDOW_BACKEND must be wayland or x11".into()),
        }
    }

    pub(super) fn configure(self, builder: &mut EventLoopBuilder<()>) {
        match self {
            Self::Wayland => builder.with_wayland(),
            Self::X11 => builder.with_x11(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{Backend, OsStr};

    #[test]
    fn prefers_wayland_even_with_display_set() {
        assert_eq!(Backend::select(None, true, true), Ok(Backend::Wayland));
        assert_eq!(Backend::select(None, true, false), Ok(Backend::Wayland));
    }

    #[test]
    fn display_alone_does_not_enable_x11() {
        assert!(Backend::select(None, false, true).is_err());
        assert!(Backend::select(Some(OsStr::new("wayland")), false, true).is_err());
    }

    #[test]
    fn x11_requires_an_explicit_request_and_display() {
        let x11 = Some(OsStr::new("x11"));
        assert_eq!(Backend::select(x11, true, true), Ok(Backend::X11));
        assert_eq!(Backend::select(x11, false, true), Ok(Backend::X11));
        assert!(Backend::select(x11, true, false).is_err());
        assert!(Backend::select(Some(OsStr::new("typo")), true, true).is_err());
    }
}
