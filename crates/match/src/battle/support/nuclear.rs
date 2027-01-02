//! A missile silo launches a carrier. Its detonation releases a second
//! projectile over the designated cell, with a separate pre-impact animation.
use super::{
    Battle, HashMap, KIND_BASE, Rules, UnitMeta, entry_value, parse_bool, parse_i32_floor,
};
use crate::battle::BattleSession;
use rera21_sim::battle::PowerPhase;
use std::sync::Arc;

type Index<'a> = HashMap<String, &'a [(String, String)]>;

#[derive(Clone, Debug)]
struct Vertical {
    altitude: i32,
    acceleration: u8,
    image: String,
    owner_palette: bool,
}

fn section<'a>(index: &Index<'a>, id: &str) -> Option<&'a [(String, String)]> {
    index.get(&id.trim().to_ascii_lowercase()).copied()
}

impl Vertical {
    fn read(index: &Index<'_>, weapon: &[(String, String)]) -> Option<Self> {
        let row = section(index, entry_value(weapon, "Projectile")?)?;
        if !parse_bool(entry_value(row, "Vertical")?, false) {
            return None;
        }
        Some(Self {
            altitude: parse_i32_floor(entry_value(row, "DetonationAltitude")?)
                .filter(|n| *n > 0)?,
            acceleration: entry_value(row, "Acceleration")
                .and_then(parse_i32_floor)
                .unwrap_or(0)
                .clamp(0, 255) as u8,
            image: entry_value(row, "Image").unwrap_or("").trim().to_owned(),
            owner_palette: entry_value(row, "FirersPalette").is_some_and(|s| parse_bool(s, false)),
        })
    }
}

#[derive(Clone, Debug, Default)]
struct Trailer {
    takeoff: u32,
    delay: i32,
    duration: u32,
    step: u32,
}

impl Trailer {
    fn due(&self, frame: u32) -> bool {
        self.duration != 0 && (frame as i32).checked_rem(self.delay) == Some(0)
    }

    /// An animation removed during the live object pass shifts the next
    /// object behind the visitor. Timers still elapse, but an expired frame
    /// cannot reload until its owner is visited. The payload follows the last
    /// carrier puff in this order, even after the carrier itself has gone.
    fn visit(&self, live: &mut Vec<(u32, i32)>, mut shifted: bool) -> bool {
        if live.is_empty() {
            return false;
        }
        live.retain_mut(|(elapsed, _)| {
            let due = elapsed.saturating_add(1);
            if !shifted || !due.is_multiple_of(self.step) {
                *elapsed = due;
            }
            shifted = *elapsed >= self.duration;
            !shifted
        });
        shifted
    }
}

#[derive(Clone, Debug)]
pub(super) struct MissileRules {
    up: Option<Vertical>,
    down: Vertical,
    trailer: Trailer,
    damage: i32,
    radiation: u16,
    warhead: String,
}

impl MissileRules {
    pub(super) fn read(index: &Index<'_>, power: &[(String, String)]) -> Option<Arc<Self>> {
        let up = entry_value(power, "WeaponType").and_then(|id| {
            let weapon = section(index, id)?;
            let maker = section(index, entry_value(weapon, "Warhead")?)?;
            parse_bool(entry_value(maker, "NukeMaker")?, false).then_some(())?;
            Vertical::read(index, weapon)
        });
        let payload = section(index, "NukePayload")?;
        Some(Arc::new(Self {
            up,
            down: Vertical::read(index, payload)?,
            trailer: Trailer::default(),
            damage: parse_i32_floor(entry_value(payload, "Damage")?)?,
            radiation: entry_value(payload, "RadLevel")
                .and_then(parse_i32_floor)
                .unwrap_or(0)
                .clamp(0, i32::from(u16::MAX)) as u16,
            warhead: entry_value(payload, "Warhead")?.trim().to_ascii_lowercase(),
        }))
    }
}

/// Vertical motion in leptons. Speed is retained in Q16 between visits.
/// The squared magnitude uses a 14-bit mantissa with an even exponent.
/// A plain +Acceleration on integer Z drifts noticeably on long flights.
#[derive(Clone, Copy)]
struct Flight {
    cell: (i32, i32),
    floor: i32,
    z: i32,
    speed: u32,
    age: u32,
}

