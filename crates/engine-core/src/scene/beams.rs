//! Retained radiation waves and straight optical pulses.
//!
//! State lives on [`crate::art::BeamBag`] per battle `Art` — no process-global bag.
//! Muzzle origin uses fire-time weapon slot + yaw32 with Art Primary/SecondaryFireFLH.

use rera21_match::battle::{LaserDto, ShotDto, UnitDto};

use crate::art::{
    Art, BEAM_LIFE_TICKS, BeamBag, BeamEntry, beam_amplitude, beam_for_each_wave_point,
    beam_muzzle_world3, beam_world3_to_iso,
};
use crate::canvas::Canvas;
use crate::terrain::Terrain;

use super::{Snapshot, draw_line, in_battlefield, world_to_screen};

/// Max screen pad for wave lift (lepton amp → iso wy).
const WAVE_VIEW_PAD: i32 = 48;

/// Ingest `beam: Some(rgb)` shots into this battle's bag, then paint.
pub(super) fn sync_and_draw(
    c: &mut Canvas,
    land: &Terrain,
    cam: (i32, i32),
    snap: &Snapshot<'_>,
    art: &mut Art,
) {
    retain(art, land, snap);
    for beam in art.beams.entries.iter().filter(|b| b.laser.is_some()) {
        draw_one(c, land, cam, beam, snap.tick);
    }
    art.paint_trails(c, cam, snap.tick);
    for beam in art.beams.entries.iter().filter(|b| b.laser.is_none()) {
        draw_one(c, land, cam, beam, snap.tick);
    }
}

/// Fast-forward mid-batch retain: admit beams without painting.
pub(super) fn retain(art: &mut Art, land: &Terrain, snap: &Snapshot<'_>) {
    if !begin_tick(&mut art.beams, snap.tick) {
        return;
    }
    for shot in snap.shots {
        if shot.beam.is_none() || snap.tick.wrapping_sub(shot.tick) >= lifetime(shot.laser) {
            continue;
        }
        let (ox, oy, oz) = match shot.laser {
            Some(LaserDto {
                segment: Some(_), ..
            })
            | Some(LaserDto {
                reflected: true, ..
            }) => (0, 0, 0),
            Some(LaserDto {
                support_height: Some(height),
                ..
            }) => (-128, i32::from(height), -128),
            _ if shot.projectile_position.is_some() => {
                let [x, y, z] = shot.projectile_position.unwrap();
                let level = i32::from(land.z_at(shot.x, shot.y)) + i32::from(shot.source_lift);
                (x - shot.x * 256, z - level * 104, y - shot.y * 256)
            }
            _ => muzzle_delta_for(art, snap.units, shot),
        };
        let dx = (ox + 128).div_euclid(256);
        let dy = (oz + 128).div_euclid(256);
        if shot.laser.is_none()
            && (dx != 0 || dy != 0)
            && land.cell_dx_dy(shot.x + dx, shot.y + dy).is_none()
        {
            push_beam(&mut art.beams, shot, 0, 0, 0);
        } else {
            push_beam(&mut art.beams, shot, ox, oy, oz);
        }
        if let Some((side, house)) = shot.laser.and_then(|laser| laser.owner) {
            let color = art.owner_light(side, house);
            if let Some(entry) = art.beams.entries.last_mut() {
                entry.color = color;
            }
        }
    }
}

/// The same snapshot may be presented more than once, including tick zero.
fn begin_tick(bag: &mut BeamBag, now: u32) -> bool {
    match bag.synced_tick {
        Some(tick) if tick == now => return false,
        Some(tick) if tick > now => bag.clear(),
        _ => expire(bag, now),
    }
    bag.synced_tick = Some(now);
    true
}

