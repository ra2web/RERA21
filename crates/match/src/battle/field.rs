//! Match binder for global map field simulation.
//!
//! Owns rules seeding and per-tick drive for sim `Battle::tick_field`. Applies
//! crate grant side-effects (credits / shroud / ore / clear-smudge / CreateCrate)
//! that live outside the sim kernel.
//!
//! Baseline: `MapRadiationTrait`, `CrateGeneratorTrait`, `MapLightingTrait`,
//! `Bridges` / `CabHutTrait`, `GasCloudSystem`, smudge / debris / overlay load.
//!
//! # Session wiring (integrator — outside this card's write set)
//!
//! In `crates/match/src/battle.rs`:
//! ```ignore
//! mod field;
//! // on Session:
//! field: field::FieldHost,
//! // open:
//! self.field = field::FieldHost::bind(battle, rules, humans, crates_appear, seed);
//! self.field.seed_map(battle, overlays, smudges, bridges);
//! self.field.bind_unit_flags(battle, &unit_meta, rules);
//! // each logic tick inside step():
//! self.field.tick(battle, &mut sink);
//! // after tick: drain_icbm_gifts → Support gift MultiMissile (cross-card)
//! // mission effects:
//! self.field.on_create_crate(battle, crate_type, x, y);
//! self.field.on_clear_smudges(battle);
//! // cab hut repair order:
//! battle.field_repair_bridge(hut_x, hut_y, max_hp);
//! ```
//!
//! ## Main-loop bind points
//!
//! | Phase | Entry |
//! |---|---|
//! | Open | [`FieldHost::bind`] → [`FieldHost::seed_map`] → [`FieldHost::bind_unit_flags`] |
//! | Per tick | [`FieldHost::tick`] (`Battle::tick_field` + grant drain) |
//! | CreateCrate | [`FieldHost::on_create_crate`] / [`spawn_crate_action`] |
//! | ClearSmudges | [`FieldHost::on_clear_smudges`] |
//! | Warhead rad | `battle.create_rad_site` |
//! | RadSiteWarhead | [`FieldHost::bind`] → `set_rad_site_warhead` (verses / Radiation) |
//! | Area-fire rad deploy | [`FieldHost::bind_unit_flags`] → `configure_rad_deploy`;
//!   deploy/undeploy via existing `toggle_stance` / `leave_stance` / `tick_field` |
//! | Cab hut | `battle.field_repair_bridge` |

use std::collections::HashMap;

use rera21_sim::battle::{
    Battle, CrateGrant, CrateRules, FieldCrate, FieldGlobals, FieldOverlay, FieldSmudge,
    GasParticleView, LightingState, PowerupKind, PowerupWeight, RadiationRules,
};

use super::{Rules, UnitMeta};

/// Re-export rule readers the session uses beside field bind (mutation / ICBM / intel).
pub use crate::rules::MpDialog;

/// Map overlays and scripted crate creation use the same ordered slots.
const CRATE_SLOTS: [PowerupKind; 19] = {
    use PowerupKind::*;
    [
        Money, Unit, HealBase, Cloak, Explosion, Napalm, Money, Darkness, Reveal,
        Armor, Speed, Firepower, Icbm, Invulnerability, Veteran, IonStorm, Gas, Tiberium, Pod,
    ]
};

/// Overlay data is an ordered map slot, independent of the runtime enum.
pub(super) fn seed_crate_overlays(
    battle: &mut Battle,
    rules: &Rules,
    campaign: bool,
    overlays: &mut Vec<(i32, i32, u16, u8)>,
) {
    use PowerupKind::*;
    if rules.crate_overlays.is_empty() {
        return;
    }
    overlays.retain(|&(x, y, id, data)| {
        let Some(&(water, solo)) = rules.crate_overlays.get(&id) else { return true };
        let default_slot = campaign && data == 0;
        let kind = if default_slot { Some(solo.unwrap_or(Money)) }
            else { CRATE_SLOTS.get(usize::from(data)).copied() };
        let credits = (default_slot && kind == Some(Money) && rules.crates.solo_credits > 0)
            .then_some(rules.crates.solo_credits);
        !battle.field_seed_crate(x, y, kind, water, credits)
    });
}

impl super::BattleSession {
    pub(super) fn credit_pickup(&mut self, side: u8, amount: i32) {
        if amount <= 0 {
            return;
        }
        let players = self.settlement.players_mut();
        let balance = if side == 0 {
            let Some(battle) = &mut self.battle else { return };
            let value = battle.credits().saturating_add(amount as u32);
            battle.set_economy(value);
            value
        } else if let Some(opp) = self.opponents.iter_mut().find(|o| o.side() == side) {
            opp.apply_credit_delta(amount);
            opp.credits()
        } else {
            players.seat(side).credits.saturating_add(amount as u32)
        };
        players.set_credits(side, balance);
    }

    fn reward_type(&mut self, grant: CrateGrant) -> Option<u16> {
        let rules = self.rules.as_ref()?;
        if let Some(index) = rules.crate_unit {
            return Some(index);
        }
        let battle = self.battle.as_mut()?;
        let country = self.bindings.abilities().unit_country(battle, grant.picker, grant.side);
        let owned = |list: &[String]| battle.units().iter().any(|u| {
            u.side == grant.side && u.hp > 0 && self.unit_meta.get(&u.id)
                .and_then(|m| m.type_id.as_deref())
                .is_some_and(|name| list.iter().take(2).any(|id| id.eq_ignore_ascii_case(name)))
        });
        if owned(&rules.build_refinery) && !owned(&rules.harvester_units) {
            if let Some(t) = rules.harvester_units.iter().filter_map(|id| rules.get(id))
                .find(|t| t.kind == 1 && (t.owner.is_empty()
                    || country.is_some_and(|c| t.owner.iter().any(|id| id.eq_ignore_ascii_case(c)))))
            {
                return Some(t.index);
            }
        }
        let human = self.settlement.players().seat(grant.side).cpu == 0;
        let pool = rules.crate_candidates.iter().filter(|(_, base)| !*base || human);
        let last = pool.clone().count().checked_sub(1)?;
        let slot = battle.next_ai_choice(0..=last as u32);
        pool.into_iter().nth(slot as usize).map(|&(index, _)| index)
    }