impl Flight {
    fn at(battle: &Battle, cell: (i32, i32), speed: u32, lift: i32) -> Self {
        let floor = battle
            .terrain_grid()
            .and_then(|g| g.get(cell.0, cell.1))
            .map_or(0, |c| c.surface_z(false, 0, 0));
        Self {
            cell,
            floor,
            z: floor.saturating_add(lift),
            speed: speed << 16,
            age: 0,
        }
    }

    fn advance(&mut self, acceleration: u8, direction: i32) {
        const LIMIT: u32 = 255 << 16;
        if self.speed < LIMIT && acceleration != 0 {
            let square = u64::from(self.speed).pow(2);
            let drop_bits = (square.ilog2() & !1).saturating_sub(13);
            let magnitude = ((square >> drop_bits) << drop_bits).isqrt();
            let next = (magnitude >> 16) + u64::from(acceleration);
            self.speed =
                (((u64::from(self.speed) * next) << 16) / magnitude).min(u64::from(LIMIT)) as u32;
        }
        self.z = self.z.saturating_add(direction * (self.speed >> 16) as i32);
        self.age += 1;
    }
}

#[derive(Clone, Copy)]
pub(super) enum Launch {
    Silo(u32, (i32, i32)),
    Gift,
    Waypoint,
}

enum Stage {
    Strike(Flight),
    Rise(Flight),
    Fall(Flight),
    Intro(u32),
}

pub(super) struct NukeEffect {
    pub side: u8,
    house: Option<u32>,
    pub x: i32,
    pub y: i32,
    firer: u32,
    profile: Arc<MissileRules>,
    stage: Stage,
    intro: u32,
    trail: Vec<(u32, i32)>,
}

#[derive(Clone, Copy)]
pub struct NuclearSample<'a> {
    pub firer: u32,
    pub side: u8,
    pub house: Option<u32>,
    pub position: [i32; 3],
    pub image: &'a str,
    pub owner_palette: bool,
    pub age: u32,
    pub trail: &'a [(u32, i32)],
}

impl BattleSession {
    pub fn configure_missile_trailers(
        &mut self,
        takeoff: u32,
        mut resolve: impl FnMut(&str) -> (i32, u32, u32),
    ) {
        for weapon in &mut self.support.catalog {
            let Some(profile) = &mut weapon.missile else {
                continue;
            };
            let Some(up) = &profile.up else { continue };
            let (delay, frames, step) = resolve(&up.image);
            Arc::make_mut(profile).trailer = Trailer {
                takeoff,
                delay,
                duration: frames.saturating_mul(step),
                step: step.max(1),
            };
        }
    }

    pub fn set_warhead_intro_ticks(&mut self, ticks: u32) {
        self.support.warhead_intro_ticks = ticks;
    }
    pub fn nuclear_samples(&self) -> impl Iterator<Item = NuclearSample<'_>> {
        self.support.powers.nuclear_samples().filter(|sample| {
            let [x, y, _] = sample.position;
            self.vision.as_ref().is_none_or(|v| v.is_explored(x, y))
        })
    }
}

/// The first silo of `side` that can launch, with the centre of its foundation.
pub(super) fn launch_silo(
    battle: &Battle,
    meta: &HashMap<u32, UnitMeta>,
    owner: super::PowerOwner,
    silos: &HashMap<String, bool>,
) -> Option<(u32, (i32, i32))> {
    let silo = battle
        .units()
        .iter()
        .filter(|u| {
            u.side == owner.side
                && owner.house.is_none_or(|h| {
                    battle.mission_house(u.id) == Some(h)
                        && battle.buildup(u.id).is_none()
                        && battle.is_building_turned_on(u.id)
                })
                && u.hp > 0
                && u.kind == KIND_BASE
                && !battle.is_controlled(u.id)
                && meta
                    .get(&u.id)
                    .and_then(|m| m.type_id.as_deref())
                    .is_some_and(|name| silos.keys().any(|id| id.eq_ignore_ascii_case(name)))
        })
        .min_by_key(|u| u.id)?;
    let (w, h) = battle.structure_size(silo.id)?;
    Some((silo.id, (silo.x + w / 2, silo.y + h / 2)))
}

