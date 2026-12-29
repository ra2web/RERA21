//! Battle messages are triggered by simulation events, then typed by the UI clock.
use super::{Canvas, Hud};
use crate::art::{Art, SeatPalette};
use crate::menu::font;
use rera21_match::mission::MissionStatus;
const ROWS: usize = 6;
const SIZE: u32 = 16;

use rera21_match::battle::PowerPhase;
use std::time::{Duration, Instant};

const CHARACTER_MS: u32 = 16;
const LIFETIME: Duration = Duration::from_millis(150 * CHARACTER_MS as u64);
// Planning uses a fixed count of UI clock units, independent of mission text.
const PLAN_LIFETIME: Duration = Duration::from_millis(480 * CHARACTER_MS as u64);
const HIGHLIGHT: usize = font::TYPING_TAIL;

/// Rules express a fraction of a minute, truncated to whole game units
/// before conversion to the independent message clock.
pub(super) fn message_delay(raw: Option<&str>) -> Duration {
    let minutes = raw
        .map(str::trim)
        .and_then(|value| match value.strip_suffix('%') {
            Some(percent) => percent.trim().parse::<f64>().ok().map(|n| n / 100.0),
            None => value.parse().ok(),
        })
        .filter(|n| n.is_finite())
        .unwrap_or(0.6);
    Duration::from_millis(u64::from((minutes * 900.0) as u32) * u64::from(CHARACTER_MS))
}

pub(super) enum Reveal {
    Typed,
    Immediate,
}

pub(super) struct Notice {
    text: String,
    width: i32,
    height: i32,
    color: [u8; 3],
    glyphs: usize,
    expires: Instant,
    advanced_at: Option<Instant>,
    cursor: usize,
}

impl Notice {
    fn new(text: String, color: [u8; 3], expires: Instant) -> Self {
        Self {
            width: 0,
            height: 0,
            color,
            glyphs: text.chars().count(),
            text,
            expires,
            advanced_at: None,
            cursor: 0,
        }
    }

    /// First paint shows one glyph. A slow display can reveal several more
    /// at once, but it must not replay the intervening sound effects.
    fn advance(&mut self, now: Instant) -> bool {
        let previous = self.cursor;
        let end = self.glyphs + HIGHLIGHT;
        if previous >= end {
            return false;
        }
        let n = self.advanced_at.map_or(1, |last| {
            (now.saturating_duration_since(last).as_millis() / u128::from(CHARACTER_MS)) as usize
        });
        if n != 0 {
            self.cursor = end.min(previous.saturating_add(n));
            self.advanced_at = Some(now);
        }
        // Each paint within the text requests a cue. The mixer owns
        // interruption and voice limits. The fading tail is silent.
        self.cursor <= self.glyphs
    }

    fn ink(&self, index: usize) -> Option<[u8; 4]> {
        let age = self.cursor.checked_sub(index + 1)?;
        Some(font::typing_ink(self.color, age))
    }
}

impl Hud {
    // Quantize timestamps, not individual frame durations. With a 16 ms
    // cadence a sub-millisecond scheduling jitter must not cost a glyph.
    fn notice_now(&mut self) -> Instant {
        let now = self.ui_now();
        let epoch = *self.notice_epoch.get_or_insert(now);
        epoch + Duration::from_millis(now.saturating_duration_since(epoch).as_millis() as u64)
    }

    pub(crate) fn power_notice(&mut self, phase: PowerPhase, art: &Art) {
        let (key, fallback) = match phase {
            PowerPhase::StormApproaching => (
                "txt_lightning_storm_approaching",
                "Lightning storm approaching.",
            ),
            PowerPhase::StormStart => ("txt_lightning_storm", "Lightning storm."),
            _ => return,
        };
        let now = self.notice_now();
        let line = self.panel_text(key, fallback);
        let notice = Notice::new(line.to_owned(), art.message_color(), now + LIFETIME);
        self.notices.push(notice);
    }

    pub(crate) fn plan_notice(&mut self, at: Instant, key: &str, fallback: &str, ink: [u8; 3]) {
        let assets = self.assets.as_ref();
        let text = assets
            .and_then(|a| a.csf.get(key))
            .filter(|s| !s.trim().is_empty())
            .map_or(fallback, String::as_str);
        Self::push_text(
            &mut self.notices,
            assets,
            self.viewport.sidebar_x,
            text,
            ink,
            at + PLAN_LIFETIME,
            Reveal::Immediate,
        );
    }

