//! Match-side rule assembly and parallel-module bind / tick glue.
//!
//! Translates once-parsed [`Rules`] into sim subsystem binds (warheads, sensors,
//! status, abilities, field) and drives their open + per-tick order from the
//! session. Combat / stance / lift / turret stay on [`super::configure_techno`];
//! this module owns the C1 parallel rows those helpers do not cover.
//!
//! Baseline: `GameObjectFactory` techno bind + `Game.update` trait order
//! (objects → traits / gas / mutations → triggers).
//!
//! [`Battle::tick`] already advances field / abilities / order queues
//! once. Match only prepares centers before the sim tick, then drains
//! side-effects once afterward — never a second `tick_field` / `tick_abilities`
//! / `tick_order_queues`.

use std::collections::HashMap;

use rera21_sim::battle::{
    Battle, CrateGrant, GasParticleView, KIND_BASE, PowerupKind, SensorBind, StatusBind,
    WarheadEffects,
};
use rera21_sim::map::terrain::Grid as TerrainGrid;

use super::abilities::SessionAbilities;
use super::field::{FieldHost, FieldSink, MapPieces};
use super::vision::VisionBank;
use super::{Rules, Techno, UnitMeta};
use crate::rules::{AbilityProfile, WarheadProfile};

/// Humans / crates / seed captured at open for field rebinds.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FieldOpen {
    pub humans: u8,
    pub crates_appear: bool,
    pub seed: u32,
}

/// Player / seat context for ability crew tables and VisionBank layers.
#[derive(Clone, Debug, Default)]
pub struct BindContext {
    /// 0 Allied / 1 Soviet / 2 Yuri.
    pub faction: u8,
    /// Optional `[Countries]` id for side 0.
    pub country: Option<String>,
    /// Combatant sides that own a fog layer (skirmish seats / campaign 0+1).
    pub vision_sides: Vec<u8>,
    /// Map width / height for VisionBank (0 = skip bank).
    pub map_w: i32,
    pub map_h: i32,
    /// House power grid online at open.
    pub grid_powered: bool,
}

/// The imported ground of a map: land type and height of every cell, row by row.
#[derive(Clone, Copy)]
pub struct MapSurface<'a> {
    pub width: u16,
    pub height: u16,
    pub terrain: &'a [u8],
    pub levels: &'a [u8],
}

/// Session binder: abilities + field hosts and reusable scratch.
#[derive(Default)]
pub struct SessionBindings {
    pub abilities: SessionAbilities,
    pub field: FieldHost,
    /// Multi-faction fog layers (crate reveal / darkness by picker side).
    pub(super) broadcasts: super::vision::Broadcasts,
    vision_bank: Option<VisionBank>,
    open: FieldOpen,
    ctx: BindContext,
    /// True after a successful [`Self::open_with_context`].
    live: bool,
    /// Building id → (wall, insignificant); stamped at bind (no per-tick rules string lookup).
    building_marks: HashMap<u32, (bool, bool)>,
    /// Reused crate-grant drain buffer (Battle::tick already ran `tick_field`).
    pub(super) grant_scratch: Vec<CrateGrant>,
    /// Reused gas-event drain (clears sim buffer; presentation optional).
    gas_scratch: Vec<GasParticleView>,
}

