//! Native battlefield compositor: terrain, decor, fog, units, combat FX, cursors, marquee.
//!
//! HUD / right panel are drawn by the caller after this function returns.

mod beams;
mod door;
mod groups;
mod magnetic;
mod masked;
mod order;
mod profile;
pub(crate) use order::DrawList;
use order::{Order, Roster};
pub(crate) use profile::Profile;
mod ranges;
mod sonic;
mod waves;
pub(crate) use ranges::RangeClock;
mod hazards;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

#[cfg(test)]
use base64::Engine;
use rera21_match::battle::{
    BattleResponse, BattleSession, Card, CargoDto, InfantryStance, MaskedMobile, ShotDto, UnitDto,
};

use crate::art::{Art, DoorPose, Playback, SpritePose, StructurePose, UnitAction};
use crate::canvas::{Canvas, Image};
use crate::decor::{Decks, Decor};
use crate::fog::Fog;
use crate::input::{Input, Mode};
use crate::library::Library;
use crate::lighting::FrameLight;
use crate::motion::{Pose, air_lift};
#[cfg(test)]
use crate::placement::PlaceSpec;
use crate::placement::place_spec;
use crate::terrain::{SURFACE_LAND, SURFACE_WATER, Terrain};
use rera21_match::rules::within_build_reach as rects_within;

#[cfg(test)]
pub(crate) const VIEW_W: i32 = 1112;
#[cfg(test)]
const VIEW_H: i32 = 960;
const ORIGIN_X: i32 = 556;
const ORIGIN_Y: i32 = 480;
const HALF_W: i32 = 30;
const HALF_H: i32 = 15;
/// Footpoint margin for infantry / vehicles near the battlefield edge.
pub(crate) const UNIT_VIEW_PAD: i32 = 80;

const KIND_INFANTRY: u8 = 0;
const KIND_VEHICLE: u8 = 1;
const KIND_BASE: u8 = 2;
const SIDE_PLAYER: u8 = 0;
/// Real Allied/Soviet/Yuri yards when catalog omits Foundation=.
const CNST_MISSING_FOUNDATION: i32 = 4;
/// Matches art ground-shadow alpha; body pixels are opaque (255).
const SHADOW_ALPHA: u8 = crate::canvas::SHADOW_A;

const WHITE: [u8; 4] = [255, 255, 255, 255];
#[cfg(test)]
const TRACER: [u8; 4] = [255, 236, 160, 255];
const PLACE_OK: [u8; 4] = [0, 198, 0, 255];
// Less opaque than the paid origin, so the span is clearly a preview.
const WALL_LINK: [u8; 4] = [0, 200, 0, 128];
const PLACE_BAD: [u8; 4] = [238, 0, 0, 255];

/// Each successful step delivers a fresh batch. Input-only snapshots and
/// repeated repaints must never enqueue the same effect a second time.
pub fn accept_effects(
    art: &mut Art,
    lib: &Library,
    land: &Terrain,
    state: &BattleResponse,
    previous: Option<&BattleResponse>,
    samples: rera21_match::battle::RoundBatch<'_>,
) {
    let Some(snap) = Snapshot::from(state) else {
        return;
    };
    beams::retain(art, land, &snap);
    let deployed = match state {
        BattleResponse::State { deployed, .. } => deployed.as_deref().unwrap_or_default(),
        BattleResponse::Error { .. } => return,
    };
    art.expire_combat_effects(snap.tick);
    if let Some(BattleResponse::State {
        descents: Some(drops),
        tick,
        ..
    }) = previous
    {
        art.note_landings(lib, drops, *tick, snap.tick);
    }
    art.expire_infantry_fire(snap.tick, snap.units);
    art.expire_vehicle_fire(snap.tick, snap.units);
    art.expire_recoil(snap.tick);
    let public = snap.shots.iter().filter(|s| s.from != 0).map(|s| (s, None));
    let covered = samples.masked_launches().map(|s| (s.shot, Some(s)));
    for (shot, masked) in public.chain(covered) {
        if shot.laser.is_some_and(|laser| laser.segment.is_some()) {
            continue;
        }
        let muzzle = masked.is_none_or(|r| r.muzzle);
        let source = muzzle.then(|| unit_by_id(snap.units, shot.from)).flatten();
        if let Some(unit) = source.filter(|u| u.kind == KIND_BASE && u.hp > 0) {
            art.note_recoil(lib, unit.id, unit_type_id_ref(unit), shot.tick);
        }
        if let Some(unit) = source.filter(|u| u.kind == KIND_VEHICLE && u.hp > 0) {
            art.note_vehicle_fire(lib, unit, shot);
        }
        if let Some(unit) = source.filter(|u| u.kind == KIND_INFANTRY && u.hp > 0) {
            let braced = deployed.binary_search(&unit.id).is_ok();
            let wet = shot.source_lift == 0
                && land.surface(shot.x, shot.y) == crate::terrain::SURFACE_WATER;
            let release = samples.infantry_release(shot);
            art.note_infantry_fire(lib, unit, shot, braced, wet, release);
        }
        if shot.beam.is_some() {
            continue;
        }
        // A source can be removed by return fire in the very same batch.
        // Only use already visible data and never resolve a scrubbed id.
        let units = if source.is_some() {
            snap.units
        } else {
            previous
                .and_then(Snapshot::from)
                .map_or(&[][..], |s| s.units)
        };
        let delta = if !muzzle || shot.projectile_position.is_some() {
            (0, 0, 0)
        } else {
            beams::muzzle_delta_for(art, units, shot)
        };
        art.note_round(lib, land, units, (shot, masked), delta, &samples);
    }
    for hit in samples.masked_contacts() {
        art.note_impact(lib, land, hit);
    }
    art.advance_rounds(lib, land, snap.units, snap.tick, samples, snap.impacts);
    for hit in snap.impacts {
        art.note_impact(lib, land, hit);
    }
    art.update_damage_sparks(snap.units, snap.tick);
}

/// Admit pulsed beams from a step snapshot without painting (fast-forward batches).
pub fn retain_combat_beams(art: &mut Art, land: &Terrain, state: &BattleResponse) {
    let Some(snap) = Snapshot::from(state) else {
        return;
    };
    beams::retain(art, land, &snap);
}

/// The most recent world draw, independent of the surface presentation rate.
/// Camera changes reproject the registered position in the same world.
#[derive(Clone, Copy, Default)]
pub(crate) struct DrawnFeet<'a> {
    pub poses: &'a [Pose],
    pub camera: (i32, i32),
}

impl DrawnFeet<'_> {
    fn anchor(self, pose: &Pose, camera: (i32, i32)) -> (i32, i32) {
        match crate::input::pose_by_id(self.poses, pose.id) {
            Some(old) => (
                old.x + self.camera.0 - camera.0,
                old.y + self.camera.1 - camera.1,
            ),
            None => (pose.x, pose.y),
        }
    }
}

/// The battlefield as one frame shows it: the ground, the camera above it, the
/// battle step and the light of that step. The passes of a frame that sample the
/// light draw from the same view. Without a session there is no shroud, no light
/// and no turret yaw.
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    pub land: &'a Terrain,
    pub session: Option<&'a BattleSession>,
    pub cam: (i32, i32),
    pub tick: u32,
    pub light: FrameLight<'a>,
}

impl<'a> View<'a> {
    #[cfg(test)]
    pub(crate) fn unlit(land: &'a Terrain, cam: (i32, i32), tick: u32) -> Self {
        Self {
            land,
            session: None,
            cam,
            tick,
            light: FrameLight::default(),
        }
    }

    /// Canvas position of a point in world pixels.
    pub(crate) fn on_canvas(&self, world: (i32, i32)) -> (i32, i32) {
        world_to_screen(self.cam, world)
    }

    /// A cell with the height of its ground, as the light samples it.
    pub(crate) fn ground(&self, x: i32, y: i32) -> (i32, i32, u8) {
        (x, y, self.land.z_at(x, y))
    }
}

/// The battle, the camera and the player's input that one frame is drawn from.
pub(crate) struct Scene<'a> {
    pub land: &'a Terrain,
    pub surface: &'a std::sync::Arc<crate::terrain::occlusion::Surface>,
    pub decor: &'a Decor,
    pub state: &'a BattleResponse,
    pub session: Option<&'a BattleSession>,
    pub input: &'a Input,
    pub cam: (i32, i32),
    pub poses: &'a [Pose],
    pub drawn: DrawnFeet<'a>,
    /// Non-interactive artwork under the shroud. [`draw`] fills them in.
    pub shrouded: &'a [(Pose, UnitDto)],
}

impl<'a> Scene<'a> {
    fn view(&self) -> View<'a> {
        View {
            land: self.land,
            session: self.session,
            cam: self.cam,
            tick: Snapshot::from(self.state).map_or(0, |snap| snap.tick),
            light: self.decor.frame_light(self.session),
        }
    }
}

