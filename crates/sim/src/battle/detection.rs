//! Shared sensors, cloak pierce, disguise reveal, gap generators, and radar.
//! Cloak / disguise *state* lives in [`super::abilities`]; this module owns the
//! shared detect sets, **per-side sensor cell counts**, gap clocks, radar lamp,
//! and targeting visibility gates.
//!
//! Baseline call chains (read-only):
//! - `SharedDetectCloakTrait` / `SharedDetectDisguiseTrait` (incl. nativeSensors)
//! - `GapGeneratorTrait` / `MapShroudTrait` gap + shared vision
//! - `RadarTrait` power / free-radar / storm / scenario blackout
//! - Live detection of hostile intentions at powered sensors
//! - `WeaponTargeting` cloak gate + `AttackTrait.canAttackThroughDisguise`
//!
//! # Battle integration
//!
//! - `mod detection;` and `mod abilities;` in `battle.rs`
//! - Own `Battle.detection: detection::Detection` (default empty)
//! - Own `Battle.abilities` — cloak / disguise / DetectProfile rows
//! - Each tick after `tick_abilities`: [`Battle::tick_detection`]
//! - Cull: [`Battle::detection_forget`]
//! - Power: [`Battle::detection_set_power`] + [`Battle::detection_refresh_power`]
//! - Diplomacy: [`Battle::detection_refresh_diplomacy`]
//! - Bind detectors / gaps / radar / psychic: [`Battle::configure_sensors`],
//!   [`Battle::configure_gap`], [`Battle::configure_radar`],
//!   [`Battle::configure_psychic`], [`Battle::set_free_radar`]
//! - Targeting calls [`Battle::auto_target_visible`] (both scan + spatial)
//! - Match: `drain_radar_pulses` / `drain_gap_pulses` / `sensor_count_at`

use alloc::vec::Vec;

use super::{Battle, KIND_BASE, Order, SensorBind, chebyshev};

/// Gap shroud refresh period: `5 * BASE_TICKS_PER_SECOND` (75).
const GAP_REFRESH_TICKS: u16 = 75;

/// Max owner side stored in the compact house table (covers skirmish seat 162).
const HOUSE_SIDE_MAX: u8 = 162;
const HOUSE_SLOTS: usize = (HOUSE_SIDE_MAX as usize) + 1;

/// Radar event kinds drained by match for HUD pulses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum RadarEventKind {
    GenericNonCombat = 1,
    EnemyObjectSensed = 5,
    BridgeRepaired = 14,
    RadarOn = 100,
    RadarOff = 101,
}

/// One pending radar / detect pulse (sorted drain order = push order).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RadarPulse {
    pub kind: RadarEventKind,
    pub side: u8,
    pub x: i32,
    pub y: i32,
    /// World source when a notification and its effect use different cells.
    pub source: (i32, i32),
    pub tick: u32,
}

/// Gap generator refresh pulse for match shroud (hostile unreveal / spy-sat).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GapPulse {
    pub owner: u8,
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub radius: u16,
    /// Building currently powered and owned by `owner`.
    pub powered: bool,
    pub spy_sat: bool,
}

/// Per-owner continuous sensor reference counts (SharedDetectCloakTrait.nativeSensors).
///
/// Sparse by visited cell only — never a full width×height count plane per side.
/// Cell key matches baseline `(ry << 16) | rx` packing for deterministic order.
struct SensorField {
    side: u8,
    width: i32,
    height: i32,
    /// Sorted `(key, count)` rows; zero counts are removed (baseline Map delete).
    cells: Vec<(u32, i16)>,
}

impl SensorField {
    fn new(side: u8, width: i32, height: i32) -> Self {
        Self {
            side,
            width,
            height,
            cells: Vec::new(),
        }
    }

    fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.width && y < self.height
    }

    fn cell_key(x: i32, y: i32) -> Option<u32> {
        if !(0..0x1_0000).contains(&x) || !(0..0x1_0000).contains(&y) {
            return None;
        }
        Some(((y as u32) << 16) | (x as u32))
    }

    fn get(&self, x: i32, y: i32) -> i16 {
        if !self.in_bounds(x, y) {
            return 0;
        }
        let Some(key) = Self::cell_key(x, y) else {
            return 0;
        };
        match self.cells.binary_search_by_key(&key, |e| e.0) {
            Ok(i) => self.cells[i].1,
            Err(_) => 0,
        }
    }

    fn add_at(&mut self, x: i32, y: i32, delta: i16, positive_only: bool) {
        if delta == 0 || !self.in_bounds(x, y) {
            return;
        }
        let Some(key) = Self::cell_key(x, y) else {
            return;
        };
        match self.cells.binary_search_by_key(&key, |e| e.0) {
            Ok(i) => {
                let cur = self.cells[i].1;
                if positive_only && cur <= 0 {
                    return;
                }
                let next = cur.saturating_add(delta);
                if next == 0 {
                    self.cells.remove(i);
                } else {
                    self.cells[i].1 = next;
                }
            }
            Err(i) => {
                if positive_only || delta <= 0 {
                    return;
                }
                self.cells.insert(i, (key, delta));
            }
        }
    }

    /// Euclidean disk stamp: `dx²+dy² < r²` (baseline nativeSensors).
    /// `positive_only` skips cells whose count is already ≤ 0 (unit move debit).
    fn stamp_disk(&mut self, cx: i32, cy: i32, radius: i32, delta: i16, positive_only: bool) {
        if radius <= 0 || delta == 0 {
            return;
        }
        let limit = i64::from(radius).saturating_mul(i64::from(radius));
        let min_x = cx.saturating_sub(radius - 1).max(0);
        let max_x = cx
            .saturating_add(radius - 1)
            .min(self.width.saturating_sub(1));
        let min_y = cy.saturating_sub(radius - 1).max(0);
        let max_y = cy
            .saturating_add(radius - 1)
            .min(self.height.saturating_sub(1));
        if min_x > max_x || min_y > max_y {
            return;
        }
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let dx = i64::from(x - cx);
                let dy = i64::from(y - cy);
                if dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy)) >= limit {
                    continue;
                }
                self.add_at(x, y, delta, positive_only);
            }
        }
    }
}