    pub(super) fn award_crate_vehicle(&mut self, grant: CrateGrant) {
        let placed = self.reward_type(grant).is_some_and(|index| {
            let Some(t) = self.rules.as_ref().and_then(|rules| rules.get_by_index(index)) else {
                return false;
            };
            self.place_mobile(
                grant.side, i32::from(grant.x), i32::from(grant.y), t.id.clone(),
                t.strength.max(1), t.sight, t.kind, t.mobility,
            )
        });
        if let Some(battle) = &mut self.battle {
            let credits = battle.field_finish_unit_reward(grant, placed);
            self.credit_pickup(grant.side, credits);
        }
    }
}

/// Credit / shroud / ore hooks the session supplies each tick.
///
/// All grants are keyed by the **picker side** (`CrateGrant.side`) so rewards and
/// vision land on the collecting house — never a global full-map reassignment.
pub struct FieldSink<'a> {
    /// Add credits to the picker combatant side.
    pub add_credits: &'a mut dyn FnMut(u8, i32),
    /// Reveal whole map for the picker side (Reveal crate).
    pub reveal_map: &'a mut dyn FnMut(u8),
    /// Reset shroud for the picker side (Darkness crate).
    pub reset_shroud: &'a mut dyn FnMut(u8),
    /// Place ore bail at one cell (Tiberium crate); value = bail count.
    /// Session must upsert a single cell — never clear unrelated ore.
    pub place_ore: &'a mut dyn FnMut(i32, i32, u8),
}

/// Match-owned field driver.
#[derive(Debug, Default)]
pub struct FieldHost {
    bound: bool,
    crates_appear: bool,
    /// MpDialog / map rule: bridge collapse enabled (session may gate damage).
    bridge_destruction: bool,
    bridge_strength: u16,
    /// Resolved mineral growth pulse interval (Riparius / GrowthRate / 300).
    mineral_pulse: u32,
    grant_buf: Vec<CrateGrant>,
    gas_buf: Vec<GasParticleView>,
    gas_view: Vec<GasParticleView>,
    /// ICBM crate gifts awaiting Support MultiMissile grant (cross-card).
    icbm_gifts: Vec<u8>,
}

impl FieldHost {
    /// Push radiation / crate / lighting knobs onto the battle field tables.
    pub fn bind(
        battle: &mut Battle,
        rules: Option<&Rules>,
        humans: u8,
        crates_appear: bool,
        seed: u32,
    ) -> Self {
        battle.bind_wall_types(rules.map_or(&[], |r| r.overlay_walls.as_slice()));
        let rad = radiation_from_rules(rules);
        battle.set_radiation_rules(rad);
        bind_rad_site_warhead(battle, rules);
        let crate_rules = crate_rules_from_rules(rules);
        battle.field_configure_crates(crate_rules, humans.max(1), crates_appear, seed);
        let invuln = rules
            .map(|r| r.general.combat.iron_curtain_frames)
            .unwrap_or(0);
        if invuln > 0 {
            battle.field_set_invuln_ticks(invuln);
        }
        battle.field_set_powerups(&powerups_from_rules(rules));
        let (rate, step) = ambient_from_rules(rules);
        battle.field_set_globals(FieldGlobals {
            ambient_change_rate_1000: rate,
            ambient_change_step_1000: step,
        });
        battle.field_set_lighting(LightingState::default());
        let bridge_destruction = rules.map(|r| r.mp.bridge_destruction).unwrap_or(true);
        let mineral_pulse = rules
            .map(Rules::mineral_growth_interval)
            .unwrap_or(300)
            .max(1);
        Self {
            bound: true,
            crates_appear,
            bridge_destruction,
            bridge_strength: rules.map_or(1000, |r| r.general.combat.bridge_strength),
            mineral_pulse,
            grant_buf: Vec::new(),
            gas_buf: Vec::new(),
            gas_view: Vec::new(),
            icbm_gifts: Vec::new(),
        }
    }

    /// Seed authored overlays / smudges / bridge pieces from the map pack.
    pub fn seed_map(
        &self,
        battle: &mut Battle,
        overlays: &[(i32, i32, u16, u8)],
        smudges: &[(i32, i32, u16, u8, u8, bool, bool)],
        bridges: &[(i32, i32, u16, u16)],
    ) {
        if !self.bound {
            return;
        }
        battle.configure_bridge_damage(self.bridge_destruction, self.bridge_strength);
        battle.field_seed_bridges(overlays, self.bridge_strength);
        for &(x, y, id, value) in overlays {
            if is_bridge_overlay(id) {
                continue;
            }
            let wall = battle.wall_type(id);
            let wall_hp = wall.map_or(0, |w| w.strength);
            let crushable = wall.is_some_and(|w| w.crushable);
            let overlay = FieldOverlay {
                x: x as i16,
                y: y as i16,
                overlay_id: id,
                value,
                wall_hp,
            };
            let _ = battle.field_add_overlay_with_crushability(overlay, crushable);
        }
        for &(x, y, kind, w, h, crater, burn) in smudges {
            let _ = battle.field_add_smudge(FieldSmudge {
                x: x as i16,
                y: y as i16,
                kind,
                width: w.max(1),
                height: h.max(1),
                crater,
                burn,
            });
        }
        for &(x, y, overlay_id, max_hp) in bridges {
            let _ = battle.field_add_bridge(x, y, overlay_id, max_hp.max(1));
        }
    }

