//! Keep impact animations and their transient light on the same simulation
//! timeline. Projection is deferred so moving the camera also moves the light.
use super::{
    Art, Canvas, Clip, CombatVisual, Image, Library, Rc, Terrain, View, falling, paint_at,
};
use rera21_match::battle::{InfantryFall, ShotDto};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Bursts {
    events: Vec<Strike>,
    airborne: Vec<Strike>,
    gradients: HashMap<u8, Image>,
    painted_lights: usize,
    air_lights: usize,
}

struct Strike {
    animation_id: u64,
    animation_age: u32,
    target: u32,
    origin: (i32, i32),
    cell: (i32, i32, u8),
    tick: u32,
    anim: Option<Rc<Clip>>,
    brightness: Option<u8>,
}

impl Strike {
    fn order(&self) -> (u32, u64) {
        // Contacts without a simulation clock retain their old position
        // after casualties of the same tick.
        (
            self.tick,
            if self.animation_id == 0 {
                u64::MAX
            } else {
                self.animation_id
            },
        )
    }
}

fn contact_origin([x, y, z]: [i32; 3]) -> (i32, i32) {
    crate::motion::project_leptons(f64::from(x), f64::from(y), f64::from(z))
}

fn pulse(strength: u8, age: u32) -> Option<u8> {
    const ENVELOPE: [u16; 10] = [5, 45, 63, 55, 47, 39, 31, 23, 15, 7];
    let scale = ENVELOPE.get(age as usize)?;
    (strength > 0).then(|| ((u16::from(strength.min(63)) * scale) >> 6) as u8)
}

fn gradient(level: u8) -> Image {
    let radius = i32::from(level) * 2 + 1;
    let w = 2 * radius + 1;
    let h = radius;
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    let strength = f32::from(level) * 4.0 + 12.0;
    for y in -(h / 2)..=h / 2 {
        for x in -radius..=radius {
            let r = ((x * x + 4 * y * y) as f32).sqrt() / radius as f32;
            let alpha = (strength * (1.0 - r).max(0.0)).round() as u8;
            pixels.extend_from_slice(&[255, 255, 255, alpha]);
        }
    }
    Image::new(w as usize, h as usize, pixels)
}

impl Bursts {
    /// A light that its owner redraws on every step instead of fading out.
    pub(super) fn paint_light(&mut self, canvas: &mut Canvas, level: u8, (x, y): (i32, i32)) {
        let radius = i32::from(level) * 2 + 1;
        if in_view(radius, (x, y), canvas.field_size()) {
            let mask = self
                .gradients
                .entry(level)
                .or_insert_with(|| gradient(level));
            canvas.blit_glow(mask, x - radius, y - radius / 2);
        }
    }
}

fn in_view(radius: i32, (x, y): (i32, i32), (width, height): (i32, i32)) -> bool {
    x + radius >= 0 && x - radius < width && y + radius / 2 >= 0 && y - radius / 2 < height
}

impl Art {
    /// Debris can finish between presentations. Preserve its actual landing
    /// position and tick without fabricating a second weapon impact.
    pub(super) fn note_debris_animation(
        &mut self,
        target: u32,
        origin: (i32, i32),
        cell: (i32, i32, u8),
        tick: u32,
        animation_id: u64,
        clip: &Rc<Clip>,
    ) {
        self.effects.bursts.events.push(Strike {
            animation_id,
            animation_age: 0,
            target,
            origin,
            cell,
            tick,
            anim: Some(Rc::clone(clip)),
            brightness: None,
        });
    }

    pub(super) fn note_air_loss_blast(
        &mut self,
        lib: &Library,
        event: CombatVisual,
        land: &Terrain,
        fall: InfantryFall,
    ) {
        let Some(name) = self
            .effect_animation(lib.profile(), "InfantryExplode")
            .map(str::to_owned)
        else {
            return;
        };
        let Some(clip) = self.clip(lib, &name) else {
            return;
        };
        let (x, y, deck) = (event.x, event.y, event.deck);
        let base = land.z_at(x, y);
        let offset = (i32::from(fall.offset.0), i32::from(fall.offset.1));
        let (wx, wy) = falling::footpoint(land, (x, y, deck), offset, fall.height);
        let burst = Strike {
            animation_id: fall.blast_id,
            animation_age: 0,
            target: event.target,
            origin: (wx, wy),
            cell: (x, y, base),
            tick: event.tick,
            anim: Some(clip),
            brightness: None,
        };
        // Combat visuals are drained after contacts. Restore the actual
        // insertion order so the contact still overlaps its victim's flash.
        let air = &mut self.effects.bursts.airborne;
        let pos = if burst.animation_id != 0 {
            air.partition_point(|e| e.animation_id < burst.animation_id)
        } else {
            air.len()
        };
        air.insert(pos, burst);
    }