/// Sparse detection tables. Empty vecs allocate nothing on ordinary maps.
pub(super) struct Detection {
    /// Explicit sensor / detect-disguise detectors (footprint + ranges).
    sensors: Vec<SensorRow>,
    gaps: Vec<GapRow>,
    radars: Vec<RadarRow>,
    satellites: Vec<u32>,
    psychics: Vec<PsychicRow>,
    /// Disguise detection and sonar have independent radii and owners.
    disguise_fields: Vec<SensorField>,
    houses: [HouseDetect; HOUSE_SLOTS],
    events: Vec<RadarPulse>,
    /// Gap refresh pulses for match shroud apply.
    gap_pulses: Vec<GapPulse>,
    /// Per-owner sensor cell counts (sorted by side).
    sensor_fields: Vec<SensorField>,
    /// Ability-granted probes without a stamped detector row, in unit order.
    ability_probes: Vec<u32>,
    /// Ordered candidates for the viewer's sensor display. Rebuilt with probes.
    cloaked_ids: Vec<u32>,
    /// Scratch id / side list reused across refresh passes.
    scratch: Vec<u32>,
    /// One-cell / radius occupant ids (spatial detect; no full-army walk).
    cell_scratch: Vec<u32>,
}

impl Default for Detection {
    fn default() -> Self {
        Self {
            sensors: Vec::new(),
            gaps: Vec::new(),
            radars: Vec::new(),
            satellites: Vec::new(),
            psychics: Vec::new(),
            disguise_fields: Vec::new(),
            houses: [HouseDetect::default(); HOUSE_SLOTS],
            events: Vec::new(),
            gap_pulses: Vec::new(),
            sensor_fields: Vec::new(),
            ability_probes: Vec::new(),
            cloaked_ids: Vec::new(),
            scratch: Vec::new(),
            cell_scratch: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct HouseDetect {
    /// Explicit power bit; default true so unconfigured sides stay live.
    powered: bool,
    free_radar: bool,
    radar_on: bool,
    /// End of the current timed radar outage. Zero means no outage.
    blackout_until: u32,
    /// Observer seat: always sees cloaked / disguised.
    observer: bool,
}

impl Default for HouseDetect {
    fn default() -> Self {
        Self {
            powered: true,
            free_radar: false,
            radar_on: false,
            blackout_until: 0,
            observer: false,
        }
    }
}

#[derive(Clone, Copy)]
struct SensorRow {
    id: u32,
    sensors: bool,
    sensor_range: u16,
    detect_disguise: bool,
    detect_disguise_range: u16,
    /// Building probes need power; units ignore the house power bit.
    needs_power: bool,
    footprint_w: i32,
    footprint_h: i32,
    /// Last stamped centre (unit moves restamp).
    stamp_x: i32,
    stamp_y: i32,
    /// Whether a +1 disk is currently credited on `sensor_fields`.
    stamped: bool,
    stamp_side: u8,
}

#[derive(Clone, Copy)]
struct GapRow {
    id: u32,
    radius: u16,
    refresh: u16,
    spy_sat: bool,
}

#[derive(Clone, Copy)]
struct RadarRow {
    id: u32,
    warped: bool,
}

#[derive(Clone, Copy)]
struct PsychicRow {
    id: u32,
    radius: u16,
}

impl Detection {
    fn house_mut(houses: &mut [HouseDetect; HOUSE_SLOTS], side: u8) -> Option<&mut HouseDetect> {
        houses.get_mut(side as usize)
    }

    fn house(houses: &[HouseDetect; HOUSE_SLOTS], side: u8) -> HouseDetect {
        houses.get(side as usize).copied().unwrap_or_default()
    }

    fn field_mut(
        fields: &mut Vec<SensorField>,
        side: u8,
        width: i32,
        height: i32,
    ) -> &mut SensorField {
        match fields.binary_search_by_key(&side, |f| f.side) {
            Ok(i) => &mut fields[i],
            Err(i) => {
                fields.insert(i, SensorField::new(side, width, height));
                &mut fields[i]
            }
        }
    }

    fn field(fields: &[SensorField], side: u8) -> Option<&SensorField> {
        fields
            .binary_search_by_key(&side, |f| f.side)
            .ok()
            .map(|i| &fields[i])
    }

    fn forget_ability_probe(&mut self, id: u32) {
        if let Ok(i) = self.ability_probes.binary_search(&id) {
            self.ability_probes.remove(i);
        }
    }
}

impl Battle {
    /// Bind sensor / detect-disguise detector. Zero ranges disable that probe.
    /// Prefer this after abilities bind so footprint is known; abilities
    /// `DetectProfile` alone is also scanned when no explicit row exists.
    pub fn configure_sensors(&mut self, id: u32, bind: SensorBind) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let u = self.units[ui];
        let is_building = u.kind == KIND_BASE;
        let sensors = bind.sensors;
        // Mobile units have personal recognition. Only a building registers
        // disguise coverage for its house, even if a mobile type has a range.
        let detect_disguise = is_building && bind.detect_disguise && bind.detect_disguise_range > 0;
        let live = sensors || bind.sensor_range > 0 || detect_disguise;
        if live {
            self.detection.forget_ability_probe(id);
        }
        let row = SensorRow {
            id,
            sensors,
            sensor_range: bind.sensor_range,
            detect_disguise,
            detect_disguise_range: bind.detect_disguise_range,
            needs_power: bind.needs_power && is_building,
            footprint_w: bind.footprint_w.max(1),
            footprint_h: bind.footprint_h.max(1),
            stamp_x: u.x,
            stamp_y: u.y,
            stamped: false,
            stamp_side: u.side,
        };
        match self.detection.sensors.binary_search_by_key(&id, |r| r.id) {
            Ok(i) => {
                // Take back the old coverage before the row changes.
                self.unstamp_sensor_at(i);
                if !live {
                    self.detection.sensors.remove(i);
                    return true;
                }
                self.detection.sensors[i] = row;
            }
            Err(i) if live => self.detection.sensors.insert(i, row),
            Err(_) => {}
        }
        // Stamp / unstamp only — pierce runs on [`Battle::tick_detection`] /
        // [`Battle::detection_refresh_power`] so configure-then-power-off stays cloaked.
        self.restamp_sensor_id(id);
        true
    }

    /// Bind a gap generator building. `radius == 0` clears the binding.
    pub fn configure_gap(&mut self, id: u32, radius: u16, spy_sat: bool) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].kind != KIND_BASE {
            return false;
        }
        let rows = &mut self.detection.gaps;
        match rows.binary_search_by_key(&id, |r| r.id) {
            Ok(i) => {
                if radius == 0 {
                    rows.remove(i);
                } else {
                    rows[i].radius = radius;
                    rows[i].spy_sat = spy_sat;
                    rows[i].refresh = 0;
                }
            }
            Err(i) => {
                if radius > 0 {
                    rows.insert(
                        i,
                        GapRow {
                            id,
                            radius,
                            refresh: 0,
                            spy_sat,
                        },
                    );
                }
            }
        }
        true
    }