    /// Bind radiation immunity and area-fire rad-deploy profiles from rules.
    pub fn bind_unit_flags(
        &self,
        battle: &mut Battle,
        meta: &HashMap<u32, UnitMeta>,
        rules: Option<&Rules>,
    ) {
        if !self.bound {
            return;
        }
        let Some(rules) = rules else {
            return;
        };
        let ids: Vec<u32> = battle.units().iter().filter(|u| u.hp > 0).map(|u| u.id).collect();
        for id in ids {
            let Some(m) = meta.get(&id) else {
                continue;
            };
            let Some(type_id) = m.type_id.as_deref() else {
                continue;
            };
            let Some(techno) = rules.get(type_id) else {
                continue;
            };
            let immune = rules
                .abilities(techno.index)
                .map(|a| a.immune_to_radiation)
                .unwrap_or(false);
            let _ = battle.field_set_rad_immune(id, immune);
            if let Some(spec) = rules.rad_deploy(techno) {
                let _ = battle.configure_rad_deploy_256(
                    id,
                    spec.level,
                    spec.radius_256,
                    spec.fire_once,
                    spec.undeploy_delay,
                );
            }
        }
    }

    /// Per-tick field advance + grant application.
    pub fn tick(&mut self, battle: &mut Battle, sink: &mut FieldSink<'_>) {
        if !self.bound {
            return;
        }
        battle.tick_field();
        self.grant_buf.clear();
        battle.field_drain_crate_grants(&mut self.grant_buf);
        for g in self.grant_buf.drain(..) {
            apply_grant(sink, &mut self.icbm_gifts, g);
        }
        self.gas_buf.clear();
        battle.field_drain_gas_events(&mut self.gas_buf);
        self.gas_view.append(&mut self.gas_buf);
    }

    /// Take gas presentation pulses for the HUD snapshot.
    pub fn take_gas_view(&mut self) -> Vec<GasParticleView> {
        core::mem::take(&mut self.gas_view)
    }

    /// Drain ICBM crate gifts (sides). Session should gift MultiMissile via Support.
    pub fn drain_icbm_gifts(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.icbm_gifts)
    }

    /// Mission / trigger CreateCrate (action 108).
    pub fn on_create_crate(
        &self,
        battle: &mut Battle,
        crate_type: u32,
        x: i32,
        y: i32,
    ) -> bool {
        if !self.bound {
            return false;
        }
        spawn_crate_action(battle, crate_type, x, y, self.crates_appear)
    }

    /// Mission ClearAllSmudges (action 118).
    pub fn on_clear_smudges(&self, battle: &mut Battle) {
        if self.bound {
            battle.field_clear_smudges();
        }
    }

    /// Living crates for HUD / debug.
    pub fn crates<'a>(&self, battle: &'a Battle) -> &'a [FieldCrate] {
        battle.field_crates()
    }

    /// ICBM crate type / anim from rules (`Rules::icbm_type`); empty when unbound.
    pub fn icbm_type<'a>(&self, rules: Option<&'a Rules>) -> &'a str {
        rules.map(Rules::icbm_type).unwrap_or("")
    }

    /// AllyReveal / intel-share seed from rules.
    pub fn intel_share(&self, rules: Option<&Rules>) -> bool {
        rules.map(Rules::intel_share).unwrap_or(false)
    }

    /// Mutation MakeInfantry duration ticks from rules.
    pub fn mutation_duration(&self, rules: Option<&Rules>) -> u32 {
        rules.map(Rules::mutation_duration).unwrap_or(0)
    }

    /// Mineral growth pulse interval for harvest/ore callers.
    /// Prefers the interval captured at [`Self::bind`]; falls back to rules / 300.
    pub fn mineral_growth_interval(&self, rules: Option<&Rules>) -> u32 {
        if self.bound && self.mineral_pulse > 0 {
            return self.mineral_pulse;
        }
        rules
            .map(Rules::mineral_growth_interval)
            .unwrap_or(300)
            .max(1)
    }

    /// Whether map / MpDialog allows bridge collapse (session damage gate).
    pub fn bridge_destruction(&self) -> bool {
        self.bridge_destruction
    }

    /// CratesAppear latch from open (campaign triggers still spawn via CreateCrate).
    pub fn crates_appear(&self) -> bool {
        self.crates_appear
    }
}

/// An occupied ground cell can forbid entry while still accepting a
/// movement order. The pathfinder chooses the reachable approach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneryAction {
    Approach,
    NoAction,
    Attack { in_range: bool },
}

impl super::BattleSession {
    /// Pick the live footprint, never the sprite bounds or occupation mask.
    /// An absent or unexplored object leaves the ordinary cell action intact.
    pub fn scenery_action(
        &self,
        ids: &[u32],
        x: i32,
        y: i32,
        force: bool,
    ) -> Option<SceneryAction> {
        let battle = self.battle.as_ref()?;
        let object = battle.terrain_grid()?.object_at(x, y)?;
        if !self.explored_cell(x, y) {
            return None;
        }
        let owner = battle.cell_pointer_member(ids, x, y)?;
        if self.rules.as_ref().is_some_and(|rules| {
            super::techno_for(&self.unit_meta, rules, owner)
                .is_some_and(|unit| rules.aircraft_type(unit.index))
        }) {
            return None;
        }
        if !object.immune {
            let reach = if force || object.legal_target {
                battle.ground_attack_reach(ids, x, y)
            } else {
                battle.terrain_fire_reach(ids, x, y)
            };
            if let Some(in_range) = reach {
                return Some(SceneryAction::Attack { in_range });
            }
        }
        let actor = super::unit_by_sorted_id(battle.units(), owner)?;
        Some(
            if actor.kind == super::KIND_BASE || self.in_tank_berth(owner) {
                SceneryAction::NoAction
            } else {
                SceneryAction::Approach
            },
        )
    }

    /// The authored sprite stays under unexplored shroud until the cell is revealed.
    pub fn scenery_visible(&self, x: i32, y: i32) -> bool {
        self.battle.as_ref().and_then(|b| b.terrain_grid())
            .is_none_or(|grid| !grid.object_destroyed(x, y) || !self.explored_cell(x, y))
    }

    /// Live state of a destructible map wall. Keep the authored frame for
    /// unbound terrain, other overlay types and cells still under shroud.
    pub fn wall_overlay(&self, x: i32, y: i32, id: u8) -> Option<bool> {
        let battle = self.battle.as_ref()?;
        battle.wall_type(id.into())?;
        if !self.explored_cell(x, y) {
            return None;
        }
        let cell = battle.terrain_grid()?.get(x, y)?;
        Some(cell.wall && cell.wall_hp > 0 && battle.wall_owner(x, y).is_none()
            && battle.field_wall(x, y).is_some_and(|wall| wall.overlay_id == u16::from(id)))
    }