    pub(crate) fn note_impact(&mut self, lib: &Library, land: &Terrain, shot: &ShotDto) {
        let anim = if shot.anim.is_empty() {
            None
        } else {
            self.clip(lib, &shot.anim)
        };
        if anim.is_none() && shot.impact_light.is_none() {
            return;
        }
        let airborne = shot.target_air_height != 0;
        let origin = if let Some(point) = shot.projectile_position {
            contact_origin(point)
        } else if airborne {
            falling::footpoint(
                land,
                (shot.tx, shot.ty, shot.target_lift),
                (0, 0),
                shot.target_air_height,
            )
        } else {
            land.world_lifted(shot.tx, shot.ty, shot.target_lift)
        };
        let bursts = &mut self.effects.bursts;
        let events = if airborne {
            &mut bursts.airborne
        } else {
            &mut bursts.events
        };
        events.push(Strike {
            animation_id: shot.animation_id,
            animation_age: 0,
            target: shot.to,
            origin,
            cell: (shot.tx, shot.ty, land.z_at(shot.tx, shot.ty)),
            tick: shot.tick,
            anim,
            brightness: shot.impact_light,
        });
    }

    /// The sprite follows actual simulation visits, including skipped slots.
    /// Flash brightness runs on the independent light clock.
    pub(crate) fn sync_impact_clocks(&mut self, mut age: impl FnMut(u64) -> Option<u32>) {
        self.effects.rounds.sync_flashes(&mut age);
        let mut sync = |blast: &mut super::Playing| {
            if blast.animation_id == 0 {
                return true;
            }
            let Some(current) = age(blast.animation_id) else {
                return false;
            };
            blast.animation_age = current;
            true
        };
        self.effects.victims.retain_mut(&mut sync);
        self.effects.ground.retain_mut(&mut sync);
        self.effects.behind_wrecks.retain_mut(&mut sync);
        self.effects.top.retain_mut(&mut sync);
        self.effects.active.retain_mut(sync);
        let bursts = &mut self.effects.bursts;
        for event in bursts.events.iter_mut().chain(&mut bursts.airborne) {
            if event.animation_id != 0 {
                if let Some(current) = age(event.animation_id) {
                    event.animation_age = current;
                } else {
                    event.anim = None;
                }
            }
        }
    }

    pub(super) fn expire_strikes(&mut self, now: u32) {
        let keep = |event: &Strike| {
            let age = now.wrapping_sub(event.tick);
            let cel_age = if event.animation_id == 0 {
                age
            } else {
                event.animation_age
            };
            event
                .anim
                .as_ref()
                .is_some_and(|clip| clip.index(cel_age, false).is_some())
                || event.brightness.and_then(|b| pulse(b, age)).is_some()
        };
        self.effects.bursts.events.retain(keep);
        self.effects.bursts.airborne.retain(keep);
    }

    pub(super) fn paint_ground_contacts(&mut self, canvas: &mut Canvas, view: &View<'_>) {
        self.paint_strikes(canvas, view, false);
    }

    pub(crate) fn paint_air_impacts(&mut self, canvas: &mut Canvas, view: &View<'_>) {
        self.paint_strikes(canvas, view, true);
    }

