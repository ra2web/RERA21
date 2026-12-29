//! Surface trails stay at the water position sampled on the movement step.
use super::{Art, Canvas, Clip, Library, Rc, View, paint_frame};
use rera21_match::battle::WakeSample;
use std::borrow::Cow;

#[derive(Default)]
pub(super) struct Wakes {
    clip: Option<Option<Rc<Clip>>>,
    splashes: Option<Vec<Option<Rc<Clip>>>>,
    live: Vec<WakeSample>,
}

impl Wakes {
    fn lookup(&self, sample: &WakeSample) -> Option<&Rc<Clip>> {
        match sample.splash {
            Some(i) => self.splashes.as_ref()?.get(i as usize)?.as_ref(),
            None => self.clip.as_ref()?.as_ref(),
        }
    }

    pub(super) fn expire(&mut self, now: u32) {
        let mut live = std::mem::take(&mut self.live);
        live.retain(|w| {
            self.lookup(w)
                .is_some_and(|clip| clip.index(now.saturating_sub(w.tick), false).is_some())
        });
        self.live = live;
    }
}

fn project([x, y, z]: [i32; 3]) -> (i32, i32) {
    let (x, y, z) = (i64::from(x), i64::from(y), i64::from(z));
    (
        ((x - y) * 30).div_euclid(256) as i32,
        (((x + y) * 104 - z * 256) * 15).div_euclid(256 * 104) as i32,
    )
}

impl Art {
    pub(crate) fn note_wake(&mut self, lib: &Library, sample: WakeSample) {
        if sample.splash.is_some() && self.effects.wakes.splashes.is_none() {
            let list = self
                .rules
                .get("CombatDamage", "SplashList")
                .unwrap_or_default()
                .to_owned();
            let clips = list
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|name| self.clip(lib, name))
                .collect();
            self.effects.wakes.splashes = Some(clips);
        }
        if sample.splash.is_none() && self.effects.wakes.clip.is_none() {
            let name = self
                .effect_animation(lib.profile(), "Wake")
                .map(str::to_owned);
            let clip = name.and_then(|name| self.clip(lib, &name));
            self.effects.wakes.clip = Some(clip);
        }
        let w = &mut self.effects.wakes;
        if w.lookup(&sample).is_some() {
            w.live.push(sample);
        }
    }

    pub(crate) fn paint_wakes(
        &mut self,
        c: &mut Canvas,
        view: &View<'_>,
        walls: &crate::canvas::depth::Walls,
    ) {
        let fx = &mut self.effects;
        for sample in &fx.wakes.live {
            let Some(clip) = fx.wakes.lookup(sample) else {
                continue;
            };
            let Some(age) = view.tick.checked_sub(sample.tick) else {
                continue;
            };
            let Some(frame) = clip.index(age, false) else {
                continue;
            };
            let at = view.on_canvas(project(sample.position));
            let [wx, wy, z] = sample.position;
            let cx = wx.saturating_add(128).div_euclid(256);
            let cy = wy.saturating_add(128).div_euclid(256);
            let gain = clip.gain(view, view.ground(cx, cy));
            let lift = crate::motion::height_pixels(z.into());
            paint_frame(
                &mut fx.drawn,
                clip,
                sample.from,
                frame,
                at,
                c.field_size(),
                |image, left, top| {
                    let mut shown = Cow::Borrowed(image);
                    // The wake lies on the water. A splash rises from it.
                    if sample.splash.is_none() {
                        walls.clip_flat(&mut shown, (left, top), lift);
                    } else {
                        walls.clip_from(&mut shown, (left, top), at.1, || lift);
                    }
                    c.blit_animation(&shown, left, top, gain);
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a local game data directory in RERA21_ASSETS"]
    fn mounted_water_trail_resolves_the_general_rule_and_stops_after_one_sequence() {
        let root = std::path::PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
        let lib = Library::open(&[root], "yuri").unwrap();
        let rules = crate::art::load_ini_chain(&lib, lib.rules_ini_names());
        let mut art = Art::new(&lib, "yuri", "urban", rules);
        let sample = WakeSample {
            splash: None,
            tick: 17,
            from: 1,
            position: [0, 0, 0],
        };
        art.note_wake(&lib, sample);
        let wake = &mut art.effects.wakes;
        let clip = wake.clip.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(clip.frames.len(), 15);
        assert_eq!(clip.index(6, false), Some(0));
        assert_eq!(clip.index(7, false), Some(1));
        assert_eq!(clip.index(104, false), Some(14));
        assert_eq!(clip.index(105, false), None);
        assert_eq!(clip.opacity, None);
        assert!(clip.decode(14).is_some());
        wake.expire(121);
        assert_eq!(wake.live, [sample]);
        wake.expire(122);
        assert!(wake.live.is_empty());
    }

    #[test]
    fn projected_origin_is_on_water_even_under_a_span() {
        assert_eq!(project([108 * 256, 52 * 256, 208]), (1680, 2370));
        assert_eq!(project([-1, 0, 0]), (-1, -1));
        assert_eq!(super::super::steps_per_frame(120), 7);
    }
}