    pub fn wall_frame(&self, x: i32, y: i32, id: u8) -> Option<u8> {
        let battle = self.battle.as_ref()?;
        let wall = battle.field_wall(x, y)?;
        (wall.overlay_id == u16::from(id) && battle.wall_owner(x, y).is_none()
            && self.explored_cell(x, y)).then_some(wall.value)
    }

    pub fn wall_at(&self, x: i32, y: i32) -> bool {
        self.battle.as_ref().is_some_and(|b| b.field_wall(x, y).is_some())
            && self.explored_cell(x, y)
    }

    /// Visible placed walls only, inclusive bounds. Coordinates, overlay, frame, owner.
    pub fn wall_segments(
        &self, min: (i32, i32), max: (i32, i32),
    ) -> impl Iterator<Item = (i32, i32, u8, u8, u8)> + '_ {
        self.battle.iter().flat_map(move |b| b.placed_walls(min, max))
            .filter_map(move |(wall, owner)| {
                let (x, y) = (i32::from(wall.x), i32::from(wall.y));
                let id = u8::try_from(wall.overlay_id).ok()?;
                self.explored_cell(x, y).then_some((x, y, id, wall.value, owner))
            })
    }

    /// Sheets that may enter play via construction, including other houses.
    pub fn construction_wall_ids(&self) -> impl Iterator<Item = u8> + '_ {
        self.rules.iter().flat_map(|rules| {
            rules.iter().filter_map(move |techno| {
                u8::try_from(rules.wall_material(techno)?.overlay).ok()
            })
        })
    }

    pub fn is_wall_type(&self, type_id: &str) -> bool {
        self.rules.as_ref().is_some_and(|r| r.get(type_id).and_then(|t| r.wall_material(t)).is_some())
    }

    pub fn can_place_wall(&self, x: i32, y: i32) -> bool {
        self.battle.as_ref().is_some_and(|b| b.can_place_wall(x, y)) && self.explored_cell(x, y)
    }

    /// Additional cells only. The caller handles ordinary origin adjacency and tint.
    pub fn wall_preview(&self, type_id: &str, x: i32, y: i32, mut emit: impl FnMut(i32, i32)) {
        let (Some(b), Some(rules)) = (&self.battle, &self.rules) else { return };
        let Some(wall) = rules.get(type_id).and_then(|t| rules.wall_material(t)) else { return };
        b.preview_wall(wall, super::SIDE_PLAYER, x, y, |cx, cy| {
            if self.explored_cell(cx, cy) {
                emit(cx, cy);
            }
        });
    }

    pub fn can_sell_wall(&self, x: i32, y: i32) -> bool {
        self.battle.as_ref().is_some_and(|b| {
            b.wall_owner(x, y) == Some(super::SIDE_PLAYER)
                && b.field_wall(x, y).and_then(|o| b.wall_type(o.overlay_id)).is_some_and(|w| w.sellable)
        }) && self.explored_cell(x, y)
    }
}

/// Action 108 / mission CreateCrate entry (usable without a live [`FieldHost`]).
///
/// `regen` controls expiry and random refill.
pub fn spawn_crate_action(
    battle: &mut Battle,
    crate_type: u32,
    x: i32,
    y: i32,
    regen: bool,
) -> bool {
    match CRATE_SLOTS.get(crate_type as usize).copied() {
        Some(PowerupKind::Invulnerability | PowerupKind::IonStorm | PowerupKind::Pod) => false,
        Some(kind) => battle.field_spawn_scripted_crate(x, y, kind, crate_type == 0, regen),
        None => battle.field_spawn_random_crate(x, y, false, regen),
    }
}

fn apply_grant(sink: &mut FieldSink<'_>, icbm: &mut Vec<u8>, g: CrateGrant) {
    // Every branch honours g.side — picker house, not a global broadcast.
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
            // Up to 6 neighbouring cells; each call is a single-cell upsert.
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
        PowerupKind::Icbm => {
            // Cross-card: session drains via FieldHost::drain_icbm_gifts → Support gift.
            if !icbm.contains(&g.side) {
                icbm.push(g.side);
            }
        }
        PowerupKind::Unit
        | PowerupKind::Veteran
        | PowerupKind::Cloak
        | PowerupKind::Invulnerability
        | PowerupKind::HealBase
        | PowerupKind::Armor
        | PowerupKind::Firepower
        | PowerupKind::Speed
        | PowerupKind::Explosion
        | PowerupKind::Napalm
        | PowerupKind::Gas => {
            // Applied inside sim `grant_powerup` (unit / upgrade / stealth / invuln / blast).
        }
        _ => {}
    }
}

fn default_powerups() -> Vec<PowerupWeight> {
    vec![
        PowerupWeight {
            kind: PowerupKind::Money,
            shares: 50,
            water_ok: true,
            data: 2000,
        },
        PowerupWeight {
            kind: PowerupKind::HealBase,
            shares: 10,
            water_ok: false,
            data: 0,
        },
        PowerupWeight {
            kind: PowerupKind::Armor,
            shares: 5,
            water_ok: false,
            data: 1500,
        },
        PowerupWeight {
            kind: PowerupKind::Firepower,
            shares: 5,
            water_ok: false,
            data: 1500,
        },
        PowerupWeight {
            kind: PowerupKind::Speed,
            shares: 5,
            water_ok: false,
            data: 1500,
        },
        PowerupWeight {
            kind: PowerupKind::Reveal,
            shares: 5,
            water_ok: true,
            data: 0,
        },
        PowerupWeight {
            kind: PowerupKind::Darkness,
            shares: 3,
            water_ok: true,
            data: 0,
        },
        PowerupWeight {
            kind: PowerupKind::Veteran,
            shares: 5,
            water_ok: false,
            data: 1,
        },
        PowerupWeight {
            kind: PowerupKind::Unit,
            shares: 10,
            water_ok: false,
            data: 0,
        },
        PowerupWeight {
            kind: PowerupKind::Cloak,
            shares: 3,
            water_ok: false,
            data: 0,
        },
        PowerupWeight {
            kind: PowerupKind::Invulnerability,
            shares: 2,
            water_ok: false,
            data: 0,
        },
        PowerupWeight {
            kind: PowerupKind::Icbm,
            shares: 2,
            water_ok: false,
            data: 0,
        },
        PowerupWeight {
            kind: PowerupKind::Explosion,
            shares: 5,
            water_ok: true,
            data: 500,
        },
        PowerupWeight {
            kind: PowerupKind::Napalm,
            shares: 2,
            water_ok: true,
            data: 500,
        },
        PowerupWeight {
            kind: PowerupKind::Tiberium,
            shares: 3,
            water_ok: false,
            data: 0,
        },
    ]
}