    /// Paint the contacts of one layer. The victims on the ground belong to
    /// the ground layer.
    fn paint_strikes(&mut self, canvas: &mut Canvas, view: &View<'_>, airborne: bool) {
        let fx = &mut self.effects;
        let bursts = &mut fx.bursts;
        let (events, lights) = if airborne {
            (&mut bursts.airborne, &mut bursts.air_lights)
        } else {
            (&mut bursts.events, &mut bursts.painted_lights)
        };
        // Impact records open before damage. Their animations are admitted
        // after damage, so a nested blast can precede its parent on screen.
        // Merge the two batches by actual animation creation on this layer.
        let order = |p: &super::Playing| (p.event.tick, p.animation_id);
        if !airborne {
            if !events.is_sorted_by_key(Strike::order) {
                events.sort_by_key(Strike::order);
            }
            if !fx.victims.is_sorted_by_key(order) {
                fx.victims.sort_by_key(order);
            }
        }
        let mut victims = fx.victims.iter().peekable();
        *lights = 0;
        events.retain(|event| {
            if !airborne {
                while let Some(p) = victims.next_if(|p| order(p) <= event.order()) {
                    p.paint(canvas, &mut fx.drawn, view);
                }
            }
            let age = view.tick.wrapping_sub(event.tick);
            let cel_age = if event.animation_id == 0 {
                age
            } else {
                event.animation_age
            };
            let (x, y) = view.on_canvas(event.origin);
            let mut active = false;
            if let Some(clip) = &event.anim
                && let Some(index) = clip.index(cel_age, false)
            {
                paint_at(
                    canvas,
                    &mut fx.drawn,
                    clip,
                    event.target,
                    index,
                    (x, y),
                    Some((view, event.cell)),
                );
                active = true;
            }
            if let Some(level) = event.brightness.and_then(|b| pulse(b, age)) {
                let radius = i32::from(level) * 2 + 1;
                if in_view(radius, (x, y), canvas.field_size()) {
                    let sprite = bursts
                        .gradients
                        .entry(level)
                        .or_insert_with(|| gradient(level));
                    canvas.blit(sprite, x - radius, y - radius / 2);
                    *lights += 1;
                }
                active = true;
            }
            active
        });
        if !airborne {
            for p in victims {
                p.paint(canvas, &mut fx.drawn, view);
            }
        }
    }

    pub(crate) fn painted_impact_lights(&self) -> usize {
        self.effects.bursts.painted_lights + self.effects.bursts.air_lights
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn air_and_ground_contacts_keep_the_projectile_anchor() {
        let screen = |point| {
            let (x, y) = contact_origin(point);
            (x + 976, y - 1500)
        };
        assert_eq!(screen([14_400, 17_600, 708]), (601, 273));
        assert_eq!(screen([14_400, 17_728, 708]), (586, 280));
        assert_eq!(screen([14_080, 17_408, 708]), (586, 243));
        assert_eq!(screen([13_480, 17_408, 208]), (516, 279));
        assert_eq!(screen([13_433, 17_408, 208]), (511, 277));
    }

    #[test]
    fn light_peak_and_falloff_end_without_a_final_stale_frame() {
        assert_eq!(pulse(0, 0), None);
        assert_eq!(pulse(25, 2), Some(24));
        assert_eq!(pulse(25, 9), Some(2));
        assert_eq!(pulse(25, 10), None);
        let img = gradient(24);
        assert_eq!((img.w, img.h), (99, 49));
        let alpha = |x: usize, y: usize| img.pixels[(x + y * img.w) * 4 + 3];
        assert_eq!(alpha(49, 24), 108);
        assert_eq!(alpha(0, 24), 0);
        assert_eq!(alpha(69, 24), alpha(49, 34));
        assert!(alpha(69, 24) > alpha(79, 24));
    }

    #[test]
    fn bursts_survive_multiple_steps_and_reuse_one_gradient() {
        let mut art = Art::bare_beams_host();
        let mut canvas = Canvas::new();
        for target in 0..128 {
            art.effects.bursts.events.push(Strike {
                animation_id: 0,
                animation_age: 0,
                target,
                origin: (0, 0),
                cell: (0, 0, 0),
                tick: 7,
                anim: None,
                brightness: Some(25),
            });
        }
        let land = crate::terrain::test_terrain_with_map(8, 8, [0, 0, 8, 8], vec![]);
        art.paint_ground_contacts(&mut canvas, &View::unlit(&land, (0, 0), 9));
        assert_eq!(art.painted_impact_lights(), 128);
        assert_eq!(art.effects.bursts.gradients.len(), 1);
        art.paint_ground_contacts(&mut canvas, &View::unlit(&land, (9000, 9000), 10));
        assert_eq!(art.painted_impact_lights(), 0);
        assert_eq!(art.effects.bursts.events.len(), 128);
        art.expire_combat_effects(17);
        assert!(art.effects.bursts.events.is_empty());
    }
}