/// Draw the world below shroud, then unit markers, placement hints and the marquee.
/// Does not paint the right-hand HUD strip. Returns the unit under the pointer.
pub(crate) fn draw(
    c: &mut Canvas,
    lib: &Library,
    art: &mut Art,
    fog: &mut Fog,
    scene: &Scene<'_>,
    range_frame: ranges::Frame<'_>,
    list: &mut DrawList,
) -> Option<u32> {
    let &Scene {
        land,
        decor,
        state,
        session,
        input,
        cam,
        poses,
        ..
    } = scene;
    art.reset_effect_report();
    Profile::timed(list.profile.as_mut().map(|p| &mut p.fog), || {
        fog.prepare_projected(
            land,
            cam,
            state,
            session.and_then(BattleSession::projected_shroud),
        );
    });
    let view = &scene.view();
    art.paint_ground_marks(c, lib, view);
    art.paint_rubble(c, lib, view);
    let scenery = list
        .profile
        .as_mut()
        .map(|p| (&mut p.scenery, web_time::Instant::now()));
    let mut decks = decor.paint_items(c, view, state, Some(scene.surface), fog.visible_rows());
    if let Some((total, start)) = scenery {
        *total += start.elapsed();
    }

    let Some(snap) = Snapshot::from(state) else {
        art.beams.clear();
        decks.paint_before(c, i32::MAX, None);
        decor.draw_alpha_layer(c, view);
        fog.apply(c);
        draw_cursors(c, land, state, input, cam, &[], session);
        draw_marquee(c, input.drag);
        return None;
    };

    if let BattleResponse::State {
        mission: Some(mission),
        ..
    } = state
    {
        art.update_waypoint_cues(lib, view, &mission.cues);
    }

    // Bridge shadows have darkened the water. Solid deck pixels and hulls
    // are still pending, so they occlude individual trail pixels naturally.
    decor.paint_crates(c, view);
    art.paint_wakes(c, view, &decks.scenery);
    art.paint_surface_trails(c, land, cam, snap.tick);
    art.paint_voxel_rounds(c, lib, view, fog.visible_rows(), true);
    art.paint_ground_effects(c, view);
    if let BattleResponse::State {
        descents: Some(drops),
        ..
    } = state
    {
        art.paint_descent_shadows(c, lib, land, cam, snap.tick, drops);
    }
    let cargo: &[CargoDto] = match state {
        BattleResponse::State { cargo, .. } => cargo.as_deref().unwrap_or_default(),
        BattleResponse::Error { .. } => &[],
    };
    if let Some(session) = session {
        // Designation lines need both visible poses.
        for (from, to) in session.designated_targets() {
            let Some(source) = crate::input::pose_by_id(poses, from) else {
                continue;
            };
            let Some(target) = crate::input::pose_by_id(poses, to) else {
                continue;
            };
            let shade = ((snap.tick.wrapping_mul(37) ^ from) & 63) as u8;
            let (w, h) = session.structure_size(to).unwrap_or((1, 1));
            let end_x = target.x + (w - h) * 15;
            let end_y = target.y + (w + h - 2) * 15 / 2;
            draw_line(
                c,
                source.x,
                source.y - 15,
                end_x,
                end_y,
                [255 - shade, shade, 0, 255],
            );
        }
    }
    let bodies = list.profile.as_ref().map(|_| web_time::Instant::now());
    masked::project(list, view, art, fog.visible_rows(), c.field_size());
    let shrouded = std::mem::take(&mut list.masked);
    let scene = &Scene {
        shrouded: &shrouded,
        ..*scene
    };
    let markers = draw_units(c, lib, art, fog, scene, view, &mut decks, list);
    if let (Some(p), Some(start)) = (&mut list.profile, bodies) {
        p.bodies += start.elapsed();
        p.drawn += markers.order.indices.len() as u64;
    }
    // Alpha sprites composite after the objects that receive their light.
    decor.draw_alpha_layer(c, view);
    if let Some(session) = session {
        art.paint_world_particles(c, lib, land, cam, session);
        art.paint_gas(c, lib, cam, session);
        art.paint_nuclear(c, lib, cam, session);
    }
    // At takeoff the exhaust covers the foot of the emerging rocket.
    art.paint_voxel_rounds(c, lib, view, fog.visible_rows(), false);
    art.paint_particles(c, land, cam, snap.tick);
    art.paint_rounds(c, view);
    // The thrown pieces are obscured by the hull blast until they clear it.
    art.paint_debris(c, lib, cam, false);
    let placement = match &input.mode {
        Mode::ChronoTarget { source, tick, .. } => Some((*source, *tick)),
        _ => None,
    };
    art.paint_chrono_source(c, lib, land, cam, placement, snap.tick);
    art.paint_combat(c, view);
    art.paint_grounded_canopies(c, poses, snap.tick);
    if let BattleResponse::State {
        descents: Some(drops),
        ..
    } = state
    {
        art.paint_descents(c, lib, land, cam, snap.tick, drops);
    }
    // The line pass blends against the current impact and casualty pixels.
    beams::sync_and_draw(c, land, cam, &snap, art);
    if let Some(s) = session {
        hazards::draw_charges(c, lib, art, &snap, poses, s);
    }
    art.paint_hidden(c, lib, snap.tick, markers.order.iter(), &decor.cover);
    Profile::timed(list.profile.as_mut().map(|p| &mut p.fog), || fog.apply(c));
    if let Some(s) = session {
        beams::draw_control_arcs(c, art, cam, poses, s, &markers.selected, snap.tick);
    }
    art.paint_top_effects(c, view);
    finish_world(c, &markers, art, cargo, session);
    if let Some(session) = session {
        ranges::draw(c, art, scene, &snap, session, range_frame);
        let armed = match &input.mode {
            Mode::Support(key) => session.support_preview(key),
            Mode::ChronoTarget { key, .. } => session.chrono_preview(key, true),
            _ => None,
        };
        if let Some((range, lines)) = armed
            && range > 0.0
            && (0..c.field_width()).contains(&input.hover.0)
            && (0..(c.h as i32)).contains(&input.hover.1)
            && let Some(hit) = land.pointer_cell(
                input.hover.0 + cam.0 - ORIGIN_X,
                input.hover.1 + cam.1 - ORIGIN_Y,
                session,
            )
        {
            let (wx, wy) = land.world_lifted(hit.xy.0, hit.xy.1, hit.lift);
            let center = (ORIGIN_X + wx - cam.0, ORIGIN_Y + wy - cam.1 - HALF_H);
            draw_chrono_range(
                c,
                center,
                range,
                lines,
                art.owner_light(SIDE_PLAYER, None),
                snap.tick,
            );
        }
    }
    draw_cursors(c, land, state, input, cam, snap.units, session);
    draw_marquee(c, input.drag);
    list.recycle(markers.order);
    list.status = markers.status;
    list.groups = markers.groups;
    let hover = markers.hover;
    list.masked = shrouded;
    hover
}

struct Snapshot<'a> {
    tick: u32,
    units: &'a [UnitDto],
    shots: &'a [ShotDto],
    impacts: &'a [ShotDto],
}

impl<'a> Snapshot<'a> {
    fn from(state: &'a BattleResponse) -> Option<Self> {
        match state {
            BattleResponse::State {
                tick,
                units,
                shots,
                impacts,
                ..
            } => Some(Self {
                tick: *tick,
                units: units.as_slice(),
                shots: shots.as_slice(),
                impacts: impacts.as_ref().map(|v| v.as_slice()).unwrap_or(&[]),
            }),
            BattleResponse::Error { .. } => None,
        }
    }
}

/// Height above the ground at which an object leaves the ground layer: two
/// levels. Magnetic fields cover everything below it.
const AIR_LAYER: u32 = 2 * 104;

/// Preserve input and control-group order. The usual sorted selection is borrowed.
fn selection_index(ids: &[u32]) -> Cow<'_, [u32]> {
    if ids.is_sorted() {
        Cow::Borrowed(ids)
    } else {
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        Cow::Owned(sorted)
    }
}

/// Only the current visibility-filtered snapshot contributes markers. Keep its
/// depth order through compositing, even when an elevated bar projects over fog.
struct UnitMark {
    at: (i32, i32),
    infantry: bool,
    rank: u8,
}

impl UnitMark {
    /// The visible roster and the viewer's intelligence determine rank disclosure.
    /// A temporary change of sprite never changes the owner's insignia.
    fn from_visible(
        session: &BattleSession,
        unit: &UnitDto,
        pose: &Pose,
    ) -> Option<(Self, Option<u32>)> {
        if unit.kind == KIND_BASE {
            return None;
        }
        let (rank, age) = session.rank_insignia(unit)?;
        let mark = Self {
            at: (pose.x, pose.y),
            infantry: unit.kind == KIND_INFANTRY,
            rank,
        };
        Some((mark, age))
    }
}

enum StatusMark {
    Rank(UnitMark),
    Wrench { center: (i32, i32), frame: usize },
}

struct UnitMarkers<'a> {
    status: Vec<StatusMark>,
    order: Order<'a>,
    selected: Cow<'a, [u32]>,
    groups: Vec<Option<u8>>,
    inspected: Option<u32>,
    hover: Option<u32>,
}