impl SessionBindings {
    /// Open with faction / country / vision-bank / power-grid context.
    pub fn open_with_context(
        &mut self,
        battle: &mut Battle,
        rules: Option<&Rules>,
        meta: &HashMap<u32, UnitMeta>,
        open: FieldOpen,
        ctx: BindContext,
        abilities: SessionAbilities,
    ) {
        self.open = open;
        self.ctx = ctx;
        self.abilities = abilities;
        self.abilities.rebind_roster(battle, meta, rules);
        battle.detection_set_power(super::SIDE_PLAYER, self.ctx.grid_powered);
        self.field = FieldHost::bind(
            battle,
            rules,
            open.humans.max(1),
            open.crates_appear,
            open.seed,
        );
        self.field.bind_unit_flags(battle, meta, rules);
        self.broadcasts = Default::default();
        self.vision_bank = if self.ctx.map_w > 0 && self.ctx.map_h > 0 {
            let mut bank = VisionBank::new(self.ctx.map_w, self.ctx.map_h);
            if self.ctx.vision_sides.is_empty() {
                let _ = bank.ensure(0);
            } else {
                for &side in &self.ctx.vision_sides {
                    let _ = bank.ensure(side);
                }
            }
            Some(bank)
        } else {
            None
        };
        self.live = true;
        let _ = battle.detection_set_power(0, self.ctx.grid_powered);
        if self.ctx.grid_powered {
            battle.detection_refresh_power(0);
        }
        // Prefer Rules MakeInfantry duration over the abilities stand-in when set.
        self.bind_mutation_duration(battle, rules);
    }

    /// Override mutation animation duration from [`Rules::mutation_duration`].
    /// No-op when rules omit a duration or the mutant type is unbound.
    pub fn bind_mutation_duration(&mut self, battle: &mut Battle, rules: Option<&Rules>) {
        if !self.live {
            return;
        }
        let Some(rules) = rules else {
            return;
        };
        let duration = self.field.mutation_duration(Some(rules));
        if duration == 0 {
            return;
        }
        let (packed, _) = self.abilities.mutation_bind();
        if packed == 0 {
            return;
        }
        battle.set_mutation_animation(packed, duration);
    }

    /// Bind imported theater surface into the sim terrain grid (opening path).
    ///
    /// Builds a fresh [`TerrainGrid`] and calls [`Battle::bind_terrain`]. Bridge / wall decks
    /// are applied afterward via [`Self::seed_field`].
    pub fn bind_terrain(&self, battle: &mut Battle, surface: MapSurface<'_>) -> bool {
        if !self.live {
            return false;
        }
        let MapSurface {
            width,
            height,
            terrain,
            levels,
        } = surface;
        let Some(grid) = TerrainGrid::from_surface(width, height, terrain, levels) else {
            return false;
        };
        battle.bind_terrain(grid)
    }

    /// Authored map overlays / smudges / bridges after [`Self::open_with_context`].
    ///
    /// Without a terrain grid, the surface is bound first, so that bridges and
    /// walls find real land below them.
    pub fn seed_field(&self, battle: &mut Battle, surface: MapSurface<'_>, pieces: MapPieces<'_>) {
        if !self.live {
            return;
        }
        if battle.terrain_grid().is_none() {
            let _ = self.bind_terrain(battle, surface);
        }
        self.field.seed_map(battle, pieces);
    }

    /// Bind one living unit after spawn / reinforce / capture.
    ///
    /// Assumes [`super::configure_techno`] (or equivalent combat bind) already ran.
    /// Applies warheads → sensors / gap / radar / psychic → ability row → rad flag.
    pub fn bind_unit(
        &mut self,
        battle: &mut Battle,
        rules: Option<&Rules>,
        meta: &HashMap<u32, UnitMeta>,
        id: u32,
    ) -> bool {
        if !self.live {
            return false;
        }
        let Some(unit) = super::unit_by_sorted_id(battle.units(), id)
            .filter(|u| u.hp > 0)
            .copied()
        else {
            self.building_marks.remove(&id);
            return false;
        };
        let side = unit.side;
        let techno = meta
            .get(&id)
            .and_then(|m| m.type_id.as_deref())
            .and_then(|tid| rules.and_then(|r| r.get(tid)));
        self.broadcasts.bind(
            id,
            techno
                .filter(|t| unit.kind == KIND_BASE && t.reveal_to_all)
                .map(|t| t.sight),
        );
        if let Some(rules) = rules {
            if let Some(techno) = techno {
                bind_warheads(battle, rules, techno, id);
                bind_sensors(battle, rules, techno, id, unit.kind);
                bind_status(battle, rules, techno, id);
                if let Some(spec) = rules.rad_deploy(techno) {
                    let _ = battle.configure_rad_deploy_256(
                        id,
                        spec.level,
                        spec.radius_256,
                        spec.fire_once,
                        spec.undeploy_delay,
                    );
                }
                if unit.kind == KIND_BASE {
                    self.building_marks
                        .insert(id, (techno.wall, techno.insignificant));
                } else {
                    self.building_marks.remove(&id);
                }
            } else if unit.kind == KIND_BASE {
                self.building_marks.insert(id, (false, false));
            } else {
                self.building_marks.remove(&id);
            }
        } else if unit.kind == KIND_BASE {
            self.building_marks.insert(id, (false, false));
        } else {
            self.building_marks.remove(&id);
        }
        self.abilities.bind_unit(battle, meta, rules, id, side)
    }