impl NukeEffect {
    /// Select the launch sequence before the first projectile visit.
    pub(super) fn new(
        battle: &Battle,
        rules: &Rules,
        owner: super::PowerOwner,
        (x, y): (i32, i32),
        profile: &Arc<MissileRules>,
        launch: Launch,
        intro: u32,
    ) -> Option<Self> {
        rules.warhead(&profile.warhead)?;
        let (firer, stage) = match launch {
            Launch::Waypoint => (0, Stage::Strike(Flight::at(battle, (x, y), 100, 20_000))),
            Launch::Gift => (0, Stage::Fall(Flight::at(battle, (x, y), 100, 20_000))),
            Launch::Silo(id, origin) => {
                profile.up.as_ref()?;
                (id, Stage::Rise(Flight::at(battle, origin, 10, 0)))
            }
        };
        Some(Self {
            side: owner.side,
            // Both stages keep the launch colours if the silo changes hands.
            house: owner.house.or_else(|| match launch {
                Launch::Silo(id, _) => battle.mission_house(id),
                _ => None,
            }),
            x,
            y,
            firer,
            profile: profile.clone(),
            stage,
            intro,
            trail: Vec::new(),
        })
    }

    pub(super) fn tick(&mut self, battle: &mut Battle, rules: &Rules) -> bool {
        let trailer = &self.profile.trailer;
        let mut released = false;
        if let Stage::Rise(flight) = &mut self.stage {
            let Some(up) = self.profile.up.as_ref() else {
                return true;
            };
            if flight.age == 0 {
                battle.power_visual(
                    self.side,
                    flight.cell.0,
                    flight.cell.1,
                    PowerPhase::MissileLaunch,
                );
            }
            // The match commits support after advancing the battle clock.
            // SpawnDelay checks the shared frame at the start of the pass.
            let emit = trailer.due(battle.tick_count().wrapping_sub(1));
            let takeoff_ended = trailer.takeoff > 0 && flight.age == trailer.takeoff;
            let lift = flight.z;
            flight.advance(up.acceleration, 1);
            released = flight.z > up.altitude;
            if !released {
                trailer.visit(&mut self.trail, takeoff_ended);
            }
            if emit {
                self.trail.push((0, lift));
            }
            if !released {
                return false;
            }
            self.stage = Stage::Fall(Flight::at(battle, (self.x, self.y), 1, up.altitude));
        }
        if let Stage::Strike(flight) = &mut self.stage {
            // The waypoint action supplies a downward velocity already above
            // its speed limit. It arms the target fuse on the new position,
            // unlike a carrier payload which crosses the ground first.
            flight.advance(0, -1);
            const HALF_CELL: i32 = 128;
            if flight.z.saturating_sub(flight.floor) >= HALF_CELL {
                return false;
            }
        } else if let Stage::Fall(flight) = &mut self.stage {
            if trailer.visit(&mut self.trail, released) {
                return false;
            }
            // The surface crossing is detected on the next projectile visit.
            if flight.z >= flight.floor {
                flight.advance(self.profile.down.acceleration, -1);
                if flight.z <= self.profile.down.altitude {
                    return false;
                }
            }
        }
        if !matches!(self.stage, Stage::Intro(_)) {
            battle.power_visual(self.side, self.x, self.y, PowerPhase::WarheadIntro);
            if self.intro != 0 {
                self.stage = Stage::Intro(self.intro);
                return false;
            }
        }
        if let Stage::Intro(remaining) = &mut self.stage {
            *remaining -= 1;
            if *remaining != 0 {
                return false;
            }
        }
        let Some(wh) = rules.warhead(&self.profile.warhead) else {
            return true;
        };
        battle.power_visual(self.side, self.x, self.y, PowerPhase::Warhead);
        if self.profile.radiation > 0 {
            let radius = rera21_sim::combat::rad_site_radius_256(wh.spread_256);
            battle.create_rad_site_256(self.x, self.y, self.profile.radiation, radius);
        }
        super::strikes::power_blast(
            battle,
            self.side,
            self.firer,
            self.x,
            self.y,
            self.profile.damage,
            wh,
        );
        true
    }

    pub(super) fn sample(&self) -> Option<NuclearSample<'_>> {
        let (flight, profile) = match &self.stage {
            Stage::Rise(f) => (f, self.profile.up.as_ref()?),
            Stage::Strike(f) | Stage::Fall(f) => (f, &self.profile.down),
            Stage::Intro(_) => return None,
        };
        (flight.age != 0).then_some(NuclearSample {
            firer: self.firer,
            side: self.side,
            house: self.house,
            position: [flight.cell.0, flight.cell.1, flight.z],
            image: &profile.image,
            owner_palette: profile.owner_palette,
            age: flight.age,
            trail: if matches!(self.stage, Stage::Rise(_)) {
                &self.trail
            } else {
                &[]
            },
        })
    }
}

#[cfg(test)]
mod tests;
