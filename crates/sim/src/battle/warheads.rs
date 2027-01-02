//! Special warhead hit dispatch for [`Battle`].
//!
//! Hit-time effects (mind control, parasite, temporal, berserk, Ivan, electric,
//! magnetic, drain, disarm, disguise, delay-kill) are applied here. Per-tick
//! expiry / damage / cleanup live in [`super::status`].
//!
//! Loaded as `battle::control::{warheads,status}` so storage rides on the existing
//! [`super::Control`] field (no battle.rs edit). [`Battle::tick_control`] runs
//! [`Battle::tick_status`] each tick.
//!
//! # Ballistics / main entry points
//!
//! - [`Battle::configure_warhead`] — bind primary/secondary special flags
//! - [`Battle::set_combat_damage`] — Ivan / drain / parasite cull knobs
//! - [`Battle::warhead_hit`] — on impact, before ordinary HP detonation
//! - [`Battle::warhead_effects`] — read bound flags for targeting / ROF
//! - [`Battle::tick_status`] — also invoked from [`Battle::tick_control`]
//!
//! Mind-control primaries with `Special.capacity > 0` still use [`Battle::control_fire`]
//! from combat collect; `warhead_hit` also routes `mind_control` there.

use super::super::{
    Battle, CrashPayload, KIND_BASE, KIND_INFANTRY, KIND_TANK, MOBILITY_FLY, Order,
};
use super::status::ParasiteBite;
use crate::combat::debris::Blast;

/// Compact special-effect flags for one weapon slot (no string names on the hot path).
/// Aligns with match `WarheadProfile` gates plus psychedelic (berserk).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WarheadEffects {
    pub infantry_death: u8,
    /// Positive raw damage multiplier against prone infantry, in thousandths.
    pub prone_damage_1000: Option<u16>,
    pub mind_control: bool,
    pub temporal: bool,
    pub parasite: bool,
    pub psychedelic: bool,
    pub psychic_damage: bool,
    pub poison: bool,
    pub ivan_bomb: bool,
    pub bomb_disarm: bool,
    pub electric_assault: bool,
    pub is_locomotor: bool,
    pub sonic: bool,
    pub makes_disguise: bool,
    pub causes_delay_kill: bool,
    pub culling: bool,
    pub rocker: bool,
    /// `PenetratesBunker=`: in an occupied tank bunker the vehicle takes the
    /// damage. Every other warhead damages the bunker instead.
    pub penetrates_bunker: bool,
    /// `Paralyzes=` frames; `0` = not a paralyzing parasite warhead.
    pub paralyzes: u16,
    /// `DelayKillFrames=` when [`Self::causes_delay_kill`].
    pub delay_kill_frames: u16,
    /// Multiplier at the edge of the blast, in thousandths.
    pub delay_kill_at_max_1000: u16,
}

impl WarheadEffects {
    /// Linear fuse time, evaluated at the same contact as damage. The
    /// interpolation span is the whole-cell part of the warhead radius.
    pub(in crate::battle) fn delay_at(self, distance: u32, spread: u16) -> u32 {
        let frames = u32::from(self.delay_kill_frames);
        let span = u32::from(spread / 256) * 256;
        if span == 0 || distance == 0 {
            return frames;
        }
        let offset = i64::from(self.delay_kill_at_max_1000) - 1000;
        let scale = i64::from(span) * 1000;
        let scaled = scale + offset * i64::from(distance);
        (i64::from(frames) * scaled / scale).max(0) as u32
    }

    /// True when impact must not run ordinary splash/HP detonation.
    pub fn consumes_detonation(self) -> bool {
        self.mind_control
            || self.temporal
            || self.parasite
            || self.psychedelic
            || self.ivan_bomb
            || self.bomb_disarm
            || self.electric_assault
            || self.is_locomotor
            || self.makes_disguise
            || self.sonic
    }

    /// True when any special flag is set (including delay-kill / poison overlays).
    pub fn any(self) -> bool {
        self.consumes_detonation()
            || self.poison
            || self.causes_delay_kill
            || self.culling
            || self.rocker
            || self.paralyzes > 0
    }
}

/// Outcome of [`Battle::warhead_hit`] for the ballistics parent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WarheadHitResult {
    /// When `false`, skip ordinary HP / splash detonation for this impact.
    pub detonate_normally: bool,
    /// At least one special branch ran (success or gated reject still counts as handled).
    pub applied_special: bool,
}