    /// Bind a psychic detection building. `radius == 0` clears the binding.
    pub fn configure_psychic(&mut self, id: u32, radius: u16) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].kind != KIND_BASE {
            return false;
        }
        let rows = &mut self.detection.psychics;
        match rows.binary_search_by_key(&id, |r| r.id) {
            Ok(i) if radius == 0 => {
                rows.remove(i);
            }
            Ok(i) => rows[i].radius = radius,
            Err(i) if radius > 0 => rows.insert(i, PsychicRow { id, radius }),
            Err(_) => {}
        }
        true
    }

    /// Uplinks and radar are separate capabilities. Keep ids, not owners,
    /// so a captured site changes its beneficiary on the same simulation step.
    pub fn configure_spy_sat(&mut self, id: u32, enabled: bool) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].kind != KIND_BASE {
            return false;
        }
        let sites = &mut self.detection.satellites;
        match sites.binary_search(&id) {
            Ok(i) if !enabled => {
                sites.remove(i);
            }
            Err(i) if enabled => sites.insert(i, id),
            _ => {}
        }
        true
    }

    /// Low grid power switches off radar, but the satellite still reveals terrain.
    pub fn spy_sat_active(&self, side: u8) -> bool {
        self.detection.satellites.iter().any(|&id| {
            self.index_of(id).is_some_and(|ui| {
                let unit = &self.units[ui];
                unit.kind == KIND_BASE
                    && unit.side == side
                    && unit.hp > 0
                    && !self.building_up(ui)
                    && !self.is_warped(id)
            })
        })
    }

    /// Mark a living building as a radar provider (`warped` excludes it).
    pub fn configure_radar(&mut self, id: u32, is_radar: bool, warped: bool) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].kind != KIND_BASE {
            return false;
        }
        let side = self.units[ui].side;
        let rows = &mut self.detection.radars;
        match rows.binary_search_by_key(&id, |r| r.id) {
            Ok(i) => {
                if !is_radar {
                    rows.remove(i);
                } else {
                    rows[i].warped = warped;
                }
            }
            Err(i) => {
                if is_radar {
                    rows.insert(i, RadarRow { id, warped });
                }
            }
        }
        self.refresh_radar_for_side(side);
        true
    }

    /// FreeRadar map flag: house radar stays on without a powered radar building.
    pub fn set_free_radar(&mut self, side: u8, free: bool) -> bool {
        let Some(h) = Detection::house_mut(&mut self.detection.houses, side) else {
            return false;
        };
        h.free_radar = free;
        self.refresh_radar_for_side(side);
        true
    }

    /// Observer seat: always pierces cloak / disguise for visibility queries.
    pub fn set_detection_observer(&mut self, side: u8, observer: bool) -> bool {
        let Some(h) = Detection::house_mut(&mut self.detection.houses, side) else {
            return false;
        };
        h.observer = observer;
        true
    }

    /// Update house power for detection buildings / radar.
    pub fn detection_set_power(&mut self, side: u8, powered: bool) -> bool {
        let Some(h) = Detection::house_mut(&mut self.detection.houses, side) else {
            return false;
        };
        h.powered = powered;
        true
    }

    /// Restart the house radar outage for `frames` ticks from now.
    pub fn blackout_radar(&mut self, side: u8, frames: u32) -> bool {
        if frames == 0 {
            return false;
        }
        let until = self.tick.saturating_add(frames);
        let Some(h) = Detection::house_mut(&mut self.detection.houses, side) else {
            return false;
        };
        h.blackout_until = until;
        // During the outage no provider can restore service. Only check
        // providers on expiry, including when the clock has saturated.
        if until > self.tick {
            self.record_radar_state(side, false);
        } else {
            self.refresh_radar_for_side(side);
        }
        true
    }

    /// Take the alliance snapshot at storm onset. A house acquiring its first
    /// radar mid-storm inherits the remaining outage. Clouds can outlive it.
    pub fn begin_storm_outage(&mut self, owner: u8, frames: u32) {
        for side in 0..=HOUSE_SIDE_MAX {
            if (self.skirmish_configured() && !self.is_combatant(side))
                || self.skirmish_eliminated(side)
                || self.detection.houses[usize::from(side)].observer
                || self.allied(owner, side)
            {
                continue;
            }
            self.blackout_radar(side, frames);
        }
    }

    /// Drop detection rows for a culled / reused id (not ability cloak/disguise).
    pub fn detection_forget(&mut self, id: u32) {
        self.detection.forget_ability_probe(id);
        if let Ok(i) = self.detection.satellites.binary_search(&id) {
            self.detection.satellites.remove(i);
        }
        if let Ok(i) = self.detection.sensors.binary_search_by_key(&id, |r| r.id) {
            self.unstamp_sensor_at(i);
            self.detection.sensors.remove(i);
        }
        let mut side = None;
        if let Ok(i) = self.detection.gaps.binary_search_by_key(&id, |r| r.id) {
            if let Some(ui) = self.index_of(id) {
                side = Some(self.units[ui].side);
            }
            self.detection.gaps.remove(i);
        }
        if let Ok(i) = self.detection.radars.binary_search_by_key(&id, |r| r.id) {
            if let Some(ui) = self.index_of(id) {
                side = Some(self.units[ui].side);
            }
            self.detection.radars.remove(i);
        }
        if let Ok(i) = self.detection.psychics.binary_search_by_key(&id, |r| r.id) {
            self.detection.psychics.remove(i);
        }
        if let Some(s) = side {
            self.refresh_radar_for_side(s);
        }
    }

    /// Break cloak explicitly. Ordinary sensor coverage never calls this.
    pub fn detection_uncloak(&mut self, id: u32) -> bool {
        self.abilities_uncloak(id)
    }

    /// Advance sensor pierce, disguise detect sets, gap clocks and radar expiry. Call after [`Battle::tick_abilities`].
    pub fn tick_detection(&mut self) {
        self.sync_sensor_stamps();
        self.refresh_cloak_contacts();
        self.tick_gaps();
        self.tick_radar_blackouts();
    }

    /// Sensor reference count at `(x,y)` for `owner` (0 = uncovered).
    pub fn sensor_count_at(&self, owner: u8, x: i32, y: i32) -> i16 {
        Detection::field(&self.detection.sensor_fields, owner)
            .map(|f| f.get(x, y))
            .unwrap_or(0)
    }

    /// A sensor disk belongs to its owner, independently of shared sight.
    pub fn sensor_cell_covers(&self, viewer: u8, x: i32, y: i32) -> bool {
        self.sensor_count_at(viewer, x, y) > 0 || self.ability_probe_covers(viewer, x, y, false)
    }

    /// Object activation order for a complete shroud rebuild. The indexed
    /// roster is sorted by id, independent of the scenario's placement order.
    pub fn sight_visit_order(&self, ui: usize) -> u64 {
        match self.agents[ui].activation {
            0 => u64::from(self.units[ui].id),
            serial => serial,
        }
    }

    /// Ready emitters in stable id order. Callers can fold house power
    /// without scanning every building on maps with no gap generators.
    pub fn gap_sites(&self) -> impl Iterator<Item = (usize, u16)> + '_ {
        self.detection.gaps.iter().filter_map(|g| {
            let ui = self.index_of(g.id)?;
            self.detector_ready(ui).then_some((ui, g.radius))
        })
    }

    /// Online fields, retaining the unit index for the terrain height projection.
    pub fn active_gap_sites(&self) -> impl Iterator<Item = (usize, u16)> + '_ {
        self.gap_sites()
            .filter(|&(ui, _)| self.detector_powered(ui, true))
    }

    fn detector_ready(&self, ui: usize) -> bool {
        let unit = &self.units[ui];
        unit.hp > 0 && unit.kind == KIND_BASE && !self.building_up(ui) && !self.is_warped(unit.id)
    }

    /// Living powered gap disks for one owner.
    /// Tuple: `(id, x, y, radius, spy_sat)` — plain so match needs no re-export.
    pub fn list_gap_disks(&self, owner: u8) -> Vec<(u32, i32, i32, u16, bool)> {
        let mut out = Vec::new();
        for gap in &self.detection.gaps {
            let Some(ui) = self.index_of(gap.id) else {
                continue;
            };
            if !self.detector_ready(ui) || self.units[ui].side != owner {
                continue;
            }
            if !self.detector_powered(ui, true) {
                continue;
            }
            out.push((
                gap.id,
                self.units[ui].x,
                self.units[ui].y,
                gap.radius,
                gap.spy_sat,
            ));
        }
        out
    }

    /// All living powered gap disks: `(owner, id, x, y, radius, spy_sat)`.
    pub fn list_all_gap_disks(&self) -> Vec<(u8, u32, i32, i32, u16, bool)> {
        let mut out = Vec::new();
        for gap in &self.detection.gaps {
            let Some(ui) = self.index_of(gap.id) else {
                continue;
            };
            if !self.detector_ready(ui) || !self.detector_powered(ui, true) {
                continue;
            }
            out.push((
                self.units[ui].side,
                gap.id,
                self.units[ui].x,
                self.units[ui].y,
                gap.radius,
                gap.spy_sat,
            ));
        }
        out
    }

    /// Drain gap refresh pulses: `(owner, id, x, y, radius, powered, spy_sat)`.
    pub fn drain_gap_pulses(&mut self) -> Vec<(u8, u32, i32, i32, u16, bool, bool)> {
        let pulses = core::mem::take(&mut self.detection.gap_pulses);
        pulses
            .into_iter()
            .map(|p| (p.owner, p.id, p.x, p.y, p.radius, p.powered, p.spy_sat))
            .collect()
    }

    /// Whether radar is jammed for `side` (storm / blackout / missing power).
    pub fn radar_jammed(&self, side: u8) -> bool {
        !self.radar_enabled(side)
    }

    /// Re-run sensor / disguise pierce after a house power flip.
    pub fn detection_refresh_power(&mut self, side: u8) {
        self.refresh_radar_for_side(side);
        self.detection.scratch.clear();
        for row in &self.detection.sensors {
            if let Some(ui) = self.index_of(row.id)
                && self.units[ui].side == side
                && row.needs_power
            {
                self.detection.scratch.push(row.id);
            }
        }
        for row in &self.detection.gaps {
            if let Some(ui) = self.index_of(row.id)
                && self.units[ui].side == side
            {
                self.detection.scratch.push(row.id);
            }
        }
        // Reset gap clocks without cloning scratch (gap ids are unique from sensors).
        let n = self.detection.scratch.len();
        for i in 0..n {
            let id = self.detection.scratch[i];
            if let Ok(gi) = self.detection.gaps.binary_search_by_key(&id, |r| r.id) {
                self.detection.gaps[gi].refresh = 0;
            }
        }
        self.sync_sensor_stamps();
        self.refresh_cloak_contacts();
    }

    /// Existing radar outages survive changes to the alliance graph.
    pub fn detection_refresh_diplomacy(&mut self) {
        self.sync_sensor_stamps();
    }

    /// Whether house `side` currently has a live radar (HUD / intel).
    pub fn radar_enabled(&self, side: u8) -> bool {
        let house = Detection::house(&self.detection.houses, side);
        self.radar_enabled_with_power(side, house.powered)
    }

    /// The economy may settle after the detector tick, or on a place/sell
    /// command between ticks. Use its latest grid without advancing the sim.
    pub fn radar_enabled_with_power(&self, side: u8, powered: bool) -> bool {
        self.radar_available(side, powered, self.side_has_radar_building(side))
    }

    fn radar_available(&self, side: u8, powered: bool, provider: bool) -> bool {
        let house = Detection::house(&self.detection.houses, side);
        (house.free_radar || (powered && provider)) && self.tick >= house.blackout_until
    }

    /// Drain pending radar pulses (match HUD). Clears the buffer.
    pub fn drain_radar_pulses(&mut self) -> Vec<RadarPulse> {
        core::mem::take(&mut self.detection.events)
    }

    /// Terrain mirage (blocks some pathing / auto fire when undetected).
    pub fn has_terrain_disguise(&self, id: u32) -> bool {
        self.index_of(id)
            .and_then(|ui| self.abilities.rows.get(ui))
            .is_some_and(|r| r.disguise.has_terrain())
    }

    /// Area probes pierce disguise for their owner, independently of shared sight.
    pub fn disguise_detected_by(&self, viewer: u8, target: u32) -> bool {
        self.index_of(target)
            .is_some_and(|ui| self.disguise_detected_at(viewer, ui))
    }

    pub(super) fn disguise_detected_at(&self, viewer: u8, ui: usize) -> bool {
        let target = &self.units[ui];
        Detection::house(&self.detection.houses, viewer).observer
            || Detection::field(&self.detection.disguise_fields, viewer)
                .is_some_and(|field| field.get(target.x, target.y) > 0)
            || self.ability_probe_covers(viewer, target.x, target.y, true)
    }

    /// Sensor visibility for a cloaked target as seen by `viewer`.
    /// Prefers continuous sensor cell counts; falls back to live range probes.
    pub fn cloak_detected_by(&self, viewer: u8, target_ui: usize) -> bool {
        if target_ui >= self.units.len() {
            return false;
        }
        if Detection::house(&self.detection.houses, viewer).observer {
            return true;
        }
        let target = &self.units[target_ui];
        let Some(row) = self.abilities.rows.get(target_ui) else {
            return true;
        };
        if !row.cloak.active || viewer == target.side {
            return true;
        }
        let friendly = self.allied(viewer, target.side)
            && (!row.cloak.needs_submerge || (!self.campaign && self.allied(target.side, viewer)));
        friendly || self.sensor_cell_covers(viewer, target.x, target.y)
    }

    /// Live enemy contacts for this viewer. Check ownership and coverage again
    /// after mission actions. Seeing a hull must not surface it for everyone.
    pub fn sensed_enemies(&self, viewer: u8) -> impl Iterator<Item = usize> + '_ {
        let observer = Detection::house(&self.detection.houses, viewer).observer;
        self.detection.cloaked_ids.iter().filter_map(move |&id| {
            let i = self.index_of(id)?;
            let u = &self.units[i];
            if observer
                || u.hp <= 0
                || !self.abilities.rows[i].cloak.active
                || self.considers_friendly(
                    viewer,
                    self.viewer_house(viewer),
                    u.side,
                    self.controlling_house(i),
                )
                || !self.cloak_detected_by(viewer, i)
            {
                return None;
            }
            Some(i)
        })
    }

    /// Gap generator covering `(x,y)` for hostile shroud unreveal (powered only).
    pub fn gap_covers_hostile(&self, owner: u8, x: i32, y: i32) -> Option<(u32, u16)> {
        let mut best: Option<(u32, u16)> = None;
        for gap in &self.detection.gaps {
            let Some(ui) = self.index_of(gap.id) else {
                continue;
            };
            if !self.detector_ready(ui) || self.units[ui].side != owner {
                continue;
            }
            if !self.detector_powered(ui, true) {
                continue;
            }
            let fp = self.structure_size(gap.id).unwrap_or((1, 1));
            let d = min_chebyshev_footprint(self.units[ui].x, self.units[ui].y, fp, x, y);
            if d <= i32::from(gap.radius) {
                let better = match best {
                    None => true,
                    Some((bid, _)) => gap.id < bid,
                };
                if better {
                    best = Some((gap.id, gap.radius));
                }
            }
        }
        best
    }

    /// Whether `owner` currently has a powered gap building (spy-sat re-reveal hook).
    pub fn gap_spy_sat(&self, owner: u8) -> bool {
        self.detection.gaps.iter().any(|g| {
            g.spy_sat
                && self.index_of(g.id).is_some_and(|ui| {
                    self.units[ui].hp > 0
                        && self.units[ui].side == owner
                        && self.detector_powered(ui, true)
                })
        })
    }

    /// Re-applying a terrain disguise does not detach an existing live target.
    pub(super) fn tracked_target_visible(&self, attacker: usize, target: usize) -> bool {
        if self
            .abilities
            .rows
            .get(target)
            .is_some_and(|r| r.disguise.has_terrain())
        {
            return !self.is_cloaked(self.units[target].id)
                || self.cloak_detected_by(self.units[attacker].side, target);
        }
        self.auto_target_visible(attacker, target)
    }

    /// Auto-acquire / retaliation visibility gate (cloak + disguise).
    pub(super) fn auto_target_visible(&self, attacker: usize, target: usize) -> bool {
        if attacker >= self.units.len() || target >= self.units.len() {
            return false;
        }
        let as_side = self.units[attacker].side;
        let tid = self.units[target].id;
        if self.is_cloaked(tid) && !self.cloak_detected_by(as_side, target) {
            return false;
        }
        if self.is_disguised(tid)
            && !self.can_attack_through_disguise(attacker, target, true, false)
        {
            return false;
        }
        true
    }

    /// Explicit attack / script fire may pass `force` to ignore terrain mirage only.
    pub(super) fn can_attack_through_disguise(
        &self,
        attacker: usize,
        target: usize,
        passive: bool,
        force: bool,
    ) -> bool {
        if attacker >= self.units.len() || target >= self.units.len() {
            return false;
        }
        let Some(row) = self.abilities.rows.get(target) else {
            return true;
        };
        if !row.disguise.active || (!passive && (force || !row.disguise.has_terrain())) {
            return true;
        }
        self.attacker_has_detect_disguise(attacker)
            || !self.disguise_fools(
                self.units[attacker].side,
                self.controlling_house(attacker),
                target,
            )
    }
}