/// Prefer indexed `[Powerups]`; fall back to classic default shares when empty.
fn powerups_from_rules(rules: Option<&Rules>) -> Vec<PowerupWeight> {
    let Some(rules) = rules else {
        return default_powerups();
    };
    let rows = rules.powerups();
    if rows.is_empty() {
        return default_powerups();
    }
    rows.to_vec()
}

fn crate_rules_from_rules(rules: Option<&Rules>) -> CrateRules {
    rules.map(|r| r.crates).unwrap_or_default()
}

fn radiation_from_rules(rules: Option<&Rules>) -> RadiationRules {
    rules.map(|r| r.radiation).unwrap_or_default()
}

/// Resolve `[Radiation] RadSiteWarhead` verses onto the battle field.
///
/// Empty / missing name falls back to classic `RadSite`. Missing warhead section
/// leaves the sim defaults (100% verses, radiation flag on).
fn bind_rad_site_warhead(battle: &mut Battle, rules: Option<&Rules>) {
    let Some(rules) = rules else {
        return;
    };
    let named = rules.general.radiation.site_warhead.as_str();
    let key = if named.is_empty() { "RadSite" } else { named };
    let Some(wh) = rules.warhead(key) else {
        return;
    };
    let mut verses = [1000i32; 11];
    for (i, &v) in wh.verses.iter().take(11).enumerate() {
        verses[i] = v;
    }
    battle.set_rad_site_warhead(verses, wh.radiation);
    battle.set_site_death(wh.infantry_death);
}

fn ambient_from_rules(rules: Option<&Rules>) -> (u16, u16) {
    rules
        .map(|r| r.ambient_change())
        .unwrap_or((100, 10))
}

