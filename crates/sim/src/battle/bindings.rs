//! Unit assembly and parallel-row lifecycle for registered battle subsystems.
//!
//! Call [`Battle::assemble_unit`] after spawn / reinforce to bind weapons, abilities,
//! sensors, warheads, loco, and status in one deterministic pass.
//! Insert / cull hooks keep dense ability rows aligned with `units` / `agents`.

use super::abilities::UnitAbilityBind;
use super::control::{Special, WarheadEffects};
use super::motion::loco::{LocomotorKind, MoveZone};
use super::{Ballistics, Battle, KIND_BASE, KIND_INFANTRY, KIND_TANK, NavalProfile, UnitSpec};

#[derive(Clone, Copy, Debug)]
pub(super) enum BuildingGuard {
    Simple,
    Service(u32),
}

/// What one unit detects around itself.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SensorBind {
    pub sensors: bool,
    pub sensor_range: u16,
    pub detect_disguise: bool,
    pub detect_disguise_range: u16,
    /// Buildings detect only while their house has power.
    pub needs_power: bool,
    /// Ground plan that the ranges start from. Zero counts as one cell.
    pub footprint_w: i32,
    pub footprint_h: i32,
}

/// Optional locomotor bind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocoBind {
    pub kind: LocomotorKind,
    pub zone: MoveZone,
    pub crusher: bool,
    pub omni: bool,
    pub crush_walls: bool,
    pub balloon: bool,
    pub landable: bool,
}

impl Default for LocoBind {
    fn default() -> Self {
        Self {
            kind: LocomotorKind::Foot,
            zone: MoveZone::Ground,
            crusher: false,
            omni: false,
            crush_walls: false,
            balloon: false,
            landable: false,
        }
    }
}

/// Which status effects can reach a unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StatusBind {
    pub size: u8,
    pub parasiteable: bool,
    pub suppression_threshold: i32,
    pub drainable: bool,
    pub warpable: bool,
    pub bombable: bool,
    pub organic: bool,
    pub immune_psionics: bool,
    pub immune_poison: bool,
}

impl Default for StatusBind {
    fn default() -> Self {
        Self {
            size: 1,
            parasiteable: true,
            suppression_threshold: 0,
            drainable: false,
            warpable: true,
            bombable: true,
            organic: false,
            immune_psionics: false,
            immune_poison: false,
        }
    }
}

/// One-shot assembly pack. Absent options leave that subsystem untouched.
/// Gunner IFV weapon tables stay on [`Battle::configure_gunner`] (non-Copy mode list).
#[derive(Clone, Copy, Debug, Default)]
pub struct UnitAssembly {
    pub spec: Option<UnitSpec>,
    pub special: Option<Special>,
    pub naval: Option<NavalProfile>,
    pub abilities: Option<UnitAbilityBind>,
    pub sensors: Option<SensorBind>,
    pub loco: Option<LocoBind>,
    pub warhead_primary: Option<WarheadEffects>,
    pub warhead_secondary: Option<WarheadEffects>,
    pub ballistics: Option<(Ballistics, Ballistics)>,
    pub lift: Option<(u8, u8, u8)>,
    pub guard_range: Option<u16>,
    pub air_range_bonus_256: Option<i32>,
    pub no_passive: Option<bool>,
    pub wing_slots: Option<u8>,
    pub status: Option<StatusBind>,
    /// `Some(true)` marks OpenTopped; `Some(false)` clears.
    pub open_topped: Option<bool>,
    /// `(ifv_mode, open_weapon, fire_primary, fire_secondary)` → [`Battle::configure_rider`].
    /// `open_weapon`: -1 both, 0 primary, 1 secondary.
    pub rider: Option<(u8, i8, bool, bool)>,
}

impl Battle {
    /// Keep the current mission deadline across roster rebinds. Only unarmed
    /// buildings use this profile. Turrets keep their own acquisition clock.
    pub fn configure_building_guard(&mut self, id: u32, simple: bool, repair: bool, rate: u32) {
        let Some(ui) = self.index_of(id) else { return };
        if self.units[ui].kind != KIND_BASE {
            return;
        }
        self.agents[ui].building_guard = Some(if simple {
            BuildingGuard::Simple
        } else {
            BuildingGuard::Service(if repair { rate } else { rate.saturating_mul(3) })
        });
    }