    /// Return cached building marks, stamping once from rules when missing.
    /// Avoids per-tick string→rules lookups after the first observation.
    pub fn ensure_building_mark(
        &mut self,
        id: u32,
        kind: u8,
        meta: &HashMap<u32, UnitMeta>,
        rules: Option<&Rules>,
    ) -> (bool, bool) {
        if let Some(&flags) = self.building_marks.get(&id) {
            return flags;
        }
        if kind != KIND_BASE {
            return (false, false);
        }
        let flags = meta
            .get(&id)
            .and_then(|m| m.type_id.as_deref())
            .and_then(|tid| rules.and_then(|r| r.get(tid)))
            .map(|t| (t.wall, t.insignificant))
            .unwrap_or((false, false));
        self.building_marks.insert(id, flags);
        flags
    }

    /// Rebind the living roster (after mass spawn / tech rewrite).
    pub fn rebind_roster(
        &mut self,
        battle: &mut Battle,
        rules: Option<&Rules>,
        meta: &HashMap<u32, UnitMeta>,
    ) {
        if !self.live {
            return;
        }
        let ids: Vec<u32> = battle
            .units()
            .iter()
            .enumerate()
            .filter(|&(i, u)| u.hp > 0 && !battle.rocket_aircraft_at(i))
            .map(|(_, u)| u.id)
            .collect();
        for id in ids {
            let _ = self.bind_unit(battle, rules, meta, id);
        }
        self.field.bind_unit_flags(battle, meta, rules);
    }

    /// Before [`Battle::tick`]: refresh PowersUnit centers for the upcoming
    /// ability pass. Does not advance field / ability / order clocks.
    pub fn prepare_tick(
        &mut self,
        battle: &mut Battle,
        rules: Option<&Rules>,
        meta: &HashMap<u32, UnitMeta>,
        grid_powered: bool,
    ) {
        if !self.live {
            return;
        }
        let power_flipped = self.ctx.grid_powered != grid_powered;
        self.ctx.grid_powered = grid_powered;
        self.abilities
            .prepare_tick(battle, meta, rules, grid_powered);
        if power_flipped {
            battle.detection_refresh_power(0);
        }
    }

    /// After [`Battle::tick`]: drain field grants / gas once and capture ability
    /// pulses. Never re-enters `tick_field` / `tick_abilities` / order queues.
    pub fn settle_after_sim(
        &mut self,
        battle: &mut Battle,
        rules: Option<&Rules>,
        meta: &HashMap<u32, UnitMeta>,
        sink: &mut FieldSink<'_>,
        grid_powered: bool,
    ) {
        if !self.live {
            return;
        }
        self.ctx.grid_powered = grid_powered;
        self.drain_field_side_effects(battle, sink);
        self.abilities
            .settle_after_sim(battle, meta, rules, grid_powered);
    }