impl UnitMarkers<'_> {
    fn selection(&self, id: u32) -> (bool, Option<u8>) {
        match self.selected.binary_search(&id) {
            Ok(index) => (true, self.groups.get(index).copied().flatten()),
            Err(_) => (self.selected.is_empty() && self.inspected == Some(id), None),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_units<'a>(
    c: &mut Canvas,
    lib: &Library,
    art: &mut Art,
    fog: &Fog,
    scene: &Scene<'a>,
    view: &View<'_>,
    decks: &mut Decks<'_>,
    list: &mut DrawList,
) -> UnitMarkers<'a> {
    let &Scene {
        decor,
        input,
        poses,
        drawn,
        shrouded,
        ..
    } = scene;
    let View {
        land,
        session,
        cam,
        tick,
        light,
    } = *view;
    let units = Snapshot::from(scene.state).map_or(&[][..], |snap| snap.units);
    let (order, first_above) = list.sort(
        Roster {
            poses,
            units,
            shrouded,
        },
        art,
        c.field_size(),
        |unit| {
            !decks.is_empty()
                && session.is_some_and(|s| s.deck_elevation(unit.id, unit.x, unit.y) != 0)
        },
    );

    // Pass 0: BibShape under every body — infantry / vehicles always above pads.
    // Not used for hover, selection, HP pips, or hit tests. Delivery keeps pads.
    // Same building walk probes sparse factory deliveries for door sandwich plans.
    let mut door_plans = HashMap::new();
    let mut door_skip = HashSet::new();
    for (index, (pose, unit)) in order.iter().enumerate() {
        if unit.kind != KIND_BASE {
            continue;
        }
        let type_id = unit_type_id_ref(unit);
        let buildup = unit_buildup(session, unit);
        if !should_blit_building_bib(unit, type_id, true, buildup) {
            continue;
        }
        let damaged = art
            .building_damage(session, type_id, unit.hp, unit_hp_max(unit))
            .layers;
        if let Some((img, ox, oy)) =
            art.building_bib(lib, type_id, art.unit_owner(session, unit), damaged)
        {
            // Independent bib ox/oy from Art — same pose foot as the body.
            // Bib pads share the terrain exposure, without target-click highlight.
            let lift = i32::from(land.z_at(unit.x, unit.y)) * HALF_H;
            decks.scenery.blit_structure(
                c,
                img,
                (pose.x + ox, pose.y + oy),
                lift,
                light.body(land, unit, 0),
                255,
            );
        }
        if let Some(session) = session.filter(|_| !order.indices[index].shrouded()) {
            door::plan_factory_door(
                lib,
                art,
                door::DoorPlanCtx {
                    size: c.field_size(),
                    units,
                    poses,
                    unit,
                    type_id,
                    in_view: true,
                    buildup,
                    tick,
                    session,
                },
                &mut door_plans,
                &mut door_skip,
            );
        }
    }

    // Detached shadows are painted onto the surface, never on top of a body.
    art.paint_falling_shadows(c, land, cam, tick);
    paint_wrecks(c, lib, art, view, None);
    // Submerged hulls participate in pointer feedback only, below the bridge deck.
    art.paint_sinking(c, lib, view, &mut decks.scenery);
    // The floor under a unit. A hovercraft and an aircraft are drawn above it.
    let concealed = |key: crate::motion::PoseIndex| {
        if key.shrouded() {
            list.appearances[key.pose].as_ref()
        } else {
            None
        }
    };
    let floor = |unit: &UnitDto, mobile: Option<&MaskedMobile>| {
        if let Some(body) = mobile {
            return (body.floor * HALF_H + 52).div_euclid(104);
        }
        session
            .and_then(|s| s.surface_position(unit.id))
            .map_or_else(
                || i32::from(land.z_at(unit.x, unit.y)) * HALF_H,
                |(p, _)| (p[2] * HALF_H + 52).div_euclid(104),
            )
    };
    let attachments = &mut list.attachments;
    hazards::queue_attachments(attachments, lib, art, units, poses, view, c.field_size());
    let casts = order.iter().enumerate().filter(|&(index, (pose, unit))| {
        // The deck under a hovercraft is still to be painted. That shadow
        // waits for its owner.
        unit.air_height != 0 || (pose.shadow_drop > 0 && index < first_above)
    });
    for (index, (pose, unit)) in casts {
        if (unit.kind == KIND_INFANTRY || unit.side == SIDE_PLAYER)
            && session.is_some_and(|s| s.parachuting(unit.id))
        {
            continue;
        }
        let mobile = concealed(order.indices[index]);
        let caster = (unit, pose, floor(unit, mobile), mobile);
        paint_cast_shadow(c, lib, art, view, caster, &decks.scenery, attachments);
    }

    // Rear selection edges belong behind the building. The same predicate
    // also drives the visible front edges and the health strip in pass 2.
    let selected = selection_index(&input.selected);
    list.status.clear();
    groups::fill_selected_slots(&selected, &input.groups, &mut list.groups);
    let mut markers = UnitMarkers {
        status: std::mem::take(&mut list.status),
        order,
        groups: std::mem::take(&mut list.groups),
        selected,
        inspected: input.inspected,
        hover: None,
    };
    let order = &markers.order;
    // Non-interactive bodies share ground/deck depth. At equal depth the
    // living occupant covers a collapsing body at the same subcell.
    enum SurfaceBody<'a> {
        Disguise(rera21_match::battle::TerrainImage<'a>),
        Infantry(usize),
    }
    let mut terrain = Vec::new();
    if let Some(session) = session {
        for form in session.terrain_images() {
            let (x, y) = world_to_screen(cam, land.world_lifted(form.x, form.y, form.lift));
            if near_view_with_pad(x, y, UNIT_VIEW_PAD, c.field_size()) {
                terrain.push(((form.lift != 0, y, x), SurfaceBody::Disguise(form)));
            }
        }
    }
    for (index, upper, world) in art.infantry_bodies() {
        let (x, y) = world_to_screen(cam, world);
        if near_view_with_pad(x, y, UNIT_VIEW_PAD, c.field_size()) {
            terrain.push(((upper, y, x), SurfaceBody::Infantry(index)));
        }
    }
    let paint_body = |c: &mut Canvas, art: &mut Art, body, at| match body {
        SurfaceBody::Disguise(form) => {
            decor.paint_disguise(c, view, form, at, 255);
        }
        SurfaceBody::Infantry(i) => art.paint_infantry_body(c, i, at, view),
    };
    terrain.sort_unstable_by_key(|(key, _)| *key);
    let mut terrain = terrain.into_iter().peekable();
    let mut walls = std::mem::take(&mut decks.scenery);
    let mut hover = HoverPick::new(input, c.field_size());
    if let (Some((x, y)), Some(session)) = (hover.point, session) {
        let (wx, wy) = crate::game::screen_to_world(cam, x, y);
        hover.surface = land.pointer_cell(wx, wy, session);
    }
    let mut air_pending = true;
    let paint_fields = |c: &mut Canvas, walls: &crate::canvas::depth::Walls, decks: &Decks<'_>| {
        if let Some(session) = session {
            let cover = |row, first, lift, hidden: &mut [bool]| {
                walls.cover_plane(row, first, lift, hidden);
                decks.cover_plane(row, first, lift, hidden);
            };
            // Refract floating objects on the surface, with raised structures
            // and bridge decks occluding the submerged wave.
            sonic::draw(c, cam, fog, session.sonic_waves(), cover);
            magnetic::draw(c, cam, fog, session.magnetic_fields(), cover);
        }
    };
    let mut fields_pending = true;
    let mut mobile_raster = std::mem::take(&mut art.mobile_raster);
    for (index, (pose, unit)) in order.iter().enumerate() {
        let key = (index >= first_above, pose.y, pose.x);
        while let Some(((upper, y, x), form)) =
            terrain.next_if(|(k, _)| unit.air_height != 0 || *k <= key)
        {
            if !decks.is_empty()
                && decks.paint_before(c, if upper { i32::MAX } else { y }, hover.point)
            {
                hover.front = None;
            }
            paint_body(c, art, form, (x, y));
        }
        if !decks.is_empty() {
            let cutoff = if index >= first_above {
                i32::MAX
            } else {
                pose.y
            };
            if decks.paint_before(c, cutoff, hover.point) {
                hover.front = None;
            }
        }
        // Air bursts sit behind the flying bodies, including a surviving
        // target. The last victim can already be absent from this snapshot.
        if air_pending && unit.air_height != 0 {
            attachments.paint(c, art, &walls);
            art.paint_air_impacts(c, view);
            air_pending = false;
        }
        if fields_pending && unit.air_height >= AIR_LAYER {
            paint_fields(c, &walls, decks);
            fields_pending = false;
        }
        let masked = order.indices[index].shrouded();
        let mobile = concealed(order.indices[index]);
        let mut flash = pose.flash_q8;
        let descending = unit.air_height != 0 && session.is_some_and(|s| s.parachuting(unit.id));
        if !masked
            && !(descending && unit.side == SIDE_PLAYER)
            && let Some((mark, age)) = session.and_then(|s| UnitMark::from_visible(s, unit, pose))
        {
            flash = flash.max(art.pips.highlight(age));
            markers.status.push(StatusMark::Rank(mark));
        }
        // Product already painted between factory door layers (any depth order).
        if door_skip.contains(&unit.id) {
            continue;
        }

        // The descent pass owns this passenger's body and shadow. Retain
        // the projected hit target without painting a second flying sprite.
        if descending && (unit.kind == KIND_INFANTRY || unit.side == SIDE_PLAYER) {
            hover.ground_from(index, order, (1, 1), (pose.x, pose.y));
            continue;
        }

        // A parked tank is composited between the rear and front walls.
        // Keep its own picking and selection; never stamp a second hull above the wall.
        if unit.kind == KIND_VEHICLE && session.is_some_and(|s| s.vehicle_between_walls(unit.id)) {
            if let Some((x, y)) = hover.point
                && let Some(score) = crate::input::body_hit(drawn.anchor(pose, cam), x, y)
            {
                hover.rank_ground(index, order, score);
            }
            continue;
        }

        let mask = session
            .filter(|_| unit.kind == KIND_VEHICLE)
            .and_then(|s| s.camouflage(unit.id));
        if let Some(rera21_match::battle::Camouflage {
            terrain: Some(type_id),
            opacity,
        }) = mask
        {
            let lift = session.map_or(0, |s| s.deck_elevation(unit.id, unit.x, unit.y));
            let form = rera21_match::battle::TerrainImage {
                x: unit.x,
                y: unit.y,
                lift,
                type_id,
            };
            if decor.paint_disguise(c, view, form, (pose.x, pose.y), opacity) {
                if hover.point.is_some() {
                    hover.ground_from(index, order, (1, 1), drawn.anchor(pose, cam));
                }
                continue;
            }
        }

        if index >= first_above && unit.air_height == 0 && pose.shadow_drop > 0 {
            let caster = (unit, pose, floor(unit, mobile), mobile);
            paint_cast_shadow(c, lib, art, view, caster, &walls, attachments);
        }

        let type_id = unit_type_id_ref(unit);
        let mut drew = false;
        if unit.kind == KIND_BASE {
            if !masked && markers.selection(unit.id).0 {
                let shape = art.building_shape(type_id);
                art.pips.draw_building_rear(c, (pose.x, pose.y), shape);
            }
            if let Some(&plan) = door_plans.get(&unit.id)
                && !type_id.is_empty()
                && !is_synthetic(type_id)
            {
                drew = door::blit_factory_door_sandwich(
                    c,
                    lib,
                    art,
                    &mut walls,
                    door::DoorBlit {
                        view,
                        units,
                        poses,
                        factory: unit,
                        factory_pose: pose,
                        type_id,
                        plan,
                    },
                );
            }
        }
        if !drew && !type_id.is_empty() && !is_synthetic(type_id) {
            let size = if unit.kind == KIND_BASE && hover.point.is_some() {
                session
                    .and_then(|s| s.structure_size(unit.id))
                    .unwrap_or_else(|| {
                        let (w, h, _) = art.building_shape(type_id);
                        (w, h)
                    })
            } else {
                (1, 1)
            };
            let curtain = session.and_then(|s| s.curtain_tint(unit.id));
            let designation = if let Some((force, _)) = curtain {
                art.curtain_color(force)
            } else if session.is_some_and(|s| s.is_berserk(unit.id)) {
                art.berserk_color()
            } else {
                session
                    .filter(|s| s.designated_targets().any(|(_, target)| target == unit.id))
                    .and_then(|_| art.designation_color())
            };
            let uniform = infantry_uniform(session, unit);
            if let Some((img, ox, oy)) =
                unit_sprite(lib, art, view, poses, unit, pose, (uniform, mobile))
            {
                let (left, top) = (pose.x + ox, pose.y + oy);
                let (w, h) = (img.w as i32, img.h as i32);
                if masked
                    && crate::decor::shrouded(fog.visible_rows(), left, top, w, h, c.field_width())
                {
                    continue;
                }
                let mut shade = false;
                let on_ground = index < first_above && unit.kind != KIND_BASE;
                // The pose of a hovercraft or an aircraft includes its height.
                // The place below it on the ground decides what covers it.
                let lift = if unit.kind == KIND_BASE {
                    0
                } else {
                    floor(unit, mobile) + pose.shadow_drop
                };
                let mut visible = if on_ground && decks.has_spans() {
                    // The lighting transition follows the world position.
                    // Reversing a rounded screen point can lose a cell at the
                    // edge of a bridge. Art clipping still uses the drawn pose.
                    let cell = decks.ground_cell((pose.x, pose.y), lift);
                    if let Some(s) = session
                        && let Some((x, y)) =
                            s.surface_position(unit.id).and_then(under_bridge_cell)
                    {
                        shade = s.bridge_shadow_at(x, y);
                    }
                    decks.vehicle(img, (pose.x + ox, pose.y + oy), pose.y, lift, || {
                        cell.is_some_and(|(x, y)| {
                            session.is_some_and(|s| s.split_bridge_model(unit.id, x, y))
                                && !land.faces_bridge_column(x, y)
                        })
                    })
                } else {
                    Cow::Borrowed(img)
                };
                let at = (pose.x + ox, pose.y + oy);
                if unit.kind != KIND_BASE {
                    walls.clip(&mut visible, at, pose.y, || {
                        ground_depth_lift(unit.kind, lift)
                    });
                }
                if !masked {
                    // A ground sprite may extend far outside its selectable cells.
                    // Flying objects also have a body above the surface, which
                    // the pointer finds behind a structure as well.
                    if unit.air_height != 0 {
                        hover.body(index, pose, unit, (img, ox, oy));
                    }
                    if hover.point.is_some() {
                        let anchor = if unit.air_height == 0
                            && matches!(unit.kind, KIND_VEHICLE | KIND_INFANTRY)
                        {
                            drawn.anchor(pose, cam)
                        } else {
                            (pose.x, pose.y)
                        };
                        hover.ground_from(index, order, size, anchor);
                    }
                }
                let original = matches!(visible, Cow::Borrowed(_));
                let img = visible.as_ref();
                // Sprite already embeds soft shadow + real shape for SHP/VXL.
                // Target-click flash lights body pixels only (shadows untouched).
                let mut opacity = mask.map_or(255, |m| m.opacity);
                if let Some(form) = uniform {
                    opacity = form.opacity;
                }
                if matches!(unit.kind, KIND_VEHICLE | KIND_INFANTRY)
                    && let Some(s) = session
                {
                    opacity = opacity.min(s.mobile_opacity(unit.id));
                }
                let opacity = if session.is_some_and(|s| s.in_chrono_transition(unit.id)) {
                    opacity.div_ceil(2)
                } else {
                    opacity
                };
                let mut gain = light.body_in_shade(land, unit, flash, shade);
                if unit.kind == KIND_VEHICLE
                    && let Some(dim) = session.and_then(|s| s.inactive_brightness(unit.id))
                {
                    gain.modulate(dim);
                }
                if let Some((_, intensity)) = curtain {
                    gain.modulate(intensity);
                }
                gain.designation = designation.filter(|mask| *mask != [0; 3]);
                if unit.kind == KIND_BASE {
                    let lift = i32::from(land.z_at(unit.x, unit.y)) * HALF_H;
                    walls.begin_structure();
                    walls.blit_structure(c, img, at, lift, gain, opacity);
                    walls.register(img, at, lift);
                } else if original {
                    c.blit_mobile(img, at, gain, opacity, &mut mobile_raster);
                } else {
                    c.blit_faded(img, at.0, at.1, gain, opacity);
                }
                if unit.kind == KIND_VEHICLE
                    && let Some(grip) = session.and_then(|s| s.grapple_pose(unit.id))
                {
                    art.paint_grapple(c, lib, view, unit, pose, grip);
                }
                if unit.kind == KIND_VEHICLE
                    && let Some(time) = session.and_then(|s| s.harvest_animation(unit.id))
                {
                    let (face, yaw) = unit_body_facing(session, unit, pose, mobile);
                    let yaw = yaw.unwrap_or_else(|| u16::from((8 - face % 8) % 8) * 45 * 32);
                    art.draw_harvest(c, (pose.x, pose.y), (unit.x, unit.y), yaw, time);
                }
                drew = true;
            } else {
                // A map can reference scenery with no sprite in this theater.
                // Keep diagnostics off the battlefield.
                note_missing(type_id);
            }
        }

        if drew
            && unit.kind == KIND_BASE
            && let Some(game) = session
            && unit_buildup(session, unit).is_none()
        {
            art.paint_damage_fires(c, lib, unit, view, (pose.x, pose.y));
            if game.repairing_structure(unit.id) && !masked {
                // The marker belongs to the north corner of the anchor cell.
                markers.status.push(StatusMark::Wrench {
                    center: (pose.x, pose.y - crate::art::BUILDING_TOP_DY),
                    frame: crate::pips::wrench_frame(tick, art.animation_speed),
                });
            }
        }
    }

    for ((upper, y, x), form) in terrain {
        if !decks.is_empty() && decks.paint_before(c, if upper { i32::MAX } else { y }, hover.point)
        {
            hover.front = None;
        }
        paint_body(c, art, form, (x, y));
    }
    if decks.paint_before(c, i32::MAX, hover.point) {
        hover.front = None;
    }
    if air_pending {
        attachments.paint(c, art, &walls);
        art.paint_air_impacts(c, view);
    }
    art.mobile_raster = mobile_raster;
    art.paint_debris(c, lib, cam, true);
    art.paint_behind_wrecks(c, view, &walls);
    paint_wrecks(c, lib, art, view, Some(&walls));
    if fields_pending {
        paint_fields(c, &walls, decks);
    }
    decor.keep_shade(walls.shade);
    markers.hover = hover.resolve(order, &door_plans, &door_skip, |pose, unit, (x, y)| {
        let tid = unit_type_id_ref(unit);
        let uniform = infantry_uniform(session, unit);
        !tid.is_empty()
            && !is_synthetic(tid)
            && unit_sprite(lib, art, view, poses, unit, pose, (uniform, None))
                .is_some_and(|(img, ox, oy)| sprite_body_hit(img, ox, oy, pose.x, pose.y, x, y))
    });
    markers
}