/// Fire-time muzzle lepton delta from Art FLH + shot slot/yaw. No type → feet (0,0,0).
pub(super) fn muzzle_delta_for(
    art: &mut Art,
    units: &[UnitDto],
    shot: &ShotDto,
) -> (i32, i32, i32) {
    let Some(unit) = super::unit_by_id(units, shot.from).filter(|_| shot.from != 0) else {
        return (0, 0, 0);
    };
    let Some(type_id) = unit
        .type_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return (0, 0, 0);
    };
    let mount = art.beam_mount(type_id);
    let slot = usize::from(shot.slot != 0);
    let fixed =
        mount.fixed_pixels[slot].filter(|_| unit.kind == super::KIND_BASE && shot.laser.is_some());
    let (forward, lateral, vertical) = match (mount.sockets[usize::from(shot.elite)][slot], fixed) {
        (Some(flh), _) => flh,
        (None, Some(_)) => (0, 0, 0),
        (None, None) => return (0, 0, 0),
    };
    let gun = rera21_match::battle::GunMount {
        flh: [forward as i16, lateral as i16, vertical as i16],
        pivot: mount.turret as i16,
        building: unit.kind == super::KIND_BASE,
        turret_xy: mount.turret_xy,
        ..Default::default()
    };
    let [mut x, mut y, height] = gun.offset(shot.yaw32, shot.hull_yaw32);
    if let Some([sx, sy]) = fixed {
        // A fixed building's screen correction is applied after FLH. Invert
        // the 60x30 tile projection once so the correction never rotates.
        let (sx, sy) = (i32::from(sx), i32::from(sy));
        x += (2 * sy + sx) * 128 / 30;
        y += (2 * sy - sx) * 128 / 30;
    }
    (x, height, y)
}

/// Admit without scanning the bag (caller gates redraw via `synced_tick`).
fn push_beam(bag: &mut BeamBag, shot: &ShotDto, ox: i32, oy: i32, oz: i32) {
    let Some(color) = shot.beam else {
        return;
    };
    bag.entries.push(BeamEntry {
        laser: shot.laser,
        source_air_height: shot.source_air_height,
        target_air_height: shot.target_air_height,
        from: shot.from,
        to: shot.to,
        fire_tick: shot.tick,
        source_lift: shot.source_lift,
        target_lift: shot.target_lift,
        x: shot.x,
        y: shot.y,
        tx: shot.tx,
        ty: shot.ty,
        ox,
        oy,
        oz,
        color,
    });
}

fn lifetime(laser: Option<LaserDto>) -> u32 {
    laser.map_or(BEAM_LIFE_TICKS, |s| u32::from(s.duration))
}

fn expire(bag: &mut BeamBag, now: u32) {
    bag.entries
        .retain(|beam| now.wrapping_sub(beam.fire_tick) < lifetime(beam.laser));
}

fn draw_one(c: &mut Canvas, land: &Terrain, cam: (i32, i32), beam: &BeamEntry, now: u32) {
    if let Some(laser) = beam.laser
        && let Some(points) = laser.segment
    {
        let [start, end] = points.map(|[x, y, z]| {
            world_to_screen(cam, beam_world3_to_iso(x.into(), z.into(), y.into()))
        });
        if segment_may_show(c.field_size(), start, end) {
            draw_laser(
                c,
                start,
                end,
                beam.color,
                laser,
                now.saturating_sub(beam.fire_tick),
            );
        }
        return;
    }
    let src_z = land.z_at(beam.x, beam.y).saturating_add(beam.source_lift);
    let dst_z = land.z_at(beam.tx, beam.ty).saturating_add(beam.target_lift);
    let mut source = beam_muzzle_world3(beam.x, beam.y, src_z, beam.ox, beam.oy, beam.oz);
    let support = beam.laser.and_then(|s| s.support_height);
    let corner = if support.is_some() { -128 } else { 0 };
    let mut target = beam_muzzle_world3(
        beam.tx,
        beam.ty,
        dst_z,
        corner,
        i32::from(support.unwrap_or(0)),
        corner,
    );
    source.1 += f64::from(beam.source_air_height) + f64::from(land.rise(beam.x, beam.y, 0, 0));
    target.1 += f64::from(beam.target_air_height) + f64::from(land.rise(beam.tx, beam.ty, 0, 0));
    let src_iso = beam_world3_to_iso(source.0, source.1, source.2);
    let dst_iso = beam_world3_to_iso(target.0, target.1, target.2);
    let src_scr = world_to_screen(cam, src_iso);
    let dst_scr = world_to_screen(cam, dst_iso);
    if !segment_may_show(c.field_size(), src_scr, dst_scr) {
        return;
    }

    let elapsed = now.saturating_sub(beam.fire_tick);
    if let Some(laser) = beam.laser {
        draw_laser(c, src_scr, dst_scr, beam.color, laser, elapsed);
        return;
    }
    let amplitude = beam_amplitude(elapsed);
    // Flat foot endpoints (zero FLH) must match `Terrain::world`.
    if beam.ox == 0 && beam.oy == 0 && beam.oz == 0 && beam.source_air_height == 0 {
        debug_assert_eq!(src_iso, land.world_lifted(beam.x, beam.y, beam.source_lift));
    }
    if beam.target_air_height == 0 {
        debug_assert_eq!(
            dst_iso,
            land.world_lifted(beam.tx, beam.ty, beam.target_lift)
        );
    }

    let color = [beam.color[0], beam.color[1], beam.color[2], 255];
    let mut prev: Option<(i32, i32)> = None;
    beam_for_each_wave_point(source, target, amplitude, |x, y, z| {
        let screen = world_to_screen(cam, beam_world3_to_iso(x, y, z));
        if let Some((px, py)) = prev
            && (in_battlefield(px, py, c.field_size())
                || in_battlefield(screen.0, screen.1, c.field_size())
                || segment_may_show(c.field_size(), (px, py), screen))
        {
            draw_line(c, px, py, screen.0, screen.1, color);
        }
        prev = Some(screen);
    });
}

