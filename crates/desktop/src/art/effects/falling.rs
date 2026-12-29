//! The impact, airborne sequence and landing share a single simulation clock.
use super::{Art, Canvas, Clip, CombatVisual, Drawn, Library, Rc, Terrain, View, paint_frame};
use crate::art::flight::{infantry_contact_shadow, shadow_index};
use crate::art::{
    KIND_INFANTRY, Seq, TypeKind, clamp_seq, parse_seq, resolve_art_section, resolve_rules_image,
    sequence_frame,
};
use crate::motion::infantry_projection;
use crate::scene::flying_infantry_facing;
use rera21_match::battle::InfantryFall;

pub(super) struct Loss {
    tick: u32,
    target: u32,
    cell: (i32, i32, u8),
    flight: InfantryFall,
    clip: Rc<Clip>,
    initial: Option<usize>,
    shadow: bool,
    strips: [Seq; 3],
}

fn body_frame(
    [start, falling, finish]: [Seq; 3],
    facing: u8,
    age: u32,
    touchdown: u32,
) -> Option<usize> {
    // Touchdown interrupts the start sequence even on a short fall.
    let (strip, index) = if age >= touchdown {
        (finish, ((age - touchdown) / 3) as usize)
    } else {
        let elapsed = age.checked_sub(1)? as usize;
        if elapsed / 3 < start.frames {
            (start, elapsed / 3)
        } else {
            (
                falling,
                (elapsed - start.frames * 3) % falling.frames.max(1),
            )
        }
    };
    (index < strip.frames).then(|| {
        sequence_frame(
            strip.start,
            strip.frames,
            strip.facing_mult,
            facing,
            index,
            0,
        )
    })
}

pub(super) fn footpoint(
    land: &Terrain,
    (x, y, deck): (i32, i32, u8),
    (dx, dy): (i32, i32),
    height: u32,
) -> (i32, i32) {
    infantry_projection(
        land,
        (x, y),
        f64::from(deck),
        (f64::from(dx), f64::from(dy)),
        height,
    )
    .0
}

impl Loss {
    fn sample(
        &mut self,
        land: &Terrain,
        cam: (i32, i32),
        age: u32,
        height: u32,
    ) -> (i32, i32, u16) {
        let (dx, dy, yaw) = self.flight.advance_to(age);
        let (x, y) = footpoint(land, self.cell, (dx, dy), height);
        (556 + x - cam.0, 480 + y - cam.1, yaw)
    }

    pub(super) fn paint(
        &mut self,
        canvas: &mut Canvas,
        drawn: &mut Option<Vec<Drawn>>,
        view: &View<'_>,
    ) -> bool {
        let Some(age) = view.tick.checked_sub(self.tick) else {
            return true;
        };
        let landing = self.flight.touchdown();
        if age >= landing && ((age - landing) / 3) as usize >= self.strips[2].frames {
            return false;
        }
        let (x, y, yaw) = self.sample(view.land, view.cam, age, self.flight.height_at(age));
        let frame = if age == 0 {
            self.initial
        } else {
            body_frame(self.strips, flying_infantry_facing(yaw), age, landing)
        };
        let Some(frame) = frame else {
            return age < landing;
        };
        paint_frame(
            drawn,
            &self.clip,
            self.target,
            frame,
            (x, y),
            canvas.field_size(),
            |image, left, top| {
                let (cx, cy, deck) = self.cell;
                let cell = (cx, cy, view.land.z_at(cx, cy).saturating_add(deck));
                canvas.blit_gain(image, left, top, view.light.falling_infantry(cell));
            },
        );
        true
    }
}

impl Art {
    /// The contact shadow remains on the surface until the landing sequence.
    /// Sampling the body again at this same tick does not advance the drift.
    pub(crate) fn paint_falling_shadows(
        &mut self,
        c: &mut Canvas,
        land: &Terrain,
        cam: (i32, i32),
        now: u32,
    ) {
        let fx = &mut self.effects;
        for loss in &mut fx.falling {
            let Some(age) = now.checked_sub(loss.tick) else {
                continue;
            };
            if !loss.shadow || age >= loss.flight.touchdown() {
                continue;
            }
            let (x, y, _) = loss.sample(land, cam, age, 0);
            let shadow = fx.fall_shadow.get_or_init(infantry_contact_shadow);
            c.blit(&shadow.image, x + shadow.ox, y + shadow.oy);
        }
    }