impl Battle {
    // Long-range detection changes visibility to one house only. Losing the
    // last detector therefore needs no timer or change to the target.
    fn refresh_cloak_contacts(&mut self) {
        self.detection.ability_probes.clear();
        self.detection.cloaked_ids.clear();
        let unit_n = self.units.len().min(self.abilities.rows.len());
        for ui in 0..unit_n {
            let u = self.units[ui];
            let row = &self.abilities.rows[ui];
            if row.cloak.active && u.hp > 0 {
                self.detection.cloaked_ids.push(u.id);
            }
            let d = row.detect;
            if u.hp <= 0
                || !(d.sensor_range > 0
                    || (u.kind == KIND_BASE && d.detect_disguise && d.detect_disguise_range > 0))
            {
                continue;
            }
            if self
                .detection
                .sensors
                .binary_search_by_key(&u.id, |r| r.id)
                .is_ok()
            {
                continue;
            }
            self.detection.ability_probes.push(u.id);
        }
    }

    /// A concealed mover passing a hostile detector at close quarters
    /// actually breaks cloak. Standing in a detector disk does not.
    pub(super) fn check_cloaked_entry(&mut self, ui: usize) {
        let Some(row) = self.abilities.rows.get(ui) else {
            return;
        };
        if !row.cloak.active {
            return;
        }
        let mover = self.units[ui];
        let mut ids = core::mem::take(&mut self.detection.cell_scratch);
        let mut exposed = false;
        'neighbors: for y in mover.y - 1..=mover.y + 1 {
            for x in mover.x - 1..=mover.x + 1 {
                if (x, y) == (mover.x, mover.y) || self.cell_index(x, y).is_none() {
                    continue;
                }
                self.collect_layers_at_cell(x, y, &mut ids);
                for &id in &ids {
                    let Some(i) = self.index_of(id) else {
                        continue;
                    };
                    if self.units[i].hp <= 0
                        || self.considers_friendly(
                            mover.side,
                            self.controlling_house(ui),
                            self.units[i].side,
                            self.controlling_house(i),
                        )
                    {
                        continue;
                    }
                    if self.abilities.rows.get(i).is_some_and(|r| r.detect.sensors)
                        || self
                            .detection
                            .sensors
                            .binary_search_by_key(&id, |r| r.id)
                            .is_ok_and(|index| self.detection.sensors[index].sensors)
                    {
                        exposed = true;
                        break 'neighbors;
                    }
                }
            }
        }
        self.detection.cell_scratch = ids;
        if exposed {
            if self.agents[ui].naval.dive_enabled() {
                self.emerge(mover.id);
            } else {
                self.detection_uncloak(mover.id);
            }
        }
    }

    fn tick_gaps(&mut self) {
        let n = self.detection.gaps.len();
        for i in 0..n {
            let id = self.detection.gaps[i].id;
            let Some(ui) = self.index_of(id) else {
                continue;
            };
            if !self.detector_ready(ui) {
                self.detection.gaps[i].refresh = 0;
                continue;
            }
            if self.detection.gaps[i].refresh > 0 {
                self.detection.gaps[i].refresh = self.detection.gaps[i].refresh.saturating_sub(1);
            }
            if self.detection.gaps[i].refresh == 0 {
                self.detection.gaps[i].refresh = GAP_REFRESH_TICKS;
                let owner = self.units[ui].side;
                let powered = self.detector_powered(ui, true);
                let pulse = GapPulse {
                    owner,
                    id,
                    x: self.units[ui].x,
                    y: self.units[ui].y,
                    radius: self.detection.gaps[i].radius,
                    powered,
                    spy_sat: self.detection.gaps[i].spy_sat,
                };
                self.detection.gap_pulses.push(pulse);
            }
        }
    }

    fn powered_detectors(&self, viewer: u8) -> impl Iterator<Item = (usize, u16)> + '_ {
        self.detection.psychics.iter().filter_map(move |sensor| {
            let i = self.index_of(sensor.id)?;
            (self.units[i].side == viewer
                && self.detector_ready(i)
                && self.detector_powered(i, true))
            .then_some((i, sensor.radius))
        })
    }

    pub fn has_psychic_coverage(&self, viewer: u8) -> bool {
        self.powered_detectors(viewer).next().is_some()
    }

    /// Read live orders on demand for visible actors. A hidden or dormant
    /// sensor does not require a periodic army scan or a second target list.
    pub fn psychic_intent(&self, viewer: u8, source: u32) -> Option<[i32; 3]> {
        let i = self.index_of(source)?;
        let unit = &self.units[i];
        if unit.hp <= 0 || unit.in_parasite_limbo() || self.allied(viewer, unit.side) {
            return None;
        }
        let agent = &self.agents[i];
        let order = agent.order;
        let point = if let Some(id) = agent.scan.tracking(order) {
            let ti = self.index_of(id)?;
            if self.units[ti].hp <= 0 || self.units[ti].in_parasite_limbo() {
                return None;
            }
            self.object_center_256(ti)
        } else {
            match order {
                Order::Repair { target } => {
                    let ti = self.index_of(target)?;
                    if self.units[ti].hp <= 0 {
                        return None;
                    }
                    self.object_center_256(ti)
                }
                Order::Move { x, y } | Order::AttackGround { x, y, .. } if self.in_bounds(x, y) => {
                    self.ground_aim_point(x, y)
                }
                _ => return None,
            }
        };
        // Compare truncated spatial distance in world units. Return one
        // endpoint even where the coverage of several sensors overlaps.
        let covered = self.powered_detectors(viewer).any(|(detector, radius)| {
            let center = self.object_center_256(detector);
            let limit = i64::from(radius) * 256 + 1;
            let mut distance = 0;
            for axis in 0..3 {
                let d = i64::from(point[axis]) - i64::from(center[axis]);
                if d.abs() >= limit {
                    return false;
                }
                distance += d * d;
            }
            distance < limit * limit
        });
        covered.then_some(point)
    }

    fn tick_radar_blackouts(&mut self) {
        let tick = self.tick;
        // A provider can finish building, change hands, or disappear without
        // an intervening power event. Visit only the sparse provider list.
        let mut providers = [false; HOUSE_SLOTS];
        let mut keep = 0;
        for index in 0..self.detection.radars.len() {
            let row = self.detection.radars[index];
            let Some(ui) = self.index_of(row.id) else {
                continue;
            };
            if self.units[ui].hp <= 0 || self.units[ui].kind != KIND_BASE {
                continue;
            }
            self.detection.radars[keep] = row;
            keep += 1;
            if let Some(ready) = providers.get_mut(usize::from(self.units[ui].side)) {
                *ready |= self.radar_provider_ready(ui, row);
            }
        }
        self.detection.radars.truncate(keep);
        for side in 0..=HOUSE_SIDE_MAX {
            let house = Detection::house(&self.detection.houses, side);
            let expired = house.blackout_until != 0 && tick >= house.blackout_until;
            if expired && let Some(h) = Detection::house_mut(&mut self.detection.houses, side) {
                h.blackout_until = 0;
            }
            let provider = providers[usize::from(side)];
            if expired || house.radar_on || provider {
                let online = self.radar_available(side, house.powered, provider);
                self.record_radar_state(side, online);
            }
        }
    }

    fn refresh_radar_for_side(&mut self, side: u8) {
        self.record_radar_state(side, self.radar_enabled(side));
    }

    fn record_radar_state(&mut self, side: u8, now: bool) {
        let was = Detection::house(&self.detection.houses, side).radar_on;
        if let Some(h) = Detection::house_mut(&mut self.detection.houses, side) {
            h.radar_on = now;
        }
        if was != now {
            let kind = if now {
                RadarEventKind::RadarOn
            } else {
                RadarEventKind::RadarOff
            };
            self.push_radar_pulse(kind, side, 0, 0);
        }
    }

    fn radar_provider_ready(&self, ui: usize, row: RadarRow) -> bool {
        !row.warped && !self.building_up(ui) && !self.is_warped(row.id)
    }

    fn side_has_radar_building(&self, side: u8) -> bool {
        self.detection.radars.iter().any(|row| {
            self.index_of(row.id).is_some_and(|ui| {
                self.units[ui].hp > 0
                    && self.units[ui].side == side
                    && self.units[ui].kind == KIND_BASE
                    && self.radar_provider_ready(ui, *row)
            })
        })
    }

    pub(super) fn detector_powered(&self, ui: usize, needs_power: bool) -> bool {
        if !needs_power {
            return true;
        }
        let side = self.units[ui].side;
        self.house_powered(ui)
            .unwrap_or_else(|| Detection::house(&self.detection.houses, side).powered)
    }

    /// A granted detector has no explicit stamp. Probe only those sources
    /// using the same open disk as SensorField, without rescanning the army.
    fn ability_probe_covers(&self, viewer: u8, x: i32, y: i32, disguise: bool) -> bool {
        self.detection.ability_probes.iter().any(|&id| {
            let Some(ui) = self.index_of(id) else {
                return false;
            };
            let unit = self.units[ui];
            if unit.side != viewer
                || unit.hp <= 0
                || !self.detector_powered(ui, unit.kind == KIND_BASE)
            {
                return false;
            }
            let Some(row) = self.abilities.rows.get(ui) else {
                return false;
            };
            let profile = row.detect;
            let radius = match disguise {
                true if unit.kind == KIND_BASE && profile.detect_disguise => {
                    u64::from(profile.detect_disguise_range)
                }
                false => u64::from(profile.sensor_range),
                _ => return false,
            };
            let (w, h) = self.structure_size(id).unwrap_or((1, 1));
            let dx = u64::from((unit.x + w / 2).abs_diff(x));
            let dy = u64::from((unit.y + h / 2).abs_diff(y));
            dx < radius && dy < radius && dx * dx + dy * dy < radius * radius
        })
    }

    /// Individual recognition does not require an area or reveal to other units.
    fn attacker_has_detect_disguise(&self, attacker: usize) -> bool {
        self.abilities
            .rows
            .get(attacker)
            .is_some_and(|r| r.detect.detect_disguise)
            || self
                .detection
                .sensors
                .binary_search_by_key(&self.units[attacker].id, |r| r.id)
                .is_ok_and(|i| self.detection.sensors[i].detect_disguise)
    }

    fn push_radar_pulse(&mut self, kind: RadarEventKind, side: u8, x: i32, y: i32) {
        self.push_radar_event(kind, side, (x, y), (x, y));
    }

    pub(super) fn push_radar_event(
        &mut self,
        kind: RadarEventKind,
        side: u8,
        (x, y): (i32, i32),
        source: (i32, i32),
    ) {
        self.detection.events.push(RadarPulse {
            kind,
            side,
            x,
            y,
            source,
            tick: self.tick,
        });
    }

    /// Stamp both channels on changes only. Debit the old owner and position even
    /// when the source has already moved, changed sides or been removed.
    fn adjust_sensor_coverage(&mut self, row: SensorRow, delta: i16) {
        let x = row.stamp_x + row.footprint_w / 2;
        let y = row.stamp_y + row.footprint_h / 2;
        for (fields, enabled, range) in [
            (
                &mut self.detection.sensor_fields,
                row.sensor_range > 0,
                row.sensor_range,
            ),
            (
                &mut self.detection.disguise_fields,
                row.detect_disguise,
                row.detect_disguise_range,
            ),
        ] {
            if enabled && range > 0 {
                Detection::field_mut(fields, row.stamp_side, self.width, self.height).stamp_disk(
                    x,
                    y,
                    i32::from(range),
                    delta,
                    delta < 0,
                );
            }
        }
    }

    fn unstamp_sensor_at(&mut self, index: usize) {
        let row = self.detection.sensors[index];
        if row.stamped {
            self.adjust_sensor_coverage(row, -1);
            self.detection.sensors[index].stamped = false;
        }
    }

    pub(super) fn restamp_sensor_id(&mut self, id: u32) {
        let Ok(i) = self.detection.sensors.binary_search_by_key(&id, |r| r.id) else {
            return;
        };
        self.restamp_sensor_at(i);
    }

    fn restamp_sensor_at(&mut self, index: usize) {
        let row = self.detection.sensors[index];
        let Some(ui) = self.index_of(row.id) else {
            self.unstamp_sensor_at(index);
            return;
        };
        if self.units[ui].hp <= 0 {
            self.unstamp_sensor_at(index);
            return;
        }
        if !self.detector_powered(ui, row.needs_power) {
            self.unstamp_sensor_at(index);
            return;
        }
        let side = self.units[ui].side;
        let x = self.units[ui].x;
        let y = self.units[ui].y;
        if row.stamped && row.stamp_x == x && row.stamp_y == y && row.stamp_side == side {
            return;
        }
        if row.stamped {
            self.unstamp_sensor_at(index);
        }
        let updated = SensorRow {
            stamp_x: x,
            stamp_y: y,
            stamp_side: side,
            stamped: true,
            ..row
        };
        self.adjust_sensor_coverage(updated, 1);
        self.detection.sensors[index] = updated;
    }

    /// Move / power / death: keep sensor cell counts aligned without full rebuild.
    fn sync_sensor_stamps(&mut self) {
        let n = self.detection.sensors.len();
        for i in 0..n {
            self.restamp_sensor_at(i);
        }
        // Ability-only detectors (no explicit row) still cover via range probe;
        // stamp only explicit rows to keep counts owner-stable.
    }
}

/// Minimum Chebyshev distance from `(tx,ty)` to any cell of the footprint.
fn min_chebyshev_footprint(x: i32, y: i32, footprint: (i32, i32), tx: i32, ty: i32) -> i32 {
    let (fw, fh) = (footprint.0.max(1), footprint.1.max(1));
    let mut best = i32::MAX;
    for oy in 0..fh {
        for ox in 0..fw {
            let d = chebyshev(x.saturating_add(ox), y.saturating_add(oy), tx, ty);
            if d < best {
                best = d;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests;