    /// Snapshot revisions count posted messages, including repeats of the
    /// same label. A render can span several simulation steps.
    pub(crate) fn post_mission_texts(&mut self, mission: Option<&MissionStatus>) {
        let Some(m) = mission else {
            self.mission_revision = None;
            return;
        };
        let visible = m.draw_revision;
        if self.mission_revision == Some(visible) {
            return;
        }
        let old = self.mission_revision.replace(visible).unwrap_or(0);
        let pending = visible.checked_sub(old).unwrap_or(visible) as usize;
        let current = m.revision.saturating_sub(visible) as usize;
        let end = m.texts.len().saturating_sub(current);
        if end == 0 || pending == 0 {
            return;
        }
        let now = self.notice_now();
        let rules = self.rules_ini();
        let delay = self
            .assets
            .as_ref()
            .map_or_else(|| message_delay(None), |a| a.message_delay);
        let ink = rules.map_or([255; 3], |r| SeatPalette::message_ink(r, self.side));
        for key in &m.texts[end.saturating_sub(pending)..end] {
            let text = self
                .assets
                .as_ref()
                .and_then(|a| a.csf.get(&key.to_ascii_lowercase()))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(key);
            Self::push_text(
                &mut self.notices,
                self.assets.as_ref(),
                self.viewport.sidebar_x,
                text,
                ink,
                now + delay,
                Reveal::Typed,
            );
        }
    }

    pub(super) fn push_text(
        notices: &mut Vec<Notice>,
        assets: Option<&super::HudAssets>,
        field_width: i32,
        text: &str,
        ink: [u8; 3],
        expires: Instant,
        reveal: Reveal,
    ) {
        let face = assets.and_then(|a| a.game_font.as_ref()).filter(|f| {
            text.chars().all(|ch| {
                ch == '\n' || ch == '\r' || f.width(ch.encode_utf8(&mut [0; 4])).is_some()
            })
        });
        let lines = font::wrap_plain(text, field_width - 14, |ch| {
            let mut buf = [0; 4];
            let s = ch.encode_utf8(&mut buf);
            face.and_then(|f| f.width(s))
                .unwrap_or_else(|| font::line_width(s, SIZE))
        });
        for (row, line) in lines.into_iter().enumerate() {
            let mut n = Notice::new(line, ink, expires);
            // Only the first row of a typed message requests typing cues.
            if row != 0 || matches!(reveal, Reveal::Immediate) {
                n.cursor = n.glyphs + HIGHLIGHT;
            }
            n.width = face
                .and_then(|f| f.width(&n.text))
                .unwrap_or_else(|| font::line_width(&n.text, SIZE));
            n.height = face.map_or(19, |f| f.height() + 1);
            if matches!(reveal, Reveal::Immediate) {
                // Planning messages reserve a wider right margin and a
                // second row of padding below the face.
                n.width += 3;
                n.height += 1;
            }
            notices.push(n);
        }
        notices.drain(..notices.len().saturating_sub(ROWS));
    }

    /// Number of active typing rows requesting a cue on this paint.
    pub(crate) fn advance_notices(&mut self) -> usize {
        if self.notices.is_empty() || self.menu {
            return 0;
        }
        let now = self.notice_now();
        let mut requests = 0;
        self.notices.retain_mut(|n| {
            if now > n.expires {
                return false;
            }
            requests += usize::from(n.advance(now));
            true
        });
        requests
    }