/// Paint the bodies against the structures around them, or without
/// `structures` only their shadows.
fn paint_wrecks(
    c: &mut Canvas,
    lib: &Library,
    art: &mut Art,
    view: &View<'_>,
    structures: Option<&crate::canvas::depth::Walls>,
) {
    let shadow = structures.is_none();
    let tick = view.tick;
    let Some(session) = view.session else { return };
    for (body, tid) in session.visible_wrecks() {
        let [x, y, z] = body.position;
        let lift = if shadow { body.floor } else { z };
        let world = crate::motion::project_leptons(x.into(), y.into(), lift.into());
        let at = view.on_canvas(world);
        if !unit_near_view(at.0, at.1, c.field_size()) {
            continue;
        }
        let mut incline = crate::art::Incline::default();
        if body.aircraft || art.tilts_in_fall(tid) {
            incline = incline
                .with_roll(-body.roll_mrad)
                .with_pitch(body.pitch_mrad);
        }
        let pose = SpritePose {
            kind: KIND_VEHICLE,
            owner: art.owner_for_slot(body.side, body.house),
            facing: crate::motion::map_facing_from_yaw32(body.yaw),
            frame: tick,
            chassis_yaw32: Some(body.yaw),
            turret_yaw32: body.turret,
            turret_model: 0,
            incline: if body.aircraft {
                incline.airborne()
            } else {
                incline
            },
            panicked: false,
            stance: None,
            idle: None,
        };
        if let Some((image, ox, oy)) =
            art.flight_sprite(lib, tid, Playback::of(tick, body.id), pose, None, shadow)
        {
            if shadow {
                c.blit(image, at.0 + ox, at.1 + oy);
            } else {
                let cell = (
                    (x + 128).div_euclid(256),
                    (y + 128).div_euclid(256),
                    (body.floor / 104).clamp(0, 255) as u8,
                );
                let mut visible = Cow::Borrowed(image);
                if body.aircraft
                    && let Some(walls) = structures
                {
                    walls.clip(&mut visible, (at.0 + ox, at.1 + oy), at.1, || {
                        crate::motion::height_pixels(z.into())
                    });
                }
                c.blit_gain(
                    &visible,
                    at.0 + ox,
                    at.1 + oy,
                    view.light.falling_vehicle(cell, body.aircraft),
                );
            }
        }
    }
}

fn finish_world(
    c: &mut Canvas,
    markers: &UnitMarkers<'_>,
    art: &Art,
    cargo: &[CargoDto],
    session: Option<&BattleSession>,
) {
    for mark in &markers.status {
        match mark {
            StatusMark::Rank(mark) => art.pips.draw_rank(c, mark.at, mark.infantry, mark.rank),
            StatusMark::Wrench { center, frame } => art.pips.draw_wrench(c, *center, *frame),
        }
    }
    if markers.selected.is_empty() && markers.inspected.is_none() && markers.hover.is_none() {
        return;
    }
    let mut badges = groups::Badges::default();
    for (index, (pose, unit)) in markers.order.iter().enumerate() {
        if markers.order.indices[index].shrouded() {
            continue;
        }
        let (selected, slot) = markers.selection(unit.id);
        if !should_show_pips(selected, markers.hover, unit.id) {
            continue;
        }
        let health = (unit.hp, unit_hp_max(unit));
        if unit.kind == KIND_BASE {
            let shape = art.building_shape(unit_type_id_ref(unit));
            art.pips
                .draw_building(c, (pose.x, pose.y), shape, health, selected);
            if let Some(session) = session {
                art.pips
                    .draw_garrison(c, (pose.x, pose.y), shape, unit, cargo, session);
            }
        } else {
            let badge = slot
                .filter(|_| unit.player_commands() && !unit.sortie)
                .and_then(|number| badges.image(number, art.group_color(session, unit)?));
            art.pips.draw_unit(
                c,
                (pose.x, pose.y),
                unit.kind,
                unit_type_id_ref(unit),
                health,
                selected,
                badge,
            );
            if let Some((organic, dim)) = session.and_then(|s| s.repair_indicator(unit)) {
                art.pips.draw_repair(
                    c,
                    (pose.x, pose.y),
                    unit.kind == KIND_INFANTRY,
                    organic,
                    dim,
                );
            }
            if let (KIND_VEHICLE, Some(session)) = (unit.kind, session) {
                art.pips
                    .draw_capacity(c, (pose.x, pose.y), unit, cargo, session);
            }
        }
    }
}