    pub(super) fn visit_unarmed_building_guard(&mut self, ui: usize) {
        let delay = match self.agents[ui].building_guard {
            Some(BuildingGuard::Simple) => 100,
            Some(BuildingGuard::Service(period)) => {
                self.inspect_airport(ui);
                self.next_mission_interval(period)
            }
            None => return,
        };
        self.agents[ui].scan.visit = self.tick.saturating_add(delay);
    }

    /// Bind every supplied subsystem on a living unit. Returns false if missing / dead.
    /// Each present field is applied through the real configure entry for that module.
    pub fn assemble_unit(&mut self, id: u32, pack: UnitAssembly) -> bool {
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 {
            return false;
        }
        self.abilities.ensure_len(self.units.len());

        if let Some(spec) = pack.spec
            && !self.configure(id, spec)
        {
            return false;
        }
        if let Some(special) = pack.special
            && !self.configure_special(id, special)
        {
            return false;
        }
        if let Some(naval) = pack.naval
            && !self.configure_naval(id, naval)
        {
            return false;
        }
        if let Some(abilities) = pack.abilities
            && !self.configure_abilities(id, abilities)
        {
            return false;
        }
        if let Some(sensors) = pack.sensors
            && !self.configure_sensors(id, sensors)
        {
            return false;
        }
        if let Some(loco) = pack.loco
            && !self.bind_loco(id, loco)
        {
            return false;
        }
        if let Some(effects) = pack.warhead_primary
            && !self.configure_warhead(id, 0, effects)
        {
            return false;
        }
        if let Some(effects) = pack.warhead_secondary
            && !self.configure_warhead(id, 1, effects)
        {
            return false;
        }
        if let Some((primary, secondary)) = pack.ballistics
            && !self.configure_ballistics(id, primary, secondary)
        {
            return false;
        }
        if let Some((cap, limit, size)) = pack.lift
            && !self.configure_lift(id, cap, limit, size)
        {
            return false;
        }
        if pack.guard_range.is_some() || pack.no_passive.is_some() {
            let range = pack
                .guard_range
                .map(|r| i32::from(r) * 256)
                .unwrap_or_else(|| {
                    self.index_of(id)
                        .map(|i| self.agents[i].guard_range_256)
                        .unwrap_or(0)
                });
            let no_passive = pack.no_passive.unwrap_or_else(|| {
                self.index_of(id)
                    .map(|i| self.agents[i].no_passive)
                    .unwrap_or(false)
            });
            if !self.configure_guard_256(id, range, no_passive) {
                return false;
            }
        }
        if let Some(bonus) = pack.air_range_bonus_256
            && !self.configure_air_range_bonus(id, bonus)
        {
            return false;
        }
        if let Some(slots) = pack.wing_slots
            && let Some(i) = self.index_of(id)
        {
            self.agents[i].wing_slots = slots;
        }
        if let Some(status) = pack.status
            && !self.configure_status(id, status)
        {
            return false;
        }
        if let Some(enabled) = pack.open_topped
            && !self.configure_open_topped(id, enabled)
        {
            return false;
        }
        if let Some((ifv_mode, open_weapon, fire_primary, fire_secondary)) = pack.rider
            && !self.configure_rider(id, ifv_mode, open_weapon, fire_primary, fire_secondary)
        {
            return false;
        }
        true
    }

    /// Default assembly for a freshly spawned unit of `kind` on `side`.
    /// Applies kind-appropriate loco and empty ability row; does not invent rules stats.
    pub fn assemble_spawned(&mut self, id: u32, side: u8, kind: u8) -> bool {
        let loco = match kind {
            KIND_INFANTRY => LocoBind {
                kind: LocomotorKind::Foot,
                zone: MoveZone::Ground,
                ..LocoBind::default()
            },
            KIND_TANK => LocoBind {
                kind: LocomotorKind::Drive,
                zone: MoveZone::Ground,
                ..LocoBind::default()
            },
            KIND_BASE => LocoBind {
                kind: LocomotorKind::Foot,
                zone: MoveZone::Ground,
                ..LocoBind::default()
            },
            _ => LocoBind::default(),
        };
        let abilities = UnitAbilityBind {
            house_side: side,
            ..UnitAbilityBind::default()
        };
        self.assemble_unit(
            id,
            UnitAssembly {
                abilities: Some(abilities),
                loco: Some(loco),
                ..UnitAssembly::default()
            },
        )
    }

    /// Keep dense ability rows parallel after `units` / `agents` insert at `pos`.
    pub(super) fn on_unit_row_insert(&mut self, pos: usize) {
        self.reserve_flight_ids_through(self.units[pos].id);
        self.abilities.on_insert(pos);
    }