    fn drain_field_side_effects(&mut self, battle: &mut Battle, sink: &mut FieldSink<'_>) {
        // Grants were produced by the single `tick_field` inside Battle::tick.
        self.grant_scratch.clear();
        battle.field_drain_crate_grants(&mut self.grant_scratch);
        for &g in &self.grant_scratch {
            apply_crate_grant(sink, g);
        }
        // Clear gas pulses so the sim buffer cannot grow unbounded.
        self.gas_scratch.clear();
        battle.field_drain_gas_events(&mut self.gas_scratch);
        self.gas_scratch.clear();
    }

    pub fn abilities(&self) -> &SessionAbilities {
        &self.abilities
    }

    pub fn abilities_mut(&mut self) -> &mut SessionAbilities {
        &mut self.abilities
    }

    pub(super) fn refresh_broadcast_sight(&mut self, opening: bool) {
        if let Some(bank) = self.vision_bank.as_mut() {
            self.broadcasts.refresh_bank(bank, opening);
        }
    }

    pub fn vision_bank(&self) -> Option<&VisionBank> {
        self.vision_bank.as_ref()
    }

    pub fn vision_bank_mut(&mut self) -> Option<&mut VisionBank> {
        self.vision_bank.as_mut()
    }

    /// Apply Reveal / Darkness to the picker side's fog layer (and return whether
    /// the local player layer was touched so the session DTO can refresh).
    pub fn apply_side_sight(&mut self, side: u8, reveal: bool) -> bool {
        let Some(bank) = self.vision_bank.as_mut() else {
            return side == 0;
        };
        let layer = bank.ensure(side);
        if reveal {
            layer.apply_effect(crate::mission::SightEffect::RevealAll);
        } else {
            layer.apply_effect(crate::mission::SightEffect::Reset);
        }
        side == 0
    }

    /// Alliance-form shared-vision merge (never a per-frame full copy).
    /// Call from the session only on alliance form / open seed — not every tick.
    pub fn sync_shared_vision(&mut self, viewer: u8, peers: &[u8]) -> bool {
        self.vision_bank
            .as_mut()
            .is_some_and(|bank| bank.sync_shared(viewer, peers))
    }

    pub fn is_live(&self) -> bool {
        self.live
    }
}

/// Apply one crate grant to the session sink (picker side only).
fn apply_crate_grant(sink: &mut FieldSink<'_>, g: CrateGrant) {
    match g.kind {
        PowerupKind::Money => {
            (sink.add_credits)(g.side, g.data.max(0));
        }
        PowerupKind::Reveal => {
            (sink.reveal_map)(g.side);
        }
        PowerupKind::Darkness => {
            (sink.reset_shroud)(g.side);
        }
        PowerupKind::Tiberium => {
            let mut placed = 0u8;
            for dy in -2..=2 {
                for dx in -2..=2 {
                    if placed >= 6 {
                        return;
                    }
                    let x = i32::from(g.x).saturating_add(dx);
                    let y = i32::from(g.y).saturating_add(dy);
                    (sink.place_ore)(x, y, 3);
                    placed = placed.saturating_add(1);
                }
            }
        }
        // The session resolves the picker's house and settles these after the drain.
        PowerupKind::Icbm | PowerupKind::Unit => {}
        PowerupKind::Veteran
        | PowerupKind::Cloak
        | PowerupKind::Invulnerability
        | PowerupKind::HealBase
        | PowerupKind::Armor
        | PowerupKind::Firepower
        | PowerupKind::Speed
        | PowerupKind::Explosion
        | PowerupKind::Napalm
        | PowerupKind::Gas => {
            // Applied inside sim `grant_powerup`.
        }
        _ => {}
    }
}