fn is_bridge_overlay(id: u16) -> bool {
    (24..=25).contains(&id)
        || (74..=99).contains(&id)
        || (205..=230).contains(&id)
        || (237..=238).contains(&id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Rules, Sections};
    use rera21_sim::battle::{KIND_INFANTRY, SIDE_ENEMY, SIDE_PLAYER, Unit, default_hp};
    use std::collections::HashMap;

    fn sections(entries: &[(&str, &[(&str, &str)])]) -> Sections {
        let mut map = Sections::new();
        for (name, pairs) in entries {
            map.insert(
                (*name).to_string(),
                pairs
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
            );
        }
        map
    }

    #[test]
    fn reward_vehicle_binds_the_named_type_and_pays_the_correct_house() {
        let rules = Rules::new(&sections(&[
            ("VehicleTypes", &[("1", "Scout"), ("2", "Heavy")]),
            ("Scout", &[("Strength", "80"), ("CrateGoodie", "yes")]),
            ("Heavy", &[("Strength", "410"), ("CrateGoodie", "no")]),
            ("CrateRules", &[("UnitCrateType", "Heavy")]),
        ]));
        let mut session = super::super::BattleSession::new();
        let picker = Unit { id: 1, x: 3, y: 3, hp: 80, side: SIDE_ENEMY, kind: KIND_INFANTRY };
        session.battle = Some(Battle::new(7, 7, vec![picker], vec![false; 49]));
        session.rules = Some(rules);
        session.next_id = 2;
        session.opponents.push(super::super::opponent::Opponent::for_side(100, SIDE_ENEMY, 2));
        session.settlement.players_mut().add_seat(SIDE_ENEMY, 0, 2);
        let credits = session.battle.as_ref().unwrap().credits();
        session.credit_pickup(SIDE_ENEMY, 400);
        assert_eq!(session.opponents[0].credits(), 500);
        assert_eq!(session.settlement.players().seat(SIDE_ENEMY).credits, 500);
        assert_eq!(session.battle.as_ref().unwrap().credits(), credits);
        let grant = CrateGrant { picker: 1, x: 3, y: 3, side: SIDE_ENEMY, kind: PowerupKind::Unit, data: 0 };
        session.award_crate_vehicle(grant);
        let b = session.battle.as_ref().unwrap();
        assert_eq!(b.units().len(), 2);
        assert_eq!(b.units()[1].hp, 410);
        assert_eq!(b.units()[1].side, SIDE_ENEMY);
        assert_eq!(session.unit_meta[&2].type_id.as_deref(), Some("Heavy"));
        assert_eq!(b.combat_visuals().len(), 1);
        session.rules.as_mut().unwrap().crate_unit = None;
        let index = session.reward_type(grant).unwrap();
        assert_eq!(session.rules.as_ref().unwrap().get_by_index(index).unwrap().id, "Scout");
    }

    #[test]
    fn scripted_crates_and_map_slots_keep_payloads_even_with_zero_random_weight() {
        let rules = Rules::new(&sections(&[
            ("OverlayTypes", &[("1", "Chest")]),
            ("Chest", &[("Crate", "yes")]),
            ("CrateRules", &[("CrateImg", "Chest"), ("SoloCrateMoney", "654")]),
            ("Powerups", &[("Speed", "0,Faster,yes,2"), ("Money", "1,Coin,yes,1250.0")]),
        ]));
        let unit = Unit { id: 1, x: 0, y: 0, hp: 80, side: SIDE_PLAYER, kind: KIND_INFANTRY };
        let mut b = Battle::new(5, 1, vec![unit], vec![false; 5]);
        let host = FieldHost::bind(&mut b, Some(&rules), 1, false, 3);
        let mut overlays = vec![(1, 0, 0, 10)];
        seed_crate_overlays(&mut b, &rules, true, &mut overlays);
        assert!(overlays.is_empty());
        assert!(host.on_create_crate(&mut b, 10, 2, 0));
        assert!(host.on_create_crate(&mut b, 0, 3, 0));
        let rows = b.field_crates();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].data, 2000);
        assert_eq!(rows[1].data, rows[0].data);
        assert_eq!(rows[2].data, 1250);
        assert_eq!(rows[2].fixed_credits, Some(654));
    }

    #[test]
    fn map_crate_slots_resolve_art_and_pay_a_single_fixed_solo_grant() {
        let rules = Rules::new(&sections(&[
            ("OverlayTypes", &[("1", "Stone"), ("3", "Chest")]),
            ("Chest", &[("Crate", "yes")]),
            ("CrateRules", &[("CrateImg", "Chest"), ("WoodCrateImg", "Chest"),
                ("SilverCrate", "HealBase"), ("WoodCrate", "Money"), ("SoloCrateMoney", "357")]),
            ("Powerups", &[("Veteran", "1,Star,yes,1"), ("Money", "1,Coin,yes,1200")]),
        ]));
        let unit = Unit { id: 1, x: 0, y: 0, hp: 80, side: SIDE_PLAYER, kind: KIND_INFANTRY };
        let mut b = Battle::new(4, 1, vec![unit], vec![false; 4]);
        let _host = FieldHost::bind(&mut b, Some(&rules), 1, false, 3);
        let mut overlays = vec![(0, 0, 1, 0), (1, 0, 1, 14), (2, 0, 0, 3)];
        seed_crate_overlays(&mut b, &rules, true, &mut overlays);
        assert_eq!(overlays, [(2, 0, 0, 3)]);
        assert_eq!(b.field_peek_crate(1, 0), Some(PowerupKind::Veteran));
        assert_eq!(rules.pickup_animation(PowerupKind::Veteran), Some("Star"));
        assert_eq!(b.field_pickup_crate(1), Some(PowerupKind::Money));
        assert_eq!(b.field_pickup_crate(1), None);
        let mut grants = Vec::new();
        b.field_drain_crate_grants(&mut grants);
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].data, 357);
        assert_eq!(b.combat_visuals().len(), 1);
        assert_eq!(b.combat_visuals()[0].kind, crate::battle::CombatVisualKind::CratePickup(PowerupKind::Money));
    }

    #[test]
    fn seeded_walls_use_overlay_crushability_and_clear_it_on_replacement() {
        let rules = Rules::new(&sections(&[
            ("OverlayTypes", &[("1", "GASAND"), ("2", "CAFNCP"), ("3", "HEAVY"), ("4", "ORE")]),
            ("GASAND", &[("Wall", "yes"), ("Crushable", "yes")]),
            ("CAFNCP", &[("Wall", "yes"), ("Crushable", "true")]),
            ("HEAVY", &[("Wall", "yes")]),
            ("ORE", &[("Crushable", "yes")]),
        ]));
        let mut battle = Battle::new(4, 1, vec![], vec![false; 4]);
        let mut grid = rera21_sim::map::Grid::default();
        grid.resize(4, 1);
        assert!(battle.bind_terrain(grid));
        let host = FieldHost::bind(&mut battle, Some(&rules), 1, false, 3);
        host.seed_map(&mut battle, &[(0, 0, 0, 0), (1, 0, 1, 0), (2, 0, 2, 0), (3, 0, 3, 0)], &[], &[]);
        let cells = battle.terrain_grid().unwrap().cells();
        assert!(cells[0].wall_crushable && cells[1].wall_crushable);
        assert!(cells[2].wall && !cells[2].wall_crushable);
        assert!(!cells[3].wall && !cells[3].wall_crushable);
        host.seed_map(&mut battle, &[(0, 0, 2, 0), (1, 0, 3, 0)], &[], &[]);
        let cells = battle.terrain_grid().unwrap().cells();
        assert!(cells[0].wall && !cells[0].wall_crushable);
        assert!(!cells[1].wall && !cells[1].wall_crushable);
    }

    #[test]
    fn overlay_walls_follow_list_order_and_leave_minerals_walkable() {
        let mut ini = sections(&[("BARRIER", &[("Wall", "yes"), ("Strength", "900")])]);
        let mut names: Vec<_> = (1..=26).map(|i| (i.to_string(), format!("SCENERY{i}"))).collect();
        names.push(("27".into(), "barrier".into()));
        names.push(("28".into(), "BARRIER".into()));
        names.push(("29".into(), "GEMS".into()));
        ini.insert("OverlayTypes".into(), names);
        let rules = Rules::new(&ini);
        let mut battle = Battle::new(8, 8, vec![], vec![false; 64]);
        let host = FieldHost::bind(&mut battle, Some(&rules), 1, false, 3);
        host.seed_map(&mut battle, &[(1, 1, 26, 0), (2, 1, 27, 11)], &[], &[]);
        let overlays = battle.field_overlays();
        assert_eq!(overlays[0].wall_hp, 900);
        assert_eq!(overlays[1].wall_hp, 0);
    }

    #[test]
    fn scenery_feedback_uses_revealed_footprints_and_live_weapons() {
        use super::super::{BattleSession, TerrainObject, VisionState};
        use SceneryAction::*;
        use rera21_sim::battle::{KIND_BASE, KIND_TANK};
        use rera21_sim::map::terrain::Grid;
        let actor = |id, kind| Unit {
            id,
            x: 1,
            y: id as i32,
            hp: 100,
            side: SIDE_PLAYER,
            kind,
        };
        let enemy = Unit {
            side: SIDE_ENEMY,
            x: 7,
            ..actor(3, KIND_TANK)
        };
        let army = vec![actor(1, KIND_TANK), actor(2, KIND_BASE), enemy];
        let mut battle = Battle::new(8, 8, army, vec![false; 64]);
        let mut grid = Grid::default();
        grid.resize(8, 8);
        let piece = TerrainObject {
            x: 3,
            y: 1,
            width: 2,
            height: 1,
            mask: 0,
            hp: 50,
            armor: 6,
            immune: false,
            legal_target: false,
        };
        assert!(grid.place_object(piece));
        assert!(grid.place_object(TerrainObject {
            y: 2,
            immune: true,
            ..piece
        }));
        assert!(grid.place_object(TerrainObject {
            y: 3,
            legal_target: true,
            ..piece
        }));
        assert!(battle.bind_terrain(grid));
        let mut session = BattleSession::new();
        session.width = 8;
        session.height = 8;
        session.battle = Some(battle);
        assert_eq!(session.scenery_action(&[], 3, 1, false), None);
        assert_eq!(session.scenery_action(&[1], 2, 1, false), None);
        assert_eq!(session.scenery_action(&[1], 4, 1, false), Some(Approach));
        assert_eq!(session.scenery_action(&[2], 3, 1, false), Some(NoAction));
        assert_eq!(
            session.scenery_action(&[1], 3, 1, true),
            Some(Attack { in_range: true })
        );
        assert_eq!(session.scenery_action(&[1], 3, 2, true), Some(Approach));
        assert_eq!(
            session.scenery_action(&[1], 3, 3, false),
            Some(Attack { in_range: true })
        );
        session.vision = Some(VisionState::new(8, 8));
        assert_eq!(session.scenery_action(&[1], 3, 1, false), None);
        assert_eq!(session.scenery_action(&[1], 3, 3, true), None);
    }

    #[test]
    fn wall_overlay_follows_live_terrain_only_for_bound_walls() {
        let rules = Rules::new(&sections(&[
            ("OverlayTypes", &[("0", "FENCE"), ("1", "ROCK")]),
            ("FENCE", &[("Wall", "yes"), ("Strength", "100")]),
        ]));
        let mut session = super::super::BattleSession::new();
        let mut battle = Battle::new(4, 4, vec![], vec![false; 16]);
        let mut grid = rera21_sim::map::terrain::Grid::default();
        grid.resize(4, 4);
        assert!(battle.bind_terrain(grid));
        let field = FieldHost::bind(&mut battle, Some(&rules), 1, false, 1);
        field.seed_map(&mut battle, &[(1, 1, 0, 0), (2, 1, 1, 0)], &[], &[]);
        session.bindings.field = field;
        session.width = 4;
        session.height = 4;
        session.battle = Some(battle);
        assert_eq!(session.wall_overlay(1, 1, 0), Some(true));
        assert_eq!(session.wall_overlay(2, 1, 1), None);
        assert_eq!(session.wall_overlay(1, 1, 2), None);
        assert_eq!(session.wall_overlay(-1, 1, 0), None);
        assert!(!session.battle.as_mut().unwrap().damage_terrain_wall(1, 1, 99));
        assert_eq!(session.wall_overlay(1, 1, 0), Some(true));
        assert!(session.battle.as_mut().unwrap().damage_terrain_wall(1, 1, 1));
        assert_eq!(session.wall_overlay(1, 1, 0), Some(false));
    }

    #[test]
    fn bind_seeds_milliscale_factor_and_rad_deploy() {
        let rules = Rules::new(&sections(&[
            ("InfantryTypes", &[("0", "RADU")]),
            (
                "RADU",
                &[
                    ("Primary", "Beam"),
                    ("Secondary", "Erupt"),
                    ("Deployer", "yes"),
                    ("DeployFire", "yes"),
                    ("UndeployDelay", "0"),
                ],
            ),
            (
                "Beam",
                &[
                    ("Damage", "10"),
                    ("Range", "3"),
                    ("ROF", "20"),
                    ("Warhead", "SA"),
                ],
            ),
            (
                "Erupt",
                &[
                    ("Damage", "1"),
                    ("Range", "1"),
                    ("ROF", "50"),
                    ("Warhead", "RadWh"),
                    ("AreaFire", "yes"),
                    ("RadLevel", "120"),
                ],
            ),
            ("SA", &[("Verses", "100%")]),
            ("RadWh", &[("Verses", "100%"), ("CellSpread", "2")]),
            (
                "Radiation",
                &[
                    ("RadLevelFactor", "0.2"),
                    ("RadApplicationDelay", "8"),
                    ("RadDurationMultiple", "2"),
                    ("RadLevelDelay", "16"),
                ],
            ),
        ]));
        assert_eq!(rules.radiation.level_factor, 200);
        let spec = rules.rad_deploy_of("RADU").expect("rad deploy");
        assert_eq!(spec.level, 120);
        assert_eq!(spec.radius_256, 2 * 256 + 128);

        // Must keep a living opponent: Battle::new runs refresh_winner, and a
        // player-only roster sets winner immediately — toggle_stance then refuses
        // (same gate as brace) even though can_toggle_stance still looks eligible.
        let mut battle = Battle::new(
            6,
            4,
            vec![
                Unit {
                    id: 1,
                    side: SIDE_PLAYER,
                    x: 2,
                    y: 2,
                    hp: default_hp(KIND_INFANTRY),
                    kind: KIND_INFANTRY,
                },
                Unit {
                    id: 9,
                    side: SIDE_ENEMY,
                    x: 5,
                    y: 3,
                    hp: default_hp(KIND_INFANTRY),
                    kind: KIND_INFANTRY,
                },
            ],
            vec![false; 24],
        );
        assert!(battle.winner().is_none());
        let mut host = FieldHost::bind(&mut battle, Some(&rules), 1, false, 1);
        let mut meta = HashMap::new();
        meta.insert(
            1,
            UnitMeta {
                type_id: Some("RADU".into()),
                max_hp: None,
                sight: None,
            },
        );
        host.bind_unit_flags(&mut battle, &meta, Some(&rules));
        assert!(battle.has_rad_deploy(1));
        assert!(battle.can_toggle_stance(1));
        assert!(battle.toggle_stance(1));
        assert!(battle.is_deployed(1));

        // Prepare the first area-fire pulse and bind its physical extent.
        let mut credits = |_: u8, _: i32| {};
        let mut reveal = |_: u8| {};
        let mut shroud = |_: u8| {};
        let mut ore = |_: i32, _: i32, _: u8| {};
        let mut sink = FieldSink {
            add_credits: &mut credits,
            reveal_map: &mut reveal,
            reset_shroud: &mut shroud,
            place_ore: &mut ore,
        };
        for _ in 0..16 {
            host.tick(&mut battle, &mut sink);
        }
        assert!(battle.rad_site_level_at(2, 2) >= 120);
        assert!(battle.radiation_active());
    }

    #[test]
    fn bind_applies_rad_site_warhead_verses_to_field_damage() {
        let rules = Rules::new(&sections(&[
            (
                "Radiation",
                &[
                    ("RadLevelFactor", "1.0"),
                    ("RadApplicationDelay", "0"),
                    ("RadSiteWarhead", "RadSite"),
                ],
            ),
            ("Warheads", &[("0", "RadSite"), ("1", "SA")]),
            (
                "RadSite",
                &[
                    (
                        "Verses",
                        "100%,100%,100%,50%,10%,10%,0%,0%,0%,100%,100%",
                    ),
                    ("Radiation", "yes"),
                ],
            ),
            ("InfantryTypes", &[("0", "E1")]),
            ("E1", &[("Primary", "M60")]),
            (
                "M60",
                &[
                    ("Damage", "15"),
                    ("Range", "4"),
                    ("ROF", "20"),
                    ("Warhead", "SA"),
                ],
            ),
            ("SA", &[("Verses", "100%")]),
        ]));
        assert_eq!(rules.general.radiation.site_warhead, "RadSite");
        let wh = rules.warhead("RadSite").expect("RadSite warhead");
        assert_eq!(wh.verses[3], 500);
        assert_eq!(wh.verses[6], 0);
        assert!(wh.radiation);

        let mut battle = Battle::new(
            4,
            4,
            vec![
                Unit {
                    id: 1,
                    side: SIDE_ENEMY,
                    x: 1,
                    y: 1,
                    hp: default_hp(KIND_INFANTRY),
                    kind: KIND_INFANTRY,
                },
                Unit {
                    id: 9,
                    side: SIDE_PLAYER,
                    x: 3,
                    y: 3,
                    hp: default_hp(KIND_INFANTRY),
                    kind: KIND_INFANTRY,
                },
            ],
            vec![false; 16],
        );
        let mut host = FieldHost::bind(&mut battle, Some(&rules), 1, false, 3);
        // Light armor (3) takes 50% of level×factor.
        assert!(battle.configure(
            1,
            rera21_sim::battle::UnitSpec {
                max_hp: default_hp(KIND_INFANTRY),
                targets: 1,
                range_256: 256,
                damage: 0,
                rof: 15,
                speed: 4,
                armor: 3,
                verses: [1000; 11],
                secondary: None,
            },
        ));
        assert!(battle.create_rad_site(1, 1, 100, 1));
        let mut credits = |_: u8, _: i32| {};
        let mut reveal = |_: u8| {};
        let mut shroud = |_: u8| {};
        let mut ore = |_: i32, _: i32, _: u8| {};
        let mut sink = FieldSink {
            add_credits: &mut credits,
            reveal_map: &mut reveal,
            reset_shroud: &mut shroud,
            place_ore: &mut ore,
        };
        // A site already present on the first frame is eligible immediately.
        host.tick(&mut battle, &mut sink);
        let hp = battle
            .units()
            .iter()
            .find(|u| u.id == 1)
            .map(|u| u.hp)
            .unwrap_or(0);
        assert_eq!(
            default_hp(KIND_INFANTRY) - hp,
            50,
            "RadSite light armor verse halves the cell dose"
        );
        host.tick(&mut battle, &mut sink);
        let after = battle.units().iter().find(|u| u.id == 1).map_or(0, |u| u.hp);
        assert_eq!(hp - after, 50, "one complete packet on every field step");
    }

    #[test]
    fn rad_deploy_toggle_rejects_after_winner() {
        let rules = Rules::new(&sections(&[
            ("InfantryTypes", &[("0", "RADU")]),
            (
                "RADU",
                &[
                    ("Primary", "Beam"),
                    ("Secondary", "Erupt"),
                    ("Deployer", "yes"),
                    ("DeployFire", "yes"),
                    ("UndeployDelay", "0"),
                ],
            ),
            (
                "Beam",
                &[
                    ("Damage", "10"),
                    ("Range", "3"),
                    ("ROF", "20"),
                    ("Warhead", "SA"),
                ],
            ),
            (
                "Erupt",
                &[
                    ("Damage", "1"),
                    ("Range", "1"),
                    ("ROF", "50"),
                    ("Warhead", "RadWh"),
                    ("AreaFire", "yes"),
                    ("RadLevel", "80"),
                ],
            ),
            ("SA", &[("Verses", "100%")]),
            ("RadWh", &[("Verses", "100%"), ("CellSpread", "1")]),
            (
                "Radiation",
                &[("RadLevelFactor", "0.2"), ("RadApplicationDelay", "8")],
            ),
        ]));
        let mut battle = Battle::new(
            4,
            4,
            vec![Unit {
                id: 1,
                side: SIDE_PLAYER,
                x: 1,
                y: 1,
                hp: default_hp(KIND_INFANTRY),
                kind: KIND_INFANTRY,
            }],
            vec![false; 16],
        );
        assert!(battle.winner().is_some(), "solo roster ends the battle");
        let host = FieldHost::bind(&mut battle, Some(&rules), 1, false, 2);
        let mut meta = HashMap::new();
        meta.insert(
            1,
            UnitMeta {
                type_id: Some("RADU".into()),
                max_hp: None,
                sight: None,
            },
        );
        host.bind_unit_flags(&mut battle, &meta, Some(&rules));
        assert!(battle.has_rad_deploy(1));
        assert!(
            !battle.toggle_stance(1),
            "winner gate must block rad deploy toggle"
        );
        assert!(!battle.is_deployed(1));
    }
}