    /// Drop every per-id subsystem row before the unit leaves the living table.
    pub(super) fn forget_unit_systems(&mut self, id: u32) {
        self.column_drives.remove(&id);
        self.control.permanent.remove(&id);
        self.ground_path.discard_route(id);
        // Clear deck flag while the unit is still indexed (path tables + Motion).
        let _ = self.set_loco_bridge(id, false);
        // Death path: release sub-cell so stayers are not left blocked by a ghost.
        if let Some(ui) = self.index_of(id)
            && self.units[ui].kind == KIND_INFANTRY
        {
            let (x, y) = (self.units[ui].x, self.units[ui].y);
            self.infantry_release_at(id, x, y);
        }
        self.retire_launcher(id);
        self.status_forget(id);
        self.field_forget(id);
        self.detection_forget(id);
        self.cancel_unit_orders(&[id]);
        self.cancel_entry(&[id]);
        if self
            .index_of(id)
            .is_some_and(|ui| self.units[ui].kind == KIND_BASE)
        {
            self.entries.cloning_sites.retain(|&site| site != id);
            self.clear_entries_for_building(id);
        }
    }

    /// After a successful living insert: default loco / ability row for `id`.
    /// Call once the unit is indexed and occupancy / parallel rows are warm.
    /// Rejects zero ids (attacker `0` is reserved for unsourced destroy).
    pub(super) fn register_spawned_unit(&mut self, id: u32) -> bool {
        self.register_arrival(id, None)
    }

    /// Boarded passengers already own their report voice at disembarkation.
    pub(super) fn register_arrival(&mut self, id: u32, report: Option<u16>) -> bool {
        if id == 0 {
            return false;
        }
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        if self.units[ui].hp <= 0 {
            return false;
        }
        let side = self.units[ui].side;
        let kind = self.units[ui].kind;
        let x = self.units[ui].x;
        let y = self.units[ui].y;
        if !self.assemble_spawned(id, side, kind) {
            return false;
        }
        self.activate_object(ui);
        if kind == KIND_BASE {
            self.dirty_grid(ui);
            self.note_base_refresh(side, Some(id));
        }
        self.agents[ui].scan = super::targeting::PassiveScan::new(self.tick);
        self.agents[ui].report_variant = report.unwrap_or_else(|| self.allocate_unit_report());
        // Birth: claim a free sub-cell without covering a stayer.
        if kind == KIND_INFANTRY {
            let _ = self.infantry_claim_at(id, x, y, None);
        }
        true
    }

    fn bind_loco(&mut self, id: u32, loco: LocoBind) -> bool {
        if !self.configure_locomotor(id, loco.kind) {
            return false;
        }
        if let Some(i) = self.index_of(id) {
            self.agents[i].motion.zone = loco.zone as u8;
        }
        self.configure_loco_flags(
            id,
            loco.crusher,
            loco.omni,
            loco.crush_walls,
            loco.balloon,
            loco.landable,
        )
    }

    /// Ensure parallel tables match `units.len()` after construction.
    pub(super) fn sync_binding_rows(&mut self) {
        self.abilities.ensure_len(self.units.len());
    }
}

#[cfg(test)]
mod guard_tests {
    use super::*;
    use crate::battle::{SIDE_PLAYER, Unit};

    #[test]
    fn unarmed_guard_spends_jitter_only_when_service_is_due() {
        let mut b = Battle::new(
            3,
            3,
            alloc::vec![Unit {
                id: 1,
                kind: KIND_BASE,
                side: SIDE_PLAYER,
                hp: 100,
                x: 1,
                y: 1,
            }],
            alloc::vec![false; 9],
        );
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 100,
                damage: 0,
                targets: 0,
                range_256: 0,
                rof: 0,
                speed: 0,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        let mut rng = b.scenario_rng.clone();
        for (simple, repair, base) in [(true, false, 100), (false, true, 26), (false, false, 78)] {
            b.configure_building_guard(1, simple, repair, 26);
            b.tick = b.agents[0].scan.visit;
            b.base_defense();
            b.visit_building_guards();
            let jitter = if simple { 0 } else { rng.range(0..=2) };
            assert_eq!(b.agents[0].scan.visit, b.tick + base + jitter);
            b.configure_building_guard(1, simple, repair, 26);
            b.tick += 1;
            b.base_defense();
            b.visit_building_guards();
            assert_eq!(b.scenario_rng, rng);
        }
    }
}
