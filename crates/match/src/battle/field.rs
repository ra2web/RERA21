//! Match binder for global map field simulation.
//!
//! Gives the rules and the authored map pieces to the field simulation:
//! radiation, crates, lighting, bridges, smudges and overlays. `Battle::tick`
//! advances the field, and [`super::bindings::SessionBindings`] applies the
//! crate grants to the session.
//!
//! | Phase | Entry |
//! |---|---|
//! | Open | [`FieldHost::bind`] → [`FieldHost::seed_map`] → [`FieldHost::bind_unit_flags`] |
//! | CreateCrate | [`spawn_crate_action`] |
//! | Warhead rad | `battle.create_rad_site` |
//! | RadSiteWarhead | [`FieldHost::bind`] → `set_rad_site_warhead` (verses / flags) |
//! | Area-fire rad deploy | [`FieldHost::bind_unit_flags`] → `configure_rad_deploy`;
//!   deploy/undeploy via existing `toggle_stance` / `leave_stance` / `tick_field` |
//! | Cab hut | `battle.field_repair_bridge` |

use std::collections::HashMap;

use rera21_sim::battle::{
    Battle, CrateGrant, CrateRules, FieldGlobals, FieldOverlay, FieldSmudge, LightingState,
    PowerupKind, PowerupWeight, RadiationRules, WallSite,
};

use super::live::NewUnit;
use super::{Rules, UnitMeta};
use crate::rules::{CrateOverlay, Techno};