impl Default for WarheadHitResult {
    fn default() -> Self {
        Self {
            detonate_normally: true,
            applied_special: false,
        }
    }
}

/// Global combat-damage knobs consumed by special warheads / status ticks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CombatDamage {
    pub player_return_fire: bool,
    pub player_scatter: bool,
    pub mission_responses: crate::battle::MissionResponses,
    /// Infantry sequence selected by the demolition warhead on elimination.
    pub c4_infantry_death: u8,
    pub ivan_timed_delay: u32,
    pub ivan_damage: i32,
    pub drain_money_frame_delay: u32,
    pub drain_money_amount: u32,
    /// Simulation ticks between consecutive organic grapple pulses.
    pub parasite_organic_period: u16,
    /// ConditionRed millipercent for parasite cull (default 250 = 25%).
    pub condition_red_1000: u16,
    /// ConditionYellow millipercent for elite cull (default 500).
    pub condition_yellow_1000: u16,
}

impl CombatDamage {
    pub const DEFAULT_DRAIN_MONEY_FRAME_DELAY: u32 = 100;
}

impl Default for CombatDamage {
    fn default() -> Self {
        Self {
            player_return_fire: false,
            player_scatter: false,
            mission_responses: Default::default(),
            c4_infantry_death: 1,
            ivan_timed_delay: 45,
            ivan_damage: 100,
            drain_money_frame_delay: Self::DEFAULT_DRAIN_MONEY_FRAME_DELAY,
            drain_money_amount: 0,
            parasite_organic_period: 40,
            condition_red_1000: 250,
            condition_yellow_1000: 500,
        }
    }
}

/// Sparse weapon-slot bindings + combat-damage table. Empty vecs allocate nothing.
pub(super) struct Warheads {
    /// Sorted by unit id; each row holds primary / secondary effects.
    bindings: alloc::vec::Vec<BoundEffects>,
    pub(super) combat: CombatDamage,
    /// Explosion of an attached charge. Its damage is `combat.ivan_damage`.
    charge: CrashPayload,
}

impl Default for Warheads {
    fn default() -> Self {
        Self {
            bindings: alloc::vec::Vec::new(),
            combat: CombatDamage::default(),
            charge: CrashPayload {
                blast: Blast {
                    verses: [1000; 11],
                    spread_256: 384,
                    edge_1000: 250,
                    affects_allies: true,
                    ..Blast::default()
                },
                ..CrashPayload::default()
            },
        }
    }
}

#[derive(Clone, Copy)]
struct BoundEffects {
    id: u32,
    slots: [WarheadEffects; 2],
}

impl Battle {
    pub(in crate::battle) fn combat_damage_rules(&self) -> &CombatDamage {
        &self.control.warheads.combat
    }

    /// Replace battle-wide combat-damage knobs used by Ivan / drain / parasite cull.
    pub fn set_combat_damage(&mut self, combat: CombatDamage) {
        self.control.warheads.combat = combat;
        self.control.status.sync_combat(combat);
    }

    /// Bind C4-warhead verses for infinite mind-control overload damage.
    /// A configured zero factor absorbs the hit even if every armor is immune.
    pub fn set_overload_verses(&mut self, verses: [i32; 11]) {
        self.control.overload_verses = Some(verses);
    }

    pub(in crate::battle) fn charge_payload(&self) -> &CrashPayload {
        &self.control.warheads.charge
    }

    /// Bind the global charge warhead: its blast, special effects and artwork.
    /// Without CellSpread only the carrier of the charge is hurt.
    pub fn set_charge_payload(&mut self, payload: CrashPayload) {
        self.control.warheads.charge = payload;
    }

    /// Bind special warhead flags on a living unit's primary (`slot == 0`) or secondary (`1`).
    pub fn configure_warhead(&mut self, id: u32, slot: u8, effects: WarheadEffects) -> bool {
        if slot > 1 {
            return false;
        }
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.units[i].hp <= 0 {
            return false;
        }
        let slot = usize::from(slot);
        if slot == 1 {
            self.abilities.rows[i].electric_charger = effects.electric_assault;
        }
        let flags = &mut self.abilities.rows[i].psychedelic_slots;
        *flags = (*flags & !(1 << slot)) | (u8::from(effects.psychedelic) << slot);
        match self
            .control
            .warheads
            .bindings
            .binary_search_by_key(&id, |b| b.id)
        {
            Ok(idx) => {
                self.control.warheads.bindings[idx].slots[slot] = effects;
            }
            Err(idx) => {
                let mut slots = [WarheadEffects::default(); 2];
                slots[slot] = effects;
                self.control
                    .warheads
                    .bindings
                    .insert(idx, BoundEffects { id, slots });
            }
        }
        true
    }

