//! Tactical video uses the local video cadence. It never advances the battle.
use super::{Canvas, Duration, Hud, Ini, Instant, Library};
use crate::menu::MovieClip;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Queue {
    slots: VecDeque<usize>,
    active: Option<(Instant, MovieClip)>,
}

impl Queue {
    pub(super) fn push(&mut self, slot: usize) {
        self.slots.push_back(slot);
    }
}

fn asset_name(art: &Ini, slot: usize) -> Option<String> {
    // Script parameters index the ordered values, independent of the INI keys.
    let name = art.section("Movies")?.get(slot)?.1.trim();
    if name.is_empty() || name.contains(['/', '\\', '\0']) {
        return None;
    }
    Some(if name.to_ascii_lowercase().ends_with(".bik") {
        name.to_owned()
    } else {
        format!("{name}.bik")
    })
}

impl Hud {
    pub(super) fn draw_transmission(
        &mut self,
        c: &mut Canvas,
        lib: &Library,
        rect: (i32, i32, i32, i32),
        now: Instant,
    ) -> bool {
        if self.transmission.active.is_none() && self.transmission.slots.is_empty() {
            return false;
        }
        let Some(assets) = self.assets.as_ref() else {
            return false;
        };
        let (start, mut clip) = match self.transmission.active.take() {
            Some(current) => current,
            None => loop {
                let Some(slot) = self.transmission.slots.pop_front() else {
                    return false;
                };
                let Some(name) = asset_name(&assets.art_ini, slot) else {
                    continue;
                };
                if let Ok(movie) = MovieClip::open(lib, &name) {
                    break (now, movie);
                }
            },
        };
        let elapsed = now.saturating_duration_since(start).as_millis();
        let running = clip.draw_radar(c, elapsed, rect, |line, duration| {
            let color = self
                .rules_ini()
                .and_then(|rules| rules.section("Colors"))
                .and_then(|entries| entries.first())
                .and_then(|(_, hsv)| crate::art::message_rgb(hsv))
                .unwrap_or([255; 3]);
            Self::push_text(
                &mut self.notices,
                self.assets.as_ref(),
                self.viewport.sidebar_x,
                line,
                color,
                now + Duration::from_millis(u64::from(duration) * 16),
                super::notices::Reveal::Typed,
            );
        });
        if running {
            self.transmission.active = Some((start, clip));
        }
        running
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn movie_number_uses_entry_order_without_path_access() {
        let art = Ini::parse(b"[Movies]\n9=one\n13=two.BIK\n18=../parent\n").unwrap();
        assert_eq!(asset_name(&art, 0).as_deref(), Some("one.bik"));
        assert_eq!(asset_name(&art, 1).as_deref(), Some("two.BIK"));
        assert!(asset_name(&art, 2).is_none());
        assert!(asset_name(&art, usize::MAX).is_none());
    }
}