    pub(crate) fn draw_notices(&self, canvas: &mut Canvas) {
        if self.notices.is_empty() || self.menu {
            return;
        }
        let face = self.assets.as_ref().and_then(|a| a.game_font.as_ref());
        let mut y = 0;
        for notice in &self.notices {
            if notice.height > 0 {
                canvas.rect(2, y, notice.width + 2, notice.height, [0, 0, 0, 255]);
            }
            if let Some(face) = face.filter(|f| {
                f.width(&notice.text)
                    .is_some_and(|w| w <= self.viewport.sidebar_x - 3)
            }) {
                face.colored_line(canvas, &notice.text, 3, y, |i| notice.ink(i));
                y += notice.height.max(face.height() + 1);
            } else {
                let size = if notice.height > 0 { SIZE } else { 15 };
                font::typed_line(
                    canvas,
                    &notice.text,
                    3,
                    y,
                    self.viewport.sidebar_x - 3,
                    size,
                    notice.cursor,
                    notice.color,
                );
                y += if notice.height > 0 { notice.height } else { 16 };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_paints_do_not_retype_and_the_trailing_highlight_settles_silently() {
        let t = Instant::now();
        let mut n = Notice::new("ABC".into(), [10, 195, 93], t + LIFETIME);
        assert!(n.advance(t));
        assert_eq!(n.ink(0), Some([247, 253, 249, 255]));
        assert_eq!(n.ink(1), None);
        assert!(n.advance(t + Duration::from_millis(15)));
        assert_eq!(n.cursor, 1);
        assert!(n.advance(t + Duration::from_millis(32)));
        assert_eq!(n.cursor, 3);
        assert!(!n.advance(t + Duration::from_millis(160)));
        assert_eq!(n.ink(2), Some([10, 195, 93, 255]));
        assert!(!n.advance(t + Duration::from_secs(1)));
    }

    #[test]
    fn planning_text_is_immediate_masked_and_uses_the_viewers_ink() {
        let t = Instant::now();
        let mut hud = Hud::default();
        hud.set_capture_time(t);
        let ink = [233, 19, 27];
        hud.plan_notice(t, "route", "Set route", ink);
        assert_eq!(hud.advance_notices(), 0);
        assert_eq!(hud.notices.len(), 1);
        let line = &hud.notices[0];
        assert_eq!(line.ink(line.glyphs - 1), Some([233, 19, 27, 255]));
        assert_eq!(line.expires, t + Duration::from_millis(7680));
        let mut canvas = Canvas::new();
        canvas.clear([255; 4]);
        hud.draw_notices(&mut canvas);
        let pixel = |x: i32, y: i32| {
            let i = 4 * (y as usize * canvas.w + x as usize);
            &canvas.pixels[i..i + 4]
        };
        assert_eq!(pixel(1, 0), [255; 4]);
        assert_eq!(pixel(2, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(3 + line.width, line.height - 1), [0, 0, 0, 255]);
        assert_eq!(pixel(4 + line.width, 0), [255; 4]);
        hud.set_capture_time(t + Duration::from_millis(7680));
        assert_eq!(hud.advance_notices(), 0);
        assert_eq!(hud.notices.len(), 1);
        hud.set_capture_time(t + Duration::from_millis(7681));
        assert_eq!(hud.advance_notices(), 0);
        assert!(hud.notices.is_empty());
    }

    #[test]
    fn late_presentation_does_not_type_a_character_in_the_tail() {
        let t = Instant::now();
        let mut n = Notice::new("ABC".into(), [10, 195, 93], t + LIFETIME);
        assert!(n.advance(t));
        assert!(!n.advance(t + Duration::from_millis(64)));
        assert_eq!(n.cursor, 5);
    }

    #[test]
    fn expiry_uses_the_presentation_clock_even_if_the_world_has_not_advanced() {
        let t = Instant::now();
        let mut hud = Hud::default();
        hud.notices
            .push(Notice::new("ABC".into(), [0, 0, 0], t + LIFETIME));
        hud.set_capture_time(t + LIFETIME);
        assert_eq!(hud.advance_notices(), 1);
        assert_eq!(hud.notices.len(), 1);
        hud.set_capture_time(t + LIFETIME + Duration::from_millis(1));
        assert_eq!(hud.advance_notices(), 0);
        assert!(hud.notices.is_empty());
    }

    #[test]
    fn percent_and_fraction_share_the_same_message_clock() {
        for raw in [Some("10%"), Some(" .1 "), Some("10 %")] {
            assert_eq!(message_delay(raw), Duration::from_millis(1440));
        }
        assert_eq!(message_delay(Some(".101")), Duration::from_millis(1440));
        assert_eq!(message_delay(Some("0%")), Duration::ZERO);
        for raw in [None, Some("nan"), Some("invalid")] {
            assert_eq!(message_delay(raw), Duration::from_millis(8640));
        }
    }

    #[test]
    fn whole_millisecond_samples_handle_jitter_and_count_each_active_row() {
        let t = Instant::now();
        let mut hud = Hud::default();
        for _ in 0..2 {
            hud.notices
                .push(Notice::new("ABC".into(), [0; 3], t + LIFETIME));
        }
        for (micros, cursor, cues) in [(0, 1, 2), (16_900, 2, 2), (32_100, 3, 2), (48_000, 4, 0)] {
            hud.set_capture_time(t + Duration::from_micros(micros));
            assert_eq!(hud.advance_notices(), cues);
            assert!(hud.notices.iter().all(|n| n.cursor == cursor));
        }
    }
}