    /// Bound effects for `id` / slot, or default (no specials).
    pub fn warhead_effects(&self, id: u32, slot: u8) -> WarheadEffects {
        if slot > 1 {
            return WarheadEffects::default();
        }
        let slot = usize::from(slot);
        match self
            .control
            .warheads
            .bindings
            .binary_search_by_key(&id, |b| b.id)
        {
            Ok(idx) => self.control.warheads.bindings[idx].slots[slot],
            Err(_) => WarheadEffects::default(),
        }
    }

    fn parasite_bite(&self, ai: usize, damage: i32, effects: WarheadEffects) -> ParasiteBite {
        let agent = &self.agents[ai];
        let cycle = if agent.naval.naval && agent.naval.organic {
            self.control.warheads.combat.parasite_organic_period
        } else {
            agent.spec.as_ref().map_or(1, |s| s.rof)
        };
        ParasiteBite {
            damage: damage.max(0),
            // The pulse itself occupies one step of the cycle.
            period: cycle.saturating_sub(1),
            paralyzes: effects.paralyzes > 0,
            culling: effects.culling,
            rocker: effects.rocker,
        }
    }

    /// Transfer a live projectile's hidden attacker directly to its host.
    pub(in crate::battle) fn land_parasite(
        &mut self,
        ai: usize,
        ti: usize,
        damage: i32,
        slot: u8,
    ) -> bool {
        let effects = self.warhead_effects(self.units[ai].id, slot);
        if !effects.parasite || self.units[ti].kind == KIND_INFANTRY {
            return false;
        }
        // On contact the parasite uses its primary weapon. Flight damage
        // already includes modifiers and must not be scaled a second time.
        let primary = self.agents[ai].spec.as_ref().map_or(damage, |s| s.damage);
        let bite = self.parasite_bite(ai, primary, effects);
        self.attach_parasite(ai, ti, bite, true)
    }