    pub(super) fn note_fall(
        &mut self,
        lib: &Library,
        event: CombatVisual,
        tid: &str,
        flight: InfantryFall,
    ) -> Option<()> {
        let facing = flying_infantry_facing(flight.yaw32);
        let TypeKind::Infantry {
            shp,
            shadow_start,
            fire,
            ..
        } = &self.resolve_type(lib, tid, KIND_INFANTRY)?.kind
        else {
            return None;
        };
        let initial = fire.flight_frame(facing, flight.moving, flight.flight_frame);
        let count = *shadow_start;
        let file = shp.clone();
        let image = resolve_art_section(&self.art_ini, &resolve_rules_image(&self.rules, tid), tid);
        let section = self.art_ini.get(&image, "Sequence")?.trim();
        let strips = ["AirDeathStart", "AirDeathFalling", "AirDeathFinish"].map(|key| {
            let mut strip = parse_seq(self.art_ini.get(section, key).unwrap_or(""));
            if strip.start >= count {
                strip.frames = 0;
            }
            clamp_seq(strip, count)
        });
        if strips.iter().all(|s| s.frames == 0) {
            return None;
        }
        // All three strips and the pose at the lethal hit use one lazy sheet.
        let team = self.owner_for_slot(event.side, flight.house).paint(self);
        let key = format!("{tid}:AirDeath:{}", team.0);
        let clip = if let Some(cached) = self.effects.clips.get(&key) {
            cached.clone()?
        } else {
            let clip = Rc::new(Clip::load(
                lib,
                &self.art_ini,
                &self.theater,
                &key,
                self.house_palettes.get(team.0)?.clone(),
                Some((&file, 0, count)),
            )?);
            self.effects.clips.insert(key, Some(clip.clone()));
            clip
        };
        self.effects.falling.push(Loss {
            tick: event.tick,
            target: event.target,
            cell: (event.x, event.y, event.deck),
            flight,
            clip,
            initial,
            shadow: shadow_index(&self.art_ini, &image).is_some(),
            strips,
        });
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subcell_drift_and_absolute_height_share_the_same_ground_point() {
        let land =
            crate::terrain::test_terrain_with_map(80, 80, [0, 0, 80, 80], vec![(56, 69, 2, 0)]);
        let cell = (56, 69, 0);
        assert_eq!(footpoint(&land, cell, (9, 27), 500), (-392, 1775));
        assert_eq!(footpoint(&land, cell, (-5, 33), 475), (-394, 1778));
        assert_eq!(footpoint(&land, cell, (-64, -64), 115), (-390, 1821));
        assert_eq!(footpoint(&land, cell, (-64, -64), 25), (-390, 1834));
        assert_eq!(footpoint(&land, cell, (-64, -64), 0), (-390, 1837));
    }

    #[test]
    fn landing_interrupts_start_and_finish_never_loops() {
        let strips = ["340,8,0", "348,1,0", "349,6,0"].map(parse_seq);
        let frame = |age, land| body_frame(strips, 5, age, land);
        assert_eq!(frame(0, 12), None);
        assert_eq!(frame(1, 12), Some(340));
        assert_eq!(frame(3, 12), Some(340));
        assert_eq!(frame(4, 12), Some(341));
        assert_eq!(frame(11, 12), Some(343));
        assert_eq!(frame(12, 12), Some(349));
        assert_eq!(frame(29, 12), Some(354));
        assert_eq!(frame(30, 12), None);
        assert_eq!(frame(24, 30), Some(347));
        assert_eq!(frame(25, 30), Some(348));
        assert_eq!(frame(29, 30), Some(348));
        assert_eq!(frame(30, 30), Some(349));
    }
}