/// Map overlays and scripted crate creation use the same ordered slots.
const CRATE_SLOTS: [PowerupKind; 19] = {
    use PowerupKind::*;
    [
        Money,
        Unit,
        HealBase,
        Cloak,
        Explosion,
        Napalm,
        Money,
        Darkness,
        Reveal,
        Armor,
        Speed,
        Firepower,
        Icbm,
        Invulnerability,
        Veteran,
        IonStorm,
        Gas,
        Tiberium,
        Pod,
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
        let Some(&CrateOverlay { water, solo }) = rules.crate_overlays.get(&id) else {
            return true;
        };
        let default_slot = campaign && data == 0;
        let kind = if default_slot {
            Some(solo.unwrap_or(Money))
        } else {
            CRATE_SLOTS.get(usize::from(data)).copied()
        };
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
            let Some(battle) = &mut self.battle else {
                return;
            };
            let value = battle.credits().saturating_add(amount as u32);
            battle.set_economy(value);
            value
        } else if let Some(battle) = self.battle.as_mut()
            && battle.grant_human(side, amount as u32)
        {
            battle.human_credits(side).unwrap()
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
        let country = self
            .bindings
            .abilities()
            .unit_country(battle, grant.picker, grant.side);
        let owned = |list: &[String]| {
            battle.units().iter().any(|u| {
                u.side == grant.side
                    && u.hp > 0
                    && self
                        .unit_meta
                        .get(&u.id)
                        .and_then(|m| m.type_id.as_deref())
                        .is_some_and(|name| {
                            list.iter().take(2).any(|id| id.eq_ignore_ascii_case(name))
                        })
            })
        };
        if owned(&rules.build_refinery) && !owned(&rules.harvester_units) {
            let may_build = |t: &Techno| rules.country_owns(t, country);
            let mut miners = rules.harvester_units.iter().filter_map(|id| rules.get(id));
            if let Some(t) = miners.find(|t| t.kind == 1 && may_build(t)) {
                return Some(t.index);
            }
        }
        let human = self.settlement.players().seat(grant.side).cpu == 0;
        let pool = rules
            .crate_candidates
            .iter()
            .filter(|(_, base)| !*base || human);
        let last = pool.clone().count().checked_sub(1)?;
        let slot = battle.next_ai_choice(0..=last as u32);
        pool.into_iter().nth(slot as usize).map(|&(index, _)| index)
    }

    pub(super) fn award_crate_vehicle(&mut self, grant: CrateGrant) {
        let placed = self.reward_type(grant).is_some_and(|index| {
            let Some(t) = self
                .rules
                .as_ref()
                .and_then(|rules| rules.get_by_index(index))
            else {
                return false;
            };
            let new = NewUnit::from(t);
            self.place_mobile(grant.side, i32::from(grant.x), i32::from(grant.y), &new)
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

/// What a map file puts on the ground, as rows of cell and properties.
#[derive(Clone, Copy, Default)]
pub struct MapPieces<'a> {
    /// `(x, y, overlay id, value)`
    pub overlays: &'a [(i32, i32, u16, u8)],
    /// `(x, y, kind, width, height, crater, burn)`
    pub smudges: &'a [(i32, i32, u16, u8, u8, bool, bool)],
    /// `(x, y, overlay id, strength)`
    pub bridges: &'a [(i32, i32, u16, u16)],
    pub hidden_wall_sites: &'a [WallSite],
    pub excluded_wall_owners: &'a [u32],
}

/// Resolve house slots after all campaign actors have been registered.
pub(super) fn wall_sources(
    mission: Option<&super::Mission>,
    hidden: &[super::HiddenSite],
) -> (Vec<WallSite>, Vec<u32>) {
    let Some(mission) = mission else {
        return Default::default();
    };
    let sites = hidden
        .iter()
        .filter_map(|site| {
            Some(WallSite {
                origin: site.origin,
                foundation: site.foundation,
                side: mission.house_effect_side(&site.owner),
                house: mission.house_slot(&site.owner)?,
                visit: site.visit,
                source_row: site.source_row,
            })
        })
        .collect();
    (
        sites,
        mission.houses.excluded_wall_owners(mission).collect(),
    )
}

/// Match-owned field driver.
#[derive(Debug, Default)]
pub struct FieldHost {
    bound: bool,
    /// MpDialog / map rule: bridge collapse enabled (session may gate damage).
    bridge_destruction: bool,
    bridge_strength: u16,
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
        battle.bind_overlay_land(rules.map_or(&[], |r| r.overlay_land.as_slice()));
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
        Self {
            bound: true,
            bridge_destruction: rules.map(|r| r.mp.bridge_destruction).unwrap_or(true),
            bridge_strength: rules.map_or(1000, |r| r.general.combat.bridge_strength),
        }
    }

    /// Seed authored overlays / smudges / bridge pieces from the map pack.
    pub fn seed_map(&self, battle: &mut Battle, pieces: MapPieces<'_>) {
        if !self.bound {
            return;
        }
        battle.configure_bridge_damage(self.bridge_destruction, self.bridge_strength);
        battle.field_seed_bridges(pieces.overlays, self.bridge_strength);
        for &(x, y, id, value) in pieces.overlays {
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
        battle.bind_map_walls_with(pieces.hidden_wall_sites, pieces.excluded_wall_owners);
        for &(x, y, kind, w, h, crater, burn) in pieces.smudges {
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
        for &(x, y, overlay_id, max_hp) in pieces.bridges {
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
        let ids: Vec<u32> = battle
            .units()
            .iter()
            .filter(|u| u.hp > 0)
            .map(|u| u.id)
            .collect();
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

    /// Mutation MakeInfantry duration ticks from rules.
    pub fn mutation_duration(&self, rules: Option<&Rules>) -> u32 {
        rules.map(Rules::mutation_duration).unwrap_or(0)
    }
}

/// What stands on a cell for the small map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroundCover {
    /// Nothing has changed the overlay or object of the map file.
    Authored,
    /// The tree of the map file is gone.
    Felled,
    /// The overlay of the map file is gone.
    Bare,
    HighDeck,
    LowDeck(u16),
    /// Overlay and frame, with joins and damage.
    Wall(u16, u8),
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
        let grid = battle.terrain_grid()?;
        let cell = grid.get(x, y)?;
        if !cell.terrain_object && !cell.wall {
            return None;
        }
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
        if cell.wall {
            let reach = if force {
                battle.ground_attack_reach(ids, x, y)
            } else {
                battle.wall_attack_reach(ids, x, y)
            };
            return reach.map(|in_range| SceneryAction::Attack { in_range });
        }
        let object = grid.object_at(x, y)?;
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

    /// Changes whenever a wall, a bridge or a terrain object does.
    pub fn ground_generation(&self) -> Option<u32> {
        Some(self.battle.as_ref()?.terrain_grid()?.generation())
    }

    /// Live state of a cell that the map covers with something. The answer is
    /// not filtered by sight. It is for the small map, which leaves unexplored
    /// ground black.
    pub fn ground_cover(&self, x: i32, y: i32) -> GroundCover {
        let Some(battle) = self.battle.as_ref() else {
            return GroundCover::Authored;
        };
        let Some(grid) = battle.terrain_grid() else {
            return GroundCover::Authored;
        };
        if grid.object_destroyed(x, y) {
            return GroundCover::Felled;
        }
        if grid.get(x, y).is_some_and(|c| c.is_high_bridge()) {
            return GroundCover::HighDeck;
        }
        if let Some(wall) = battle.field_wall(x, y) {
            return GroundCover::Wall(wall.overlay_id, wall.value);
        }
        match battle.field_bridge_overlay(x, y) {
            Some((id, _, true)) => GroundCover::LowDeck(id),
            Some(_) => GroundCover::Bare,
            None => GroundCover::Authored,
        }
    }

    /// Cells with a wall that was built during the battle.
    pub fn built_walls(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.battle
            .iter()
            .flat_map(|b| b.placed_walls((0, 0), (i32::MAX, i32::MAX)))
            .map(|(wall, _)| (i32::from(wall.x), i32::from(wall.y)))
    }

    /// The authored sprite stays under unexplored shroud until the cell is revealed.
    pub fn scenery_visible(&self, x: i32, y: i32) -> bool {
        self.battle
            .as_ref()
            .and_then(|b| b.terrain_grid())
            .is_none_or(|grid| !grid.object_destroyed(x, y) || !self.explored_cell(x, y))
    }

    pub fn overlay_visible(&self, x: i32, y: i32, id: u8) -> bool {
        self.battle.as_ref().is_none_or(|battle| {
            !self.explored_cell(x, y)
                || battle
                    .field_overlay_at(x, y)
                    .is_some_and(|o| o.overlay_id == u16::from(id))
        })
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
        Some(
            cell.wall
                && cell.wall_hp > 0
                && battle.wall_owner(x, y).is_none()
                && battle
                    .field_wall(x, y)
                    .is_some_and(|wall| wall.overlay_id == u16::from(id)),
        )
    }

    pub fn wall_frame(&self, x: i32, y: i32, id: u8) -> Option<u8> {
        let battle = self.battle.as_ref()?;
        let wall = battle.field_wall(x, y)?;
        (wall.overlay_id == u16::from(id)
            && battle.wall_owner(x, y).is_none()
            && self.explored_cell(x, y))
        .then_some(wall.value)
    }

    pub fn wall_at(&self, x: i32, y: i32) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.field_wall(x, y).is_some())
            && self.explored_cell(x, y)
    }

    /// Visible placed walls only, inclusive bounds. Coordinates, overlay, frame, owner.
    pub fn wall_segments(
        &self,
        min: (i32, i32),
        max: (i32, i32),
    ) -> impl Iterator<Item = (i32, i32, u8, u8, u8)> + '_ {
        self.battle
            .iter()
            .flat_map(move |b| b.placed_walls(min, max))
            .filter_map(move |(wall, owner)| {
                let (x, y) = (i32::from(wall.x), i32::from(wall.y));
                let id = u8::try_from(wall.overlay_id).ok()?;
                self.explored_cell(x, y)
                    .then_some((x, y, id, wall.value, owner))
            })
    }

    /// Sheets that may enter play via construction, including other houses.
    pub fn construction_wall_ids(&self) -> impl Iterator<Item = u8> + '_ {
        self.rules.iter().flat_map(|rules| {
            rules
                .iter()
                .filter_map(move |techno| u8::try_from(rules.wall_material(techno)?.overlay).ok())
        })
    }

    pub fn is_wall_overlay(&self, id: u8) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.wall_type(id.into()).is_some())
    }

    pub fn is_wall_type(&self, type_id: &str) -> bool {
        self.rules
            .as_ref()
            .is_some_and(|r| r.get(type_id).and_then(|t| r.wall_material(t)).is_some())
    }

    pub fn can_place_wall(&self, x: i32, y: i32) -> bool {
        self.battle.as_ref().is_some_and(|b| b.can_place_wall(x, y)) && self.explored_cell(x, y)
    }

    /// Additional cells only. The caller handles ordinary origin adjacency and tint.
    pub fn wall_preview(&self, type_id: &str, x: i32, y: i32, mut emit: impl FnMut(i32, i32)) {
        let (Some(b), Some(rules)) = (&self.battle, &self.rules) else {
            return;
        };
        let Some(wall) = rules.get(type_id).and_then(|t| rules.wall_material(t)) else {
            return;
        };
        b.preview_wall(wall, b.human_side(), x, y, |cx, cy| {
            if self.explored_cell(cx, cy) {
                emit(cx, cy);
            }
        });
    }

    pub fn can_sell_wall(&self, x: i32, y: i32) -> bool {
        self.battle.as_ref().is_some_and(|b| {
            b.wall_owner(x, y) == Some(b.human_side())
                && b.field_wall(x, y)
                    .and_then(|o| b.wall_type(o.overlay_id))
                    .is_some_and(|w| w.sellable)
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
    battle.set_rad_site_warhead(verses, wh.radiation, wh.penetrates_bunker);
    battle.set_site_death(wh.infantry_death);
}

fn ambient_from_rules(rules: Option<&Rules>) -> (u16, u16) {
    rules.map(|r| r.ambient_change()).unwrap_or((100, 10))
}

fn is_bridge_overlay(id: u16) -> bool {
    (24..=25).contains(&id)
        || (74..=99).contains(&id)
        || (205..=230).contains(&id)
        || (237..=238).contains(&id)
}

#[cfg(test)]
mod tests;