pub(super) fn draw_control_arcs(
    c: &mut Canvas,
    art: &mut Art,
    cam: (i32, i32),
    poses: &[crate::motion::Pose],
    session: &rera21_match::battle::BattleSession,
    selected: &[u32],
    tick: u32,
) {
    let mut ports = std::mem::take(&mut art.beams.control_indices);
    for arc in session.control_arcs(selected, art.control_link_frames(), &mut ports) {
        let anchor = |point: &rera21_match::battle::ControlEndpoint<'_>| {
            let (mut pos, facing) = if let Some(pose) = point
                .visible_id
                .and_then(|id| crate::input::pose_by_id(poses, id))
            {
                (
                    (pose.x, pose.y),
                    u16::from(pose.facing.wrapping_neg() & 7) * 1440,
                )
            } else {
                let [x, y, z] = point.position;
                (
                    world_to_screen(
                        cam,
                        crate::motion::project_leptons(x.into(), y.into(), z.into()),
                    ),
                    0,
                )
            };
            if point.building {
                let (w, h, _) = art.building_shape(point.type_id);
                pos.0 += (w - h) * 15;
                pos.1 += (w + h - 2) * 15 / 2;
            }
            (pos, facing)
        };
        let (origin, facing) = anchor(&arc.start);
        let (mut end, _) = anchor(&arc.end);
        let mount = art.beam_mount(arc.start.type_id);
        let gun = rera21_match::battle::GunMount {
            flh: mount.control_ports[arc.port % mount.control_ports.len()],
            pivot: mount.turret as i16,
            building: arc.start.building,
            turret_xy: mount.turret_xy,
            ..Default::default()
        };
        let hull = arc.hull.unwrap_or(facing);
        let [x, y, z] = gun.offset(arc.turret.unwrap_or(hull), hull);
        let (dx, dy) = crate::motion::project_leptons(x.into(), y.into(), z.into());
        let lift = art
            .control_offsets(arc.end.type_id)
            .lifts(arc.end.position[2])
            .1;
        end.1 = end.1.saturating_sub(lift);
        draw_control(
            c,
            (origin.0 + dx, origin.1 + dy),
            end,
            art.owner_light(arc.owner.0, arc.owner.1),
            tick,
        );
    }
    art.beams.control_indices = ports;
}