/// Map a rules warhead into sim special-effect bits.
pub fn warhead_effects(profile: &WarheadProfile) -> WarheadEffects {
    WarheadEffects {
        infantry_death: profile.infantry_death,
        prone_damage_1000: Some(profile.prone_damage_1000),
        mind_control: profile.mind_control,
        temporal: profile.temporal,
        parasite: profile.parasite,
        psychedelic: profile.psychedelic,
        psychic_damage: profile.psychic_damage,
        poison: profile.poison,
        ivan_bomb: profile.ivan_bomb,
        bomb_disarm: profile.bomb_disarm,
        electric_assault: profile.electric_assault,
        is_locomotor: profile.is_locomotor,
        sonic: profile.sonic,
        makes_disguise: profile.makes_disguise,
        causes_delay_kill: profile.causes_delay_kill,
        culling: profile.culling,
        rocker: profile.rocker,
        penetrates_bunker: profile.penetrates_bunker,
        paralyzes: profile.paralyzes,
        delay_kill_frames: profile.delay_kill_frames,
        delay_kill_at_max_1000: profile.delay_kill_at_max_1000,
    }
}

/// Bind primary / secondary warhead specials for one techno.
pub fn bind_warheads(battle: &mut Battle, rules: &Rules, techno: &Techno, id: u32) {
    if let Some(profile) = rules.abilities(techno.index) {
        let drain = |name: &str| rules.weapon_flags(name).is_some_and(|f| f.drain_weapon);
        battle.configure_drain_weapon(
            id,
            drain(&profile.primary_weapon),
            drain(&profile.secondary_weapon),
        );
        battle.configure_area_deploy(id, profile.area_deploy);
        if let Some(slot) = profile.area_deploy {
            // A control weapon may bar the secondary from normal targeting.
            // Bind the self-targeted payload without granting a second attack.
            let exclusive = if slot == 1 && super::weapon_pair(techno).1.is_none() {
                techno
                    .secondary
                    .as_ref()
                    .map(|weapon| (super::weapon_to_spec(weapon), weapon.ballistics))
            } else {
                None
            };
            battle.configure_area_profile(
                id,
                profile.area_undeploy_delay,
                profile.area_pack_frames,
                exclusive,
            );
        }
    }
    if let Some(weapon) = techno.primary.as_ref()
        && let Some(profile) = rules.warhead(&weapon.warhead)
    {
        let _ = battle.configure_warhead(id, 0, warhead_effects(profile));
    }
    if let Some(weapon) = techno.secondary.as_ref()
        && let Some(profile) = rules.warhead(&weapon.warhead)
    {
        let _ = battle.configure_warhead(id, 1, warhead_effects(profile));
    }
}

/// Bind sensors / gap / radar / psychic from the ability profile.
pub fn bind_sensors(battle: &mut Battle, rules: &Rules, techno: &Techno, id: u32, kind: u8) {
    let Some(profile) = rules.abilities(techno.index) else {
        return;
    };
    let (fw, fh) = footprint_for(techno, kind);
    // Personal detection and the house's coverage radius are independent.
    // Ordinary sight never substitutes for an omitted sensor radius.
    let _ = battle.configure_sensors(
        id,
        SensorBind {
            sensors: profile.sensors,
            sensor_range: profile.sensors_sight,
            detect_disguise: profile.detect_disguise,
            detect_disguise_range: profile.detect_disguise_range,
            needs_power: techno.special.powered,
            footprint_w: fw,
            footprint_h: fh,
        },
    );
    if kind == KIND_BASE {
        let _ = battle.configure_spy_sat(id, profile.spy_sat);
    }
    if profile.gap_generator && profile.gap_radius_cells > 0 {
        let _ = battle.configure_gap(id, profile.gap_radius_cells, profile.spy_sat);
    }
    if profile.radar {
        let _ = battle.configure_radar(id, true, false);
    }
    if profile.psychic_detection_radius > 0 {
        let _ = battle.configure_psychic(id, profile.psychic_detection_radius);
    }
}