    /// Apply special warhead effects at impact.
    ///
    /// `ai` / `ti` are unit indices; `damage` is pre-verse weapon damage (locomotor strength /
    /// berserk duration / delay-kill threshold). `slot` selects the firer's bound effects.
    /// When `effects` is `None`, uses [`Battle::warhead_effects`] for `(firer_id, slot)`.
    ///
    /// Returns whether ordinary detonation should proceed. Never allocates on the empty path.
    pub fn warhead_hit(
        &mut self,
        ai: usize,
        ti: usize,
        damage: i32,
        slot: u8,
        effects: Option<WarheadEffects>,
    ) -> WarheadHitResult {
        if ai >= self.units.len() || ti >= self.units.len() {
            return WarheadHitResult::default();
        }
        if self.units[ai].hp <= 0 || self.units[ti].hp <= 0 {
            return WarheadHitResult::default();
        }
        let firer_id = self.units[ai].id;
        let effects = effects.unwrap_or_else(|| self.warhead_effects(firer_id, slot));
        if !effects.any() {
            return WarheadHitResult::default();
        }

        let mut result = WarheadHitResult {
            detonate_normally: !effects.consumes_detonation(),
            applied_special: false,
        };

        // Drain is a weapon flag (not warhead); parent may call [`Battle::drain_attach`] separately.
        // Sonic skips ordinary detonation but status reacts on external sonic hits via parasite.

        if effects.mind_control {
            result.applied_special = true;
            result.detonate_normally = false;
            let _ = self.control_fire(ai, ti);
            return result;
        }

        if effects.bomb_disarm {
            result.applied_special = true;
            result.detonate_normally = false;
            let _ = self.status_clear_ivan(self.units[ti].id);
            return result;
        }

        if effects.ivan_bomb {
            result.applied_special = true;
            result.detonate_normally = false;
            let delay = self.control.warheads.combat.ivan_timed_delay;
            let _ = self.status_plant_ivan(ai, ti, delay);
            // FireOnce: one placement attempt ends the Attack chase.
            clear_orders_at(self, ai);
            return result;
        }

        if effects.parasite {
            result.detonate_normally = false;
            let target = self.units[ti];
            if target.kind == KIND_INFANTRY && !self.parasite_target_ok(ti) {
                return result;
            }
            result.applied_special = true;
            if target.kind == KIND_INFANTRY {
                // Infantry: instant lethal (baseline Infinite damage).
                let before = self.units[ti].hp;
                self.units[ti].hp = 0;
                if before > 0 {
                    self.push_combat_wound(target.id, firer_id, self.units[ai].side, before);
                    self.abilities_on_damage(ti);
                    self.observe_hit(ti, before, 0, firer_id);
                    let side = self.units[ai].side;
                    self.combat_fell_by(ti, effects.infantry_death, side);
                    self.record_combat_loss(target.id, firer_id, Some(side));
                    // Parasite + organic infantry still scores through friendlies.
                    let organic = ti < self.abilities.rows.len() && self.abilities.rows[ti].organic;
                    let _ = self.abilities_note_kill(firer_id, target.id, organic);
                }
            } else if target.kind == KIND_TANK
                || (target.kind != KIND_BASE && self.agents[ti].mobility == MOBILITY_FLY)
            {
                let bite = self.parasite_bite(ai, damage, effects);
                let _ = self.status_infest(ai, ti, bite);
            }
            return result;
        }

        if effects.temporal {
            result.applied_special = true;
            result.detonate_normally = false;
            // An existing temporal link repels ordinary damage but accepts
            // additional emitters. The acquisition gate handles other shields.
            let _ = self.status_temporal_acquire(firer_id, None, ti, slot);
            return result;
        }

        if effects.is_locomotor {
            result.applied_special = true;
            result.detonate_normally = false;
            let _ = self.status_magnetic_acquire(ai, ti, damage);
            return result;
        }

        if effects.electric_assault {
            result.applied_special = true;
            result.detonate_normally = false;
            // Routes into abilities OverpowerState (baseline OverpoweredTrait).
            let _ = self.status_electric_charge(ai, ti);
            return result;
        }

        if effects.makes_disguise {
            result.applied_special = true;
            result.detonate_normally = false;
            // Firer copies target type via abilities DisguiseState.
            let _ = self.status_mark_disguise(ai, ti);
            return result;
        }

        if effects.psychedelic {
            result.applied_special = true;
            result.detonate_normally = false;
            let raw = self.infantry_raw_damage(ti, damage, effects.prone_damage_1000);
            self.psychedelic_hit(self.units[ai].side, Some(ai), ti, raw);
            return result;
        }

        if effects.sonic {
            result.applied_special = true;
            result.detonate_normally = false;
            let _ = self.status_sonic_hit(ai, ti);
            return result;
        }

        if effects.poison && !self.bunker_spares(ti, effects.penetrates_bunker) {
            result.applied_special = true;
            if !self.status_immune_poison(self.units[ti].id) {
                let _ = self.status_poison(ti, damage.max(0) as u16, firer_id);
            }
        }

        result
    }

    /// Scale raw overload / area damage by optional C4 verses and armor.
    /// Used by [`Battle::tick_control`] when overload verses are configured.
    pub(in crate::battle) fn warhead_scale_damage(&self, ui: usize, raw: i32) -> i32 {
        let Some(verses) = &self.control.overload_verses else {
            return raw;
        };
        let armor = self.agents[ui]
            .spec
            .map(|s| usize::from(s.armor.min(10)))
            .unwrap_or(0);
        super::super::mul_millipercent(raw, verses[armor].max(0))
    }

    /// Drop warhead bindings when a unit id is gone (cull / detach). Idempotent.
    pub(super) fn warheads_forget(&mut self, id: u32) {
        if let Ok(idx) = self
            .control
            .warheads
            .bindings
            .binary_search_by_key(&id, |b| b.id)
        {
            self.control.warheads.bindings.remove(idx);
            if let Some(i) = self.index_of(id) {
                self.abilities.rows[i].psychedelic_slots = 0;
            }
        }
    }
}