/// Infantry / vehicle: fixed [`UNIT_VIEW_PAD`]. Buildings expand by foundation.
fn unit_in_view(unit: &UnitDto, x: i32, y: i32, art: &Art, size: (i32, i32)) -> bool {
    if unit.kind != KIND_BASE {
        return unit_near_view(x, y, size)
            || (unit.air_height > 0 && unit_near_view(x, y + air_lift(unit.air_height), size));
    }
    let (fw, fh, height) = art.building_shape(unit_type_id_ref(unit));
    near_view_with_pad(x, y, building_view_pad(fw, fh, height), size)
}

/// Exclude only directions that late vertical corrections cannot bring
/// into view. The exact test follows corrections to the floor and shadow.
pub(crate) fn may_draw_mobile(x: i32, y: i32, height: u32, width: i32) -> bool {
    (-UNIT_VIEW_PAD..=width + UNIT_VIEW_PAD).contains(&x)
        && (y >= -UNIT_VIEW_PAD || (height > 0 && y + air_lift(height) >= -UNIT_VIEW_PAD))
}

pub(crate) fn unit_near_view(x: i32, y: i32, size: (i32, i32)) -> bool {
    near_view_with_pad(x, y, UNIT_VIEW_PAD, size)
}

fn near_view_with_pad(x: i32, y: i32, pad: i32, size: (i32, i32)) -> bool {
    if in_battlefield(x, y, size) {
        return true;
    }
    // Still allow near-edge sprites whose foot is slightly off-map.
    let pad = pad.max(0);
    (-pad..=size.0 + pad).contains(&x) && (-pad..=size.1 + pad).contains(&y)
}

/// Conservative screen AABB from first-cell foot → selection chrome / roof / pips.
fn building_view_pad(fw: i32, fh: i32, height: i32) -> i32 {
    let fw = fw.max(1);
    let fh = fh.max(1);
    let height = height.max(0);
    let span_x = (fw + fh).saturating_mul(HALF_W);
    let span_y = (fw + fh)
        .saturating_mul(HALF_H)
        .saturating_add(height.saturating_mul(HALF_H))
        .saturating_add(HALF_H);
    UNIT_VIEW_PAD.saturating_add(span_x.max(span_y))
}

/// Apply the infantry body's depth offset before upright row quantisation.
/// The exclusive crop bottom already includes the one-row ground offset.
/// Screen position, cast shadows and pointer anchors stay on the surface.
fn ground_depth_lift(kind: u8, surface: i32) -> i32 {
    const INFANTRY_BODY_BIAS: i32 = 10;
    if kind == KIND_INFANTRY {
        surface + crate::art::SHP_BODY_BIAS + INFANTRY_BODY_BIAS
    } else {
        surface
    }
}

fn should_show_pips(selected: bool, hover_id: Option<u32>, unit_id: u32) -> bool {
    selected || hover_id == Some(unit_id)
}

fn hoverable_body(unit: &UnitDto) -> bool {
    hoverable_unit(unit) && !unit.sortie
}

struct HoverPick {
    surface: Option<crate::terrain::SurfaceCell>,
    point: Option<(i32, i32)>,
    front: Option<usize>,
    score: Option<u32>,
}

impl HoverPick {
    fn new(input: &Input, size: (i32, i32)) -> Self {
        let (x, y) = input.hover;
        Self {
            surface: None,
            point: (input.drag.is_none()
                && in_battlefield(x, y, size)
                && !matches!(input.mode, Mode::Support(_) | Mode::ChronoTarget { .. }))
            .then_some((x, y)),
            front: None,
            score: None,
        }
    }

    /// Ground targets share the input scan's distance and stable snapshot
    /// order. Only compare visible candidates on the current side of a deck
    /// occlusion. Flying bodies and factory doors still use their own depth.
    fn ground_from(
        &mut self,
        index: usize,
        order: &Order<'_>,
        size: (i32, i32),
        anchor: (i32, i32),
    ) {
        let Some((x, y)) = self.point else { return };
        let pose = order.at(index).0;
        let Some(score) = crate::input::ground_hit_from(pose, anchor, x, y, size, self.surface)
        else {
            return;
        };
        self.rank_ground(index, order, score);
    }

    fn rank_ground(&mut self, index: usize, order: &Order<'_>, score: u32) {
        let unit = order.at(index).1;
        if order.indices[index].shrouded() || !hoverable_body(unit) {
            return;
        }
        if let (Some(last), Some(prior)) = (self.front, self.score) {
            let other = order.at(last).1;
            if unit.air_height == 0
                && other.air_height == 0
                && (prior, other.id) <= (score, unit.id)
            {
                return;
            }
        }
        self.front = Some(index);
        self.score = Some(score);
    }

    /// Bodies are drawn back to front. Keep only the latest opaque hit while
    /// the exact image used for this frame is borrowed, before cache evictions.
    fn body(&mut self, index: usize, pose: &Pose, unit: &UnitDto, sprite: (&Image, i32, i32)) {
        let Some((x, y)) = self.point else {
            return;
        };
        let (img, ox, oy) = sprite;
        if hoverable_body(unit) && sprite_body_hit(img, ox, oy, pose.x, pose.y, x, y) {
            self.front = Some(index);
            self.score = None;
        }
    }

    /// Products are painted between door layers at the factory's depth, but
    /// picked at their own depth. Only query special sprites in front of the
    /// best ordinary hit, in the original front-to-back picking order.
    fn resolve(
        self,
        order: &Order<'_>,
        door_plans: &HashMap<u32, door::DoorPlan>,
        door_skip: &HashSet<u32>,
        mut door_hit: impl FnMut(&Pose, &UnitDto, (i32, i32)) -> bool,
    ) -> Option<u32> {
        let point = self.point?;
        if !door_plans.is_empty() {
            let first = self.front.map_or(0, |i| i + 1);
            for index in (first..order.indices.len()).rev() {
                let (pose, unit) = order.at(index);
                let product = door_skip.contains(&unit.id);
                if !(product || door_plans.contains_key(&unit.id)) || !hoverable_body(unit) {
                    continue;
                }
                let mut pose = *pose;
                if product {
                    pose.facing = door::FACTORY_EXIT_FACING;
                }
                if door_hit(&pose, unit, point) {
                    return Some(unit.id);
                }
            }
        }
        self.front
            .filter(|&i| !order.indices[i].shrouded())
            .map(|i| order.at(i).1.id)
    }
}

/// Read the same absolute yaw for a visible mobile or stationary turret.
fn unit_turret_yaw(session: Option<&BattleSession>, unit: &UnitDto) -> Option<u16> {
    if !matches!(unit.kind, KIND_VEHICLE | KIND_BASE) {
        return None;
    }
    session.and_then(|s| s.turret_yaw32(unit.id))
}

/// Body facing + optional VXL chassis yaw for draw/hover (one session query).
///
/// Vehicle drive turns start while the unit still occupies the previous cell.
/// Infantry walk sequences follow displacement unless a script directs them.
/// In flight the gunner can face an enemy while moving in another direction.
fn unit_body_facing(
    session: Option<&BattleSession>,
    unit: &UnitDto,
    pose: &Pose,
    mobile: Option<&MaskedMobile>,
) -> (u8, Option<u16>) {
    if let Some(image) = mobile {
        if unit.kind == KIND_INFANTRY && unit.air_height != 0 {
            return (image.yaw.map_or(pose.facing, flying_infantry_facing), None);
        }
        return resolve_body_facing(unit.kind, pose.facing, image.yaw);
    }
    if unit.kind == KIND_INFANTRY && unit.air_height != 0 {
        let facing = session
            .and_then(|s| s.body_yaw32(unit.id))
            .map(flying_infantry_facing)
            .unwrap_or(pose.facing);
        return (facing, None);
    }
    resolve_body_facing(
        unit.kind,
        pose.facing,
        session.and_then(|s| {
            if unit.kind == KIND_VEHICLE {
                s.render_body_yaw32(unit.id)
            } else if unit.kind == KIND_INFANTRY {
                s.infantry_body_yaw32(unit.id)
            } else {
                None
            }
        }),
    )
}

/// Flight first rounds clockwise to a 32-way heading. Each set of four
/// headings then selects one row of the infantry action.
pub(crate) fn flying_infantry_facing(yaw32: u16) -> u8 {
    let clockwise = 11_520 - yaw32 % 11_520;
    let heading = (clockwise + 180) / 360;
    ((heading + 2) / 4 % 8) as u8
}

/// Return the SHP octant and optional visibility-filtered VXL chassis angle.
fn resolve_body_facing(
    kind: u8,
    pose_facing: u8,
    scripted_yaw32: Option<u16>,
) -> (u8, Option<u16>) {
    if kind != KIND_INFANTRY && kind != KIND_VEHICLE {
        return (pose_facing, None);
    }
    match scripted_yaw32 {
        Some(yaw) => {
            let facing = crate::motion::map_facing_from_yaw32(yaw);
            let chassis = if kind == KIND_VEHICLE {
                Some(yaw)
            } else {
                // Infantry stay on SHP eight-way remap; no continuous chassis slot.
                None
            };
            (facing, chassis)
        }
        None => (pose_facing, None),
    }
}

/// Visible building body age and cycle length; `None` when ready / hidden.
fn unit_buildup(session: Option<&BattleSession>, unit: &UnitDto) -> Option<(u32, u32)> {
    if unit.kind != KIND_BASE {
        return None;
    }
    session.and_then(|s| s.buildup_animation(unit.id))
}

/// Living ready building may paint BibShape. Buildup hides it; delivery does not.
/// Pads never feed hover / selection / HP / hit paths.
fn should_blit_building_bib(
    unit: &UnitDto,
    type_id: &str,
    in_view: bool,
    buildup: Option<(u32, u32)>,
) -> bool {
    unit.kind == KIND_BASE
        && unit.hp > 0
        && in_view
        && !type_id.is_empty()
        && !is_synthetic(type_id)
        && buildup.is_none()
}