/// Bind status / immunity profile used by warhead gates.
pub fn bind_status(battle: &mut Battle, rules: &Rules, techno: &Techno, id: u32) {
    let profile = rules
        .abilities(techno.index)
        .cloned()
        .unwrap_or_else(AbilityProfile::default);
    let _ = battle.configure_status(
        id,
        StatusBind {
            size: techno.size,
            parasiteable: profile.parasiteable,
            suppression_threshold: profile.suppression_threshold,
            drainable: profile.drainable,
            warpable: profile.warpable,
            bombable: profile.bombable,
            organic: profile.organic,
            immune_psionics: profile.immune || techno.special.immune,
            immune_poison: profile.immune_to_poison,
        },
    );
    battle.configure_bomb_sight(id, profile.bomb_sight);
    battle.configure_drain_target(id, techno.refinery, techno.power > 0);
    if techno.kind == rera21_sim::battle::KIND_TANK {
        battle.configure_magnetic_motion(id, techno.lift_motion);
    }
    // Radiation immunity is a field row, not status — bind beside status.
    let _ = battle.field_set_rad_immune(id, profile.immune_to_radiation);
}

/// Human seat count for crate density (player + empty → 1).
pub fn human_seat_count(seats: &[(u8, u8)], campaign: bool) -> u8 {
    if campaign {
        return 1;
    }
    let humans = seats.iter().filter(|(_, cpu)| *cpu == 0).count();
    u8::try_from(humans.max(1)).unwrap_or(u8::MAX)
}

/// Ore / vein growth gates at session open.
///
/// Campaign mirrors Mission acts defaults (tiberium on / vein off) so actions
/// 85/86 can rewrite via [`super::harvest::Harvest::set_growth_flags`] each tick.
/// Skirmish uses `[MultiplayerDialogSettings].TiberiumGrows` (veins stay off).
pub fn growth_flags(rules: Option<&Rules>, campaign: bool) -> (bool, bool) {
    if campaign {
        return (true, false);
    }
    let tib = rules.map(|r| r.mp.tiberium_grows).unwrap_or(true);
    (tib, false)
}

/// CratesAppear: campaign maps author crates via triggers; skirmish uses MpDialog
/// when present, otherwise defaults on.
pub fn crates_appear(rules: Option<&Rules>, campaign: bool) -> bool {
    if campaign {
        return false;
    }
    rules.map(|r| r.mp.crates).unwrap_or(true)
}

fn footprint_for(techno: &Techno, kind: u8) -> (i32, i32) {
    if kind == KIND_BASE
        && let Some((w, h)) = techno.foundation
    {
        return (w.max(1), h.max(1));
    }
    (1, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::WarheadProfile;

    #[test]
    fn warhead_effects_maps_special_flags() {
        let profile = WarheadProfile {
            mind_control: true,
            temporal: true,
            poison: true,
            paralyzes: 30,
            delay_kill_frames: 15,
            delay_kill_at_max_1000: 500,
            ..WarheadProfile::default()
        };
        let e = warhead_effects(&profile);
        assert!(e.mind_control);
        assert!(e.temporal);
        assert!(e.poison);
        assert_eq!(e.paralyzes, 30);
        assert_eq!(e.delay_kill_frames, 15);
        assert!(e.consumes_detonation());
    }

    #[test]
    fn human_seat_count_defaults() {
        assert_eq!(human_seat_count(&[], false), 1);
        assert_eq!(human_seat_count(&[(0, 0); 30], false), 30);
        assert_eq!(human_seat_count(&[(0, 0), (1, 1)], false), 1);
        assert_eq!(human_seat_count(&[(0, 0), (1, 0)], false), 2);
        assert_eq!(human_seat_count(&[(0, 0)], true), 1);
    }

    #[test]
    fn crates_appear_campaign_off() {
        assert!(!crates_appear(None, true));
        assert!(crates_appear(None, false));
    }

    #[test]
    fn growth_flags_default_tiberium_only() {
        assert_eq!(growth_flags(None, false), (true, false));
        assert_eq!(growth_flags(None, true), (true, false));
    }
}