/// Clear Attack / Guard so a special state can take over without leftover chase.
pub(super) fn clear_orders_at(battle: &mut Battle, ui: usize) {
    if ui >= battle.agents.len() {
        return;
    }
    battle.agents[ui].order = Order::Idle;
    battle.agents[ui].retaliate = false;
    battle.agents[ui].sleeping = false;
    battle.agents[ui].hunting = false;
    battle.clear_maneuver(ui);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::{
        KIND_INFANTRY, KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, Special, StatusBind, Unit, UnitSpec,
        default_hp,
    };
    use alloc::vec;

    fn u(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
        Unit {
            id,
            side,
            x,
            y,
            hp: default_hp(kind),
            kind,
        }
    }

    fn open(w: i32, h: i32) -> alloc::vec::Vec<bool> {
        vec![false; (w * h) as usize]
    }

    #[test]
    fn warhead_hit_mind_control_consumes_and_transfers() {
        let mut b = Battle::new(
            6,
            4,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
                u(2, SIDE_ENEMY, KIND_INFANTRY, 2, 1),
            ],
            open(6, 4),
        );
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 100,
                targets: 1,
                range_256: 5 * 256,
                damage: 1,
                rof: 12,
                speed: 4,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            },
        ));
        assert!(b.configure_special(
            1,
            Special {
                capacity: 1,
                ..Special::default()
            },
        ));
        assert!(b.configure_warhead(
            1,
            0,
            WarheadEffects {
                mind_control: true,
                ..WarheadEffects::default()
            },
        ));
        let ai = b.index_of(1).unwrap();
        let ti = b.index_of(2).unwrap();
        let r = b.warhead_hit(ai, ti, 1, 0, None);
        assert!(!r.detonate_normally);
        assert!(r.applied_special);
        assert_eq!(b.units[ti].side, SIDE_PLAYER);
        assert!(b.is_controlled(2));
    }

    #[test]
    fn psychic_immunity_applies_to_the_selected_slot_and_tracks_rebinding() {
        let mut b = Battle::new(
            6,
            4,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
                u(2, SIDE_ENEMY, KIND_TANK, 2, 1),
            ],
            open(6, 4),
        );
        assert!(b.configure(
            1,
            UnitSpec {
                max_hp: 100,
                targets: 1,
                range_256: 1280,
                damage: 10,
                rof: 12,
                speed: 4,
                armor: 0,
                verses: [1000; 11],
                secondary: None,
            }
        ));
        let gas = WarheadEffects {
            psychedelic: true,
            ..Default::default()
        };
        assert!(b.configure_status(
            2,
            StatusBind {
                parasiteable: false,
                immune_psionics: true,
                ..Default::default()
            }
        ));
        assert!(b.configure_warhead(1, 1, gas));
        assert!(b.select_engage_weapon(0, 1).is_some());
        assert!(b.configure_warhead(1, 0, gas));
        assert!(b.select_engage_weapon(0, 1).is_none());
        assert!(b.configure_warhead(1, 0, Default::default()));
        assert!(b.select_engage_weapon(0, 1).is_some());
    }

    #[test]
    fn psychedelic_starts_berserk_without_hp_loss() {
        let mut b = Battle::new(
            6,
            4,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
                u(2, SIDE_ENEMY, KIND_TANK, 2, 1),
            ],
            open(6, 4),
        );
        let ai = b.index_of(1).unwrap();
        let ti = b.index_of(2).unwrap();
        let hp = b.units[ti].hp;
        let r = b.warhead_hit(
            ai,
            ti,
            40,
            0,
            Some(WarheadEffects {
                psychedelic: true,
                ..WarheadEffects::default()
            }),
        );
        assert!(!r.detonate_normally);
        assert_eq!(b.units[ti].hp, hp);
        assert!(b.is_berserk(2));
    }

    #[test]
    fn ivan_plant_and_disarm() {
        let mut b = Battle::new(
            6,
            4,
            vec![
                u(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
                u(2, SIDE_ENEMY, KIND_BASE, 2, 1),
            ],
            open(6, 4),
        );
        b.set_combat_damage(CombatDamage {
            ivan_timed_delay: 3,
            ..CombatDamage::default()
        });
        let ai = b.index_of(1).unwrap();
        let ti = b.index_of(2).unwrap();
        let r = b.warhead_hit(
            ai,
            ti,
            0,
            0,
            Some(WarheadEffects {
                ivan_bomb: true,
                ..WarheadEffects::default()
            }),
        );
        assert!(!r.detonate_normally);
        assert!(b.has_ivan_charge(2));
        let r2 = b.warhead_hit(
            ai,
            ti,
            0,
            0,
            Some(WarheadEffects {
                bomb_disarm: true,
                ..WarheadEffects::default()
            }),
        );
        assert!(r2.applied_special);
        assert!(!b.has_ivan_charge(2));
    }
}