/// Borrow the same type identifier for every drawing pass.
fn unit_type_id_ref(unit: &UnitDto) -> &str {
    unit.type_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("")
}

/// Args forwarded to `Art::building_bib` when the underlay pass accepts this unit.
#[cfg(test)]
fn building_bib_args<'a>(
    unit: &UnitDto,
    type_id: &'a str,
    in_view: bool,
    buildup: Option<(u32, u32)>,
    damaged: bool,
) -> Option<(&'a str, u8, bool)> {
    if !should_blit_building_bib(unit, type_id, in_view, buildup) {
        return None;
    }
    Some((type_id, unit.side, damaged))
}

/// Building-factory delivery elapsed sim ticks (`0` = ProductionAnim start); `None` = Idle.
fn unit_delivery_elapsed(session: Option<&BattleSession>, unit: &UnitDto) -> Option<u32> {
    if unit.kind != KIND_BASE {
        return None;
    }
    session.and_then(|s| s.building_delivery_elapsed(unit.id))
}

/// Body, shadow and picking sample the same action without advancing it.
/// The combat facing can differ from the direction of travel.
fn infantry_windup(
    lib: &Library,
    art: &mut Art,
    session: Option<&BattleSession>,
    unit: &UnitDto,
    fallback: u8,
    stance: Option<InfantryStance>,
    mobile: Option<&MaskedMobile>,
) -> Option<usize> {
    if unit.kind != KIND_INFANTRY {
        return None;
    }
    if let Some(image) = mobile {
        let (moving, phase) = image.flying?;
        let facing = image.yaw.map_or(fallback, flying_infantry_facing);
        return art.infantry_flight_frame(lib, unit_type_id_ref(unit), facing, moving, phase);
    }
    let session = session?;
    let stage = session.infantry_fire_pose(unit.id);
    let motion = if stage.is_none() {
        session.flight_infantry_pose(unit.id)
    } else {
        None
    };
    if stage.is_none() && motion.is_none() {
        if unit.air_height > 0 || stance.is_some_and(|s| s.deployed) {
            return None;
        }
        // A cheer runs to its end, also while the soldier walks.
        let age = session.cheer_age(unit.id)?;
        return art.infantry_cheer_frame(lib, unit_type_id_ref(unit), fallback, age);
    }
    let facing = session
        .body_yaw32(unit.id)
        .map(|yaw| {
            if stance.is_some_and(|s| s.deployed) {
                crate::motion::map_facing_from_yaw32(yaw)
            } else {
                flying_infantry_facing(yaw)
            }
        })
        .unwrap_or(fallback);
    if let Some(stage) = stage {
        art.infantry_windup_frame(lib, unit_type_id_ref(unit), facing, stage, stance)
    } else {
        let (moving, phase) = motion?;
        art.infantry_flight_frame(lib, unit_type_id_ref(unit), facing, moving, phase)
    }
}

fn flight_pose(
    art: &Art,
    session: Option<&BattleSession>,
    unit: &UnitDto,
    pose: &Pose,
    mobile: Option<&MaskedMobile>,
) -> SpritePose {
    let (facing, chassis_yaw32) = unit_body_facing(session, unit, pose, mobile);
    SpritePose {
        kind: unit.kind,
        owner: art.unit_owner(session, unit),
        facing,
        frame: pose.frame,
        turret_yaw32: unit_turret_yaw(session, unit),
        turret_model: 0,
        chassis_yaw32,
        incline: Default::default(),
        panicked: false,
        stance: None,
        idle: None,
    }
}

/// Paint the detached shadow of a unit above the surface at the spot below it.
fn paint_cast_shadow(
    c: &mut Canvas,
    lib: &Library,
    art: &mut Art,
    view: &View<'_>,
    (unit, pose, floor, mobile): (&UnitDto, &Pose, i32, Option<&MaskedMobile>),
    walls: &crate::canvas::depth::Walls,
    attachments: &mut crate::art::AttachmentLayer,
) {
    let sprite = flight_pose(art, view.session, unit, pose, mobile);
    let windup = infantry_windup(lib, art, view.session, unit, pose.facing, None, mobile);
    let Some((img, ox, oy)) = art.flight_sprite(
        lib,
        unit_type_id_ref(unit),
        Playback::of(view.tick, unit.id),
        sprite,
        windup,
        true,
    ) else {
        return;
    };
    let foot = pose.y + pose.shadow_drop;
    let at = (pose.x + ox, foot + oy);
    let mut visible = Cow::Borrowed(img);
    walls.clip_cast(&mut visible, at, foot, floor + pose.shadow_drop);
    attachments.cast(&visible, at);
    c.blit(&visible, at.0, at.1);
}

fn infantry_uniform<'a>(
    session: Option<&'a BattleSession>,
    unit: &UnitDto,
) -> Option<rera21_match::battle::InfantryUniform<'a>> {
    session
        .filter(|_| unit.kind == KIND_INFANTRY)?
        .infantry_uniform(unit.id, unit.side)
}

/// Infantry/vehicle via `Art::sprite`; buildings via multilayer `building_sprite`.
/// Ground war-factory vehicle delivery uses the front door layer for hover hits
/// so opaque picks match the top painted door sandwich (body/Idle hidden).
fn unit_sprite<'a>(
    lib: &Library,
    art: &'a mut Art,
    view: &View<'_>,
    poses: &[Pose],
    unit: &UnitDto,
    pose: &Pose,
    (uniform, mobile): (
        Option<rera21_match::battle::InfantryUniform<'_>>,
        Option<&MaskedMobile>,
    ),
) -> Option<(&'a Image, i32, i32)> {
    let View { session, tick, .. } = *view;
    let type_id = unit_type_id_ref(unit);
    if unit.kind == KIND_BASE {
        let owner = art.unit_owner(session, unit);
        let buildup = unit_buildup(session, unit);
        let damage = art.building_damage(session, type_id, unit.hp, unit_hp_max(unit));
        if buildup.is_none()
            && let Some((_, elapsed)) = door::unit_factory_delivery(session, unit)
        {
            let roof = session.is_some_and(|s| s.factory_roof_open(unit.id));
            if let Some(elapsed) = door::door_age(roof, elapsed) {
                let clock = Playback::of(tick, unit.id);
                let door = DoorPose {
                    elapsed,
                    damaged: damage.layers,
                    roof,
                };
                if art
                    .factory_door(lib, type_id, owner, clock, door, true)
                    .is_some()
                {
                    return art.factory_door(lib, type_id, owner, clock, door, true);
                }
            }
        }
        // Construction-yard ProductionAnim path — unchanged when doors unavailable.
        let delivery = unit_delivery_elapsed(session, unit);
        return art.building_sprite(
            lib,
            type_id,
            owner,
            Playback::of(tick, unit.id),
            StructurePose {
                buildup,
                initial_layers: buildup.is_some()
                    && session.and_then(|s| s.initial_layers_at(unit.id)).is_some(),
                gate: session.and_then(|s| s.gate_position(unit.id)),
                damage,
                occupied: pose.occupied,
                // Delivered ore is converted straight to credits at the berth.
                stored: None,
                delivery,
                mount: session
                    .and_then(|s| s.turret_pose(unit.id))
                    .map(|(yaw, age)| (unit.id, yaw, age)),
                head: session.and_then(|s| s.prism_head(unit.id)),
                facility: session.and_then(|s| {
                    let facility = s.facility_pose(unit.id)?;
                    let delta = match facility {
                        rera21_match::battle::FacilityPose::Berth {
                            departing: Some(id),
                            ..
                        } => {
                            let vehicle = crate::input::pose_by_id(poses, id)?;
                            let (w, h) = s.structure_size(unit.id)?;
                            let (cx, cy) = crate::input::building_art_center(pose, w, h);
                            (vehicle.x - cx, vehicle.y - cy)
                        }
                        _ => (0, 0),
                    };
                    Some((facility, delta))
                }),
            },
        );
    }
    let type_id = uniform.map_or(type_id, |form| form.type_id);
    let stance = if unit.air_height == 0 {
        unit_infantry_stance(session, unit)
    } else {
        None
    };
    let windup = infantry_windup(lib, art, session, unit, pose.facing, stance, mobile);
    let rotor = if unit.kind == KIND_VEHICLE {
        session.and_then(|s| s.rotor_pose(unit.id))
    } else {
        None
    };
    if unit.air_height > 0 {
        let body_tick = rotor.map_or(tick, |(frame, _)| frame);
        return art.flight_sprite(
            lib,
            type_id,
            Playback::of(body_tick, unit.id),
            flight_pose(art, session, unit, pose, mobile),
            windup,
            false,
        );
    }
    if let Some((frame, phase)) = rotor {
        let mut body = flight_pose(art, session, unit, pose, mobile);
        // Ground VXL reserves zero for an idle pose. Motion cels are one-based.
        body.frame = frame.saturating_add(1);
        return match phase {
            Some(state) => art.landed_sprite(lib, type_id, body, state),
            None => art.sprite_pose(lib, type_id, body),
        };
    }
    // A hovercraft projects its shadow separately, but the hull still uses
    // the vehicle attitude for picking and drawing. Its lift is in the pose.
    let hovering = unit.kind == KIND_VEHICLE && pose.shadow_drop > 0;
    let (turret_yaw, turret_model, incline, animation) = if unit.kind == KIND_VEHICLE {
        let state = mobile
            .map(|m| m.chassis)
            .or_else(|| session.and_then(|s| s.vehicle_attitude(unit.id)))
            .unwrap_or_default();
        let (yaw, model) = state
            .mount
            .map_or((None, 0), |(yaw, model)| (Some(yaw), model));
        let surface = if hovering {
            crate::art::Incline::default()
        } else {
            crate::art::Incline::sample(state.contacts)
        };
        let incline = surface
            .with_pitch(state.pitch_mrad)
            // The simulation measures list toward port, VXL uses the
            // opposite handedness for the vehicle's lateral coordinate.
            .with_roll(-state.roll_mrad);
        (yaw, model, incline, state.animation)
    } else {
        (
            unit_turret_yaw(session, unit),
            0,
            Default::default(),
            Default::default(),
        )
    };
    let (facing, chassis_yaw32) = unit_body_facing(session, unit, pose, mobile);
    // Panic only for moving infantry that need it; session already gates shroud.
    let panicked = infantry_move_panicked(session, unit, pose);
    let sentry = if unit.kind == KIND_INFANTRY && pose.frame == 0 && stance.is_none() {
        session.and_then(|s| s.sentry_idle(unit.id))
    } else {
        None
    };
    let work = if unit.kind == KIND_INFANTRY {
        session
            .and_then(|s| s.worker_animation(unit.id))
            .and_then(|action| art.worker_frame(lib, type_id, facing, pose.frame, action))
    } else {
        None
    };
    let swimming = unit.kind == KIND_INFANTRY && session.is_some_and(|s| s.swimming(unit.id));
    let posture = if unit.kind == KIND_INFANTRY && !swimming && stance.is_none() {
        session.and_then(|s| s.infantry_posture(unit.id))
    } else {
        None
    };
    let body_frame = windup.or(work).or_else(|| {
        if swimming || posture.is_some_and(|(prone, _)| prone) {
            None
        } else {
            art.sentry_idle_frame(lib, type_id, facing, sentry?)
        }
    });
    let unloading =
        unit.kind == KIND_VEHICLE && session.is_some_and(|s| s.miner_unloading(unit.id));
    let empty = (unit.kind == KIND_VEHICLE
        && !unloading
        && session.is_some_and(|s| s.empty_launcher(unit.id)))
    .then(|| art.empty_hull(lib, type_id))
    .flatten();
    let alternate = unloading
        .then(|| art.unloading_class(lib, type_id))
        .flatten();
    let body = SpritePose {
        kind: unit.kind,
        owner: match uniform {
            Some(form) => art.owner_for_slot(form.side, form.house),
            None => art.unit_owner(session, unit),
        },
        facing,
        frame: pose.frame,
        turret_yaw32: turret_yaw,
        turret_model,
        chassis_yaw32,
        incline,
        panicked,
        stance,
        idle: (sentry.is_none()
            && unit.kind == KIND_INFANTRY
            && pose.frame == 0
            && pose.idle_ticks > 0)
            .then_some((unit.id, pose.idle_ticks)),
    };
    if hovering {
        return art.flight_sprite(
            lib,
            type_id,
            Playback::of(tick, unit.id),
            body,
            body_frame,
            false,
        );
    }
    art.sprite_for_unit(
        lib,
        alternate.as_deref().or(empty.as_deref()).unwrap_or(type_id),
        body,
        UnitAction {
            id: unit.id,
            tick,
            frame: body_frame,
            swimming: swimming.then_some((sentry, pose.idle_ticks)),
            posture,
            vehicle: animation,
        },
    )
}