/// A 32-segment parabola in world space. Separation changes its width,
/// never its rise. The travelling highlight shares a phase across links.
pub(super) fn draw_control(c: &mut Canvas, a: (i32, i32), b: (i32, i32), rgb: [u8; 3], phase: u32) {
    let lift = crate::motion::height_pixels(512.);
    if !segment_may_show(c.field_size(), (a.0, a.1 - lift), b)
        && !segment_may_show(c.field_size(), a, (b.0, b.1 - lift))
    {
        return;
    }
    let mut last = a;
    for i in 1..=32 {
        let point = (
            a.0 + (b.0 - a.0) * i / 32,
            a.1 + (b.1 - a.1) * i / 32 - crate::motion::height_pixels(f64::from(2 * i * (32 - i))),
        );
        let pulse = (i as u32).wrapping_sub(phase) & 63;
        let k = if pulse < 32 { pulse } else { 0 };
        let [r, g, b] = rgb.map(|v| (u32::from(v) + (255 - u32::from(v)) * k / 32) as u8);
        draw_line(c, last.0, last.1, point.0, point.1, [r, g, b, 255]);
        last = point;
    }
    let [r, g, blue] = rgb;
    for (x, y) in [a, b] {
        for dy in -2..=0 {
            for dx in -2..=0 {
                super::put_battlefield(c, x + dx, y + dy, [r, g, blue, 255]);
            }
        }
    }
}

/// Sample only a narrow band along the dominant axis. Additive falloff
/// keeps terrain detail and lets rays brighten where they overlap.
fn draw_laser(
    c: &mut Canvas,
    a: (i32, i32),
    b: (i32, i32),
    rgb: [u8; 3],
    laser: LaserDto,
    elapsed: u32,
) {
    let duration = u32::from(laser.duration);
    if elapsed >= duration || a == b {
        return;
    }
    let steep = a.0.abs_diff(b.0) < a.1.abs_diff(b.1);
    let axes = |(x, y)| if steep { (y, x) } else { (x, y) };
    let (mut start, mut end) = (axes(a), axes(b));
    if end.0 < start.0 {
        core::mem::swap(&mut start, &mut end);
    }
    let (width, height) = axes((c.field_width(), c.h as i32));
    let dx = i64::from(end.0 - start.0);
    let dy = i64::from(end.1 - start.1);
    let radius = i32::from(laser.width.max(1));
    let core = radius.saturating_sub(3).max(0);
    let light = rgb.map(|v| (u32::from(v) * (duration - elapsed) / duration) as u16);
    for x in start.0.max(0)..=end.0.min(width - 1) {
        let center = start.1 + (dy * i64::from(x - start.0) + dx / 2).div_euclid(dx) as i32;
        for y in (center - radius).max(0)..=(center + radius).min(height - 1) {
            let distance = (center - y).abs();
            let falloff = (distance - core).clamp(0, 8);
            let (sx, sy) = axes((x, y));
            let i = (sy as usize * c.w + sx as usize) * 4;
            let pixel = &mut c.pixels[i..i + 3];
            let mut sum = [0; 3];
            let mut peak = 0;
            for channel in 0..3 {
                // The halo loses half its light at each pixel. A focused
                // pulse carries an additional bright central band.
                let value = light[channel];
                let extra = if distance < core { value * 3 / 4 } else { 0 };
                sum[channel] = u16::from(pixel[channel]) + (value >> falloff) + extra;
                peak = peak.max(sum[channel]);
            }
            // Saturated channels lift neighbouring components towards white.
            let spill = peak.saturating_sub(255) / 2;
            for (channel, value) in pixel.iter_mut().zip(sum) {
                *channel = (value + spill).min(255) as u8;
            }
        }
    }
}

fn segment_may_show((w, h): (i32, i32), a: (i32, i32), b: (i32, i32)) -> bool {
    let min_x = a.0.min(b.0) - WAVE_VIEW_PAD;
    let max_x = a.0.max(b.0) + WAVE_VIEW_PAD;
    let min_y = a.1.min(b.1) - WAVE_VIEW_PAD;
    let max_y = a.1.max(b.1) + WAVE_VIEW_PAD;
    max_x >= 0 && min_x < w && max_y >= 0 && min_y < h
}

#[cfg(test)]
mod tests;