/// Query the panic action only for moving infantry. Non-infantry / still / no session skip.
///
/// Does not scan the roster — one id lookup when the drawn pose is already a walk frame.
fn infantry_move_panicked(session: Option<&BattleSession>, unit: &UnitDto, pose: &Pose) -> bool {
    if unit.kind != KIND_INFANTRY || pose.frame == 0 {
        return false;
    }
    session.is_some_and(|s| s.unit_panicked(unit.id))
}

/// Deploy / undeploy age for the shared draw + hover sprite path.
///
/// Non-infantry and missing session skip the query (no roster scan). When a session
/// exists, forwards [`BattleSession::infantry_stance`] so undeploy transitions
/// (`deployed == false`) still reach [`SpritePose`].
fn unit_infantry_stance(session: Option<&BattleSession>, unit: &UnitDto) -> Option<InfantryStance> {
    if unit.kind != KIND_INFANTRY {
        return None;
    }
    session.and_then(|s| s.infantry_stance(unit.id))
}

fn hoverable_unit(unit: &UnitDto) -> bool {
    unit.hp > 0 && hoverable_side(unit.side)
}

/// Rendering already consumes the visibility-filtered snapshot. Ownership
/// restricts control, not the ability to inspect a visible unit.
fn hoverable_side(side: u8) -> bool {
    // Campaign allies and neutral objects occupy the two reserved owner slots.
    matches!(side, 2 | 3) || rera21_profiles::seats::row_for_side(side).is_some()
}

/// True when `(px,py)` lands on a real body pixel — not empty canvas or ground shadow.
fn sprite_body_hit(
    img: &Image,
    ox: i32,
    oy: i32,
    foot_x: i32,
    foot_y: i32,
    px: i32,
    py: i32,
) -> bool {
    let lx = px - foot_x - ox;
    let ly = py - foot_y - oy;
    if lx < 0 || ly < 0 {
        return false;
    }
    let (lx, ly) = (lx as usize, ly as usize);
    if lx >= img.w || ly >= img.h {
        return false;
    }
    let a = img.pixels[(ly * img.w + lx) * 4 + 3];
    a > SHADOW_ALPHA
}

// Project a circular footprint onto the isometric grid. Work in device
// pixels so overlapping sub-pixel lines cannot inflate the amount of work.
fn draw_chrono_range(
    c: &mut Canvas,
    (x, y): (i32, i32),
    range: f32,
    lines: u32,
    rgb: [u8; 3],
    tick: u32,
) {
    let pixels = f64::from(HALF_W) * std::f64::consts::SQRT_2;
    let last = (f64::from(range) * f64::from(lines)).floor() as u64;
    let mut index = 0u64;
    while index <= last {
        let radius = if lines == 0 {
            f64::from(range.trunc())
        } else {
            index as f64 / f64::from(lines)
        };
        let rx = ((radius + 0.5) * pixels) as i32;
        if rx > 2 * (c.field_width() + (c.h as i32)) {
            break; // The whole circumference is now outside the tactical viewport.
        }
        let ry = rx / 2;
        let phase = ((u64::from(tick) + index) % 20).abs_diff(10) as u32;
        let [r, g, b] = rgb.map(|v| (u32::from(v) * (155 + 10 * phase) / 255) as u8);
        let mut plot = |dx, dy| {
            for px in [x - dx, x + dx] {
                for py in [y - dy, y + dy] {
                    put_battlefield(c, px, py, [r, g, b, 255]);
                }
            }
        };
        // Sample along the longer local tangent, then close the steep ends.
        let mut prev = ry;
        for dx in 0..=rx {
            let dy = (f64::from(ry) * (1.0 - f64::from(dx * dx) / f64::from(rx * rx)).sqrt())
                .round() as i32;
            plot(dx, dy);
            for gap in (dy + 1)..prev {
                let edge = f64::from(rx) * (1.0 - f64::from(gap * gap) / f64::from(ry * ry)).sqrt();
                plot(edge.round() as i32, gap);
            }
            prev = dy;
        }
        let next = ((f64::from(rx + 1) / pixels - 0.5) * f64::from(lines)).ceil() as u64;
        index = (index + 1).max(next);
    }
}

fn draw_cursors(
    c: &mut Canvas,
    land: &Terrain,
    state: &BattleResponse,
    input: &Input,
    cam: (i32, i32),
    units: &[UnitDto],
    session: Option<&BattleSession>,
) {
    let (hx, hy) = input.hover;
    if hx < 0 || hy < 0 || hx >= c.field_width() || hy >= (c.h as i32) {
        return;
    }
    let wx = hx + cam.0 - ORIGIN_X;
    let wy = hy + cam.1 - ORIGIN_Y;
    let Some((cx, cy)) = land.pick(wx, wy) else {
        return;
    };

    if let Mode::Place(type_id) = &input.mode {
        let spec = place_spec(state, type_id);
        let (cx, cy) = spec.origin((cx, cy));
        let catalog = catalog_slice(state);
        let shroud = if session.is_none() {
            vision_shroud(state)
        } else {
            None
        };
        let adjacent = match session {
            Some(s) => s.placement_adjacent(cx, cy, spec.w, spec.h, spec.adjacent),
            None => adjacent_to_own(units, catalog, None, cx, cy, spec.w, spec.h, spec.adjacent),
        };
        let wall = session.filter(|s| s.is_wall_type(type_id));
        let mut all_clear = adjacent;
        for dy in 0..spec.h {
            for dx in 0..spec.w {
                let (x, y) = (cx + dx, cy + dy);
                let clear = adjacent
                    && match (wall, session) {
                        (Some(s), _) => s.can_place_wall(x, y),
                        (_, Some(s)) => s.placement_cell_clear(x, y, spec.water_bound),
                        _ => {
                            place_terrain_ok(land, x, y, spec.water_bound)
                                && shroud.as_ref().is_none_or(|v| v.is_explored(x, y))
                                && !cell_occupied(units, catalog, None, x, y)
                        }
                    };
                all_clear &= clear;
                let color = if clear { PLACE_OK } else { PLACE_BAD };
                draw_iso_cell(c, land, cam, (x, y), color);
            }
        }
        if all_clear && let Some(s) = wall {
            s.wall_preview(type_id, cx, cy, |x, y| {
                draw_iso_cell(c, land, cam, (x, y), WALL_LINK);
            });
        }
    }
}

/// Living own infantry/vehicle in selection — buildings alone never show a move ghost.
pub(crate) fn selection_has_mobile(selected: &[u32], units: &[UnitDto]) -> bool {
    selected.iter().any(|&id| {
        unit_by_id(units, id).is_some_and(|u| {
            u.player_commands() && u.hp > 0 && (u.kind == KIND_INFANTRY || u.kind == KIND_VEHICLE)
        })
    })
}

fn draw_marquee(c: &mut Canvas, drag: Option<(i32, i32, i32, i32)>) {
    let Some((x0, y0, x1, y1)) = drag else {
        return;
    };
    let (x, y, w, h) = marquee_rect(x0, y0, x1, y1);
    // Pure point: input may still hold a drag, but nothing to paint.
    if w <= 0 && h <= 0 {
        return;
    }
    // The release pixel belongs to the same inclusive band used for picking.
    let x1 = (x + w).saturating_add(1).min(c.field_width());
    let y1 = (y + h).saturating_add(1).min(c.h as i32);
    let x0 = x.max(0);
    let y0 = y.max(0);
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0 || h <= 0 {
        return;
    }
    c.outline(x0, y0, w, h, WHITE);
}

fn catalog_slice(state: &BattleResponse) -> &[Card] {
    match state {
        BattleResponse::State { catalog, .. } => catalog.as_slice(),
        BattleResponse::Error { .. } => &[],
    }
}

fn place_terrain_ok(land: &Terrain, x: i32, y: i32, water_bound: bool) -> bool {
    if !land.in_playable(x, y) {
        return false;
    }
    let surf = land.surface(x, y);
    if water_bound {
        surf == SURFACE_WATER
    } else {
        surf == SURFACE_LAND
    }
}

/// Optional borrowed vision bitset for place preview. `None` → no shroud rejects.
fn vision_shroud(state: &BattleResponse) -> Option<VisionShroud<'_>> {
    match state {
        BattleResponse::State {
            vision: Some(v), ..
        } => Some(VisionShroud {
            width: v.width,
            height: v.height,
            bits: v.bits.packed(),
        }),
        _ => None,
    }
}

struct VisionShroud<'a> {
    width: i32,
    height: i32,
    bits: &'a [u8],
}

impl VisionShroud<'_> {
    fn is_explored(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return false;
        }
        let w = usize::try_from(self.width).unwrap_or(0);
        if w == 0 {
            return false;
        }
        let i = (y as usize).saturating_mul(w).saturating_add(x as usize);
        let byte = i / 8;
        let bit = i % 8;
        self.bits.get(byte).is_some_and(|b| b & (1 << bit) != 0)
    }
}

#[cfg(test)]
fn explored_at(width: i32, height: i32, bits: &str, x: i32, y: i32) -> bool {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(bits)
        .unwrap_or_default();
    VisionShroud {
        width,
        height,
        bits: &raw,
    }
    .is_explored(x, y)
}

pub(crate) fn cell_explored(state: &BattleResponse, x: i32, y: i32) -> bool {
    match vision_shroud(state) {
        Some(shroud) => shroud.is_explored(x, y),
        None => true,
    }
}

/// Living ground occupancy: buildings prefer live `structure_size`, else catalog.
/// Gone / dead / sortie units never block the ghost.
fn cell_occupied(
    units: &[UnitDto],
    catalog: &[Card],
    session: Option<&BattleSession>,
    x: i32,
    y: i32,
) -> bool {
    for unit in units {
        if unit.hp <= 0 || unit.sortie {
            continue;
        }
        if unit.kind == KIND_BASE {
            let (fw, fh) = unit_foundation(unit, catalog, session);
            let x1 = unit.x.saturating_add(fw);
            let y1 = unit.y.saturating_add(fh);
            if x >= unit.x && x < x1 && y >= unit.y && y < y1 {
                return true;
            }
        } else if unit.x == x && unit.y == y {
            return true;
        }
    }
    false
}

/// Own living buildings within placement reach.
/// DTO-only path: no BaseNormal / ally-build (those need a live session).
#[allow(clippy::too_many_arguments)] // units/catalog/session + rect + adjacent
fn adjacent_to_own(
    units: &[UnitDto],
    catalog: &[Card],
    session: Option<&BattleSession>,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    adjacent: i32,
) -> bool {
    for unit in units {
        if unit.side != SIDE_PLAYER || unit.hp <= 0 || unit.kind != KIND_BASE {
            continue;
        }
        let (ow, oh) = unit_foundation(unit, catalog, session);
        if rects_within((x, y, w, h), (unit.x, unit.y, ow, oh), adjacent) {
            return true;
        }
    }
    false
}

/// Live [`BattleSession::structure_size`] when present; else catalog / yard fallback.
fn unit_foundation(
    unit: &UnitDto,
    catalog: &[Card],
    session: Option<&BattleSession>,
) -> (i32, i32) {
    if let Some(session) = session
        && let Some((w, h)) = session.structure_size(unit.id)
    {
        return (w.max(1), h.max(1));
    }
    let tid = unit
        .type_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    if !tid.is_empty() {
        if let Some(card) = catalog.iter().find(|c| c.type_id.eq_ignore_ascii_case(tid)) {
            return (card.w.max(1), card.h.max(1));
        }
        if is_construction_yard(tid) {
            return (CNST_MISSING_FOUNDATION, CNST_MISSING_FOUNDATION);
        }
    }
    (1, 1)
}

fn is_construction_yard(type_id: &str) -> bool {
    matches!(
        type_id.trim().to_ascii_uppercase().as_str(),
        "GACNST" | "NACNST" | "YACNST"
    )
}

/// A tile owns its altitude. Use one half-open span per scanline so that
/// neighbouring tiles meet exactly, including translucent wall connections.
fn draw_iso_cell(
    c: &mut Canvas,
    land: &Terrain,
    cam: (i32, i32),
    (x, y): (i32, i32),
    color: [u8; 4],
) {
    let (base, lifts) = land.surface_corners(x, y);
    fill_iso_cell(c, world_to_screen(cam, base), lifts, color);
}

/// Fill one cell. `lifts` raises the top, right, bottom and left corners.
/// Neighbouring cells round a shared edge in the same way, so they leave no
/// gap and do not overlap, on slopes and on flat ground.
fn fill_iso_cell(
    c: &mut Canvas,
    (cx, cy): (i32, i32),
    [top, right, bottom, left]: [i32; 4],
    color: [u8; 4],
) {
    // The steepest ramp raises a corner by two levels of `HALF_H` pixels.
    const ROWS: usize = 4 * HALF_H as usize;
    let first = cy - 3 * HALF_H;
    let left_y = 3 * HALF_H - left;
    let top_y = 2 * HALF_H - top;
    let right_y = 3 * HALF_H - right;
    let bottom_y = 4 * HALF_H - bottom;
    // The outline is convex, so the edges give one span for each row.
    let mut spans = [(HALF_W, -HALF_W); ROWS];
    for step in 0..HALF_W {
        let edge = |from: i32, to: i32| from + (to - from) * step / HALF_W;
        for (dx, y0, y1) in [
            (
                step - HALF_W,
                edge(left_y - 1, top_y - 1),
                edge(left_y, bottom_y),
            ),
            (step, edge(top_y, right_y), edge(bottom_y - 1, right_y - 1)),
        ] {
            for span in &mut spans[y0 as usize..y1.max(y0) as usize] {
                *span = (span.0.min(dx), span.1.max(dx + 1));
            }
        }
    }
    for (y, (from, to)) in (first..).zip(spans) {
        let (x0, x1) = ((cx + from).max(0), (cx + to).min(c.field_width()));
        if (0..(c.h as i32)).contains(&y) && x0 < x1 {
            c.rect(x0, y, x1 - x0, 1, color);
        }
    }
}

pub(crate) fn world_to_screen(cam: (i32, i32), world: (i32, i32)) -> (i32, i32) {
    (world.0 - cam.0 + ORIGIN_X, world.1 - cam.1 + ORIGIN_Y)
}

fn unit_hp_max(unit: &UnitDto) -> i32 {
    unit.max_hp
        .filter(|&v| v > 0)
        .unwrap_or_else(|| default_hp(unit.kind))
}

fn default_hp(kind: u8) -> i32 {
    match kind {
        KIND_VEHICLE => 240,
        KIND_BASE => 800,
        KIND_INFANTRY => 100,
        _ => 100,
    }
}

/// Battle guarantees units sorted by id — binary search, not a linear scan.
fn unit_by_id(units: &[UnitDto], id: u32) -> Option<&UnitDto> {
    units
        .binary_search_by_key(&id, |u| u.id)
        .ok()
        .map(|i| &units[i])
}

fn depth_key(pose: &Pose, landed_sortie: bool) -> (i32, i32, bool, u32) {
    // A returning craft shares the launcher's pivot before stowage. The
    // superstructure covers it there, regardless of which id spawned first.
    (pose.y, pose.x, !landed_sortie, pose.id)
}

fn marquee_rect(x0: i32, y0: i32, x1: i32, y1: i32) -> (i32, i32, i32, i32) {
    let left = x0.min(x1);
    let top = y0.min(y1);
    let right = x0.max(x1);
    let bottom = y0.max(y1);
    (left, top, right - left, bottom - top)
}

fn in_battlefield(x: i32, y: i32, size: (i32, i32)) -> bool {
    x >= 0 && y >= 0 && x < size.0 && y < size.1
}

fn is_synthetic(type_id: &str) -> bool {
    let id = type_id.trim();
    id.is_empty()
        || id.eq_ignore_ascii_case("BASE")
        || id.eq_ignore_ascii_case("TANK")
        || id.eq_ignore_ascii_case("INFANTRY")
}

fn note_missing(type_id: &str) {
    let key = type_id.trim().to_ascii_uppercase();
    if key.is_empty() {
        return;
    }
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let Ok(mut guard) = SEEN.lock() else {
        return;
    };
    let set = guard.get_or_insert_with(HashSet::new);
    if set.insert(key.clone()) {
        eprintln!("scene: missing art for typeId {key}");
    }
}

pub(crate) fn draw_line(
    c: &mut Canvas,
    mut x0: i32,
    mut y0: i32,
    x1: i32,
    y1: i32,
    color: [u8; 4],
) {
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        put_battlefield(c, x0, y0, color);
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

fn put_battlefield(c: &mut Canvas, x: i32, y: i32, color: [u8; 4]) {
    if x < 0 || y < 0 || x >= c.field_width() || y >= (c.h as i32) {
        return;
    }
    if x as usize >= c.w || y as usize >= c.h {
        return;
    }
    let i = (y as usize * c.w + x as usize) * 4;
    if color[3] >= 250 {
        c.pixels[i..i + 4].copy_from_slice(&color);
        return;
    }
    let src_a = u32::from(color[3]);
    if src_a == 0 {
        return;
    }
    let dst_a = 255u32;
    let out_a = src_a + dst_a * (255 - src_a) / 255;
    if out_a == 0 {
        return;
    }
    for (k, &channel) in color.iter().take(3).enumerate() {
        let s = u32::from(channel);
        let d = u32::from(c.pixels[i + k]);
        let v = (s * src_a + d * (255 - src_a) * dst_a / 255) / out_a;
        c.pixels[i + k] = v.min(255) as u8;
    }
    c.pixels[i + 3] = out_a.min(255) as u8;
}

fn under_bridge_cell(([x, y, _], on_deck): ([i32; 3], bool)) -> Option<(i32, i32)> {
    (!on_deck).then(|| ((x + 128).div_euclid(256), (y + 128).div_euclid(256)))
}

#[cfg(test)]
mod tests;
