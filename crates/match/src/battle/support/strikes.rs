//! Instant and multi-tick strike effects: Nuke, Iron Curtain, Force Shield,
//! Genetic Mutator, Psychic Dominator, Psychic Reveal, Spy Plane.

use std::collections::HashMap;

use rera21_sim::battle::{Battle, DamageOwner, KIND_BASE, KIND_INFANTRY, MOBILITY_FLY, PowerPhase};

use super::super::live::LiveBattle;
use super::super::{UnitMeta, sight_contributor};
use super::flights::{Flights, abort_plane, pass_profile, spawn_plane};
use super::powers::{CAPTURE_BAND_COUNTS, CELL_3X3, PowerGlobals, Powers, capture_rank};
use crate::rules::Rules;

const MUTATE_EXPLOSION_DAMAGE: i32 = 10_000;
const DEFAULT_IRON_FRAMES: u32 = 750;
const DEFAULT_FORCE_FRAMES: u32 = 400;
const DEFAULT_FORCE_RADIUS: i32 = 10;
const DEFAULT_DOMINATOR_RANGE: i32 = 2;
const DEFAULT_DOMINATOR_DAMAGE: i32 = 50;
const DEFAULT_DOMINATOR_FIRE_PCT: u32 = 75;
const DEFAULT_REVEAL_RADIUS: i32 = 15;
const DEFAULT_CAMERA_FRAMES: u32 = 16;
const SPY_PLANE_TYPE: &str = "SPYP";
const SPY_EXIT_DISTANCE: i64 = 3 * 256;
const SPY_EXIT_CADENCE: u32 = 3;

#[derive(Clone, Debug, Default)]
pub(super) struct StrikeGlobals {
    pub iron_frames: u32,
    pub force_frames: u32,
    pub force_radius: i32,
    pub force_blackout: u32,
    pub dominator_range: i32,
    pub dominator_damage: i32,
    pub dominator_warhead: String,
    pub dominator_fire_pct: u32,
    pub dominator_fire_tick: Option<u32>,
    /// Rising phase length when animation tables are absent (ticks).
    pub dominator_rise_ticks: u32,
    pub dominator_second_ticks: u32,
    /// AudioVisual AmbientChangeStep milliscale (sky ambient ramp).
    pub ambient_step_1000: i32,
    /// Map DominatorAmbientChangeRate → ticks between ambient steps.
    pub dominator_interval: u32,
    /// DominatorAmbient milliscale target for the sky ramp.
    pub dominator_ambient_1000: i32,
    pub psychic_reveal_radius: i32,
    pub mutate_explosion: bool,
    pub mutate_warhead: String,
    pub mutate_explosion_warhead: String,
    pub camera_frames: u32,
    pub spy_flyby: bool,
    pub force_fade: u32,
}

impl StrikeGlobals {
    pub(super) fn apply_defaults(&mut self) {
        if self.iron_frames == 0 {
            self.iron_frames = DEFAULT_IRON_FRAMES;
        }
        if self.force_frames == 0 {
            self.force_frames = DEFAULT_FORCE_FRAMES;
        }
        if self.force_radius <= 0 {
            self.force_radius = DEFAULT_FORCE_RADIUS;
        }
        if self.dominator_range < 0 {
            self.dominator_range = DEFAULT_DOMINATOR_RANGE;
        }
        if self.dominator_damage == 0 {
            self.dominator_damage = DEFAULT_DOMINATOR_DAMAGE;
        }
        if self.dominator_fire_pct == 0 {
            self.dominator_fire_pct = DEFAULT_DOMINATOR_FIRE_PCT;
        }
        if self.dominator_rise_ticks == 0 {
            self.dominator_rise_ticks = 45;
        }
        if self.dominator_second_ticks == 0 {
            self.dominator_second_ticks = 30;
        }
        if self.ambient_step_1000 <= 0 {
            self.ambient_step_1000 = 200;
        }
        if self.dominator_interval == 0 {
            self.dominator_interval = 1;
        }
        if self.dominator_ambient_1000 == 0 {
            self.dominator_ambient_1000 = 1500;
        }
        if self.psychic_reveal_radius <= 0 {
            self.psychic_reveal_radius = DEFAULT_REVEAL_RADIUS;
        }
        if self.camera_frames == 0 {
            self.camera_frames = DEFAULT_CAMERA_FRAMES;
        }
    }
}

pub(super) fn power_blast(
    battle: &mut Battle,
    owner: impl Into<DamageOwner>,
    firer: u32,
    x: i32,
    y: i32,
    damage: i32,
    warhead: &crate::rules::WarheadProfile,
) {
    let mut verses = [1000; 11];
    for (v, &value) in verses.iter_mut().zip(&warhead.verses) {
        *v = value;
    }
    battle.detonate_power(
        owner,
        firer,
        (x, y),
        rera21_sim::combat::debris::Blast {
            damage,
            verses,
            spread_256: warhead.spread_256,
            edge_1000: warhead.edge_1000,
            affects_allies: warhead.affects_allies,
            infantry_death: warhead.infantry_death,
            wall: warhead.wall,
            wall_absolute: warhead.wall_absolute_destroyer,
            wood: warhead.wood,
        },
        rera21_sim::battle::WarheadEffects {
            psychic_damage: warhead.psychic_damage,
            psychedelic: warhead.psychedelic,
            penetrates_bunker: warhead.penetrates_bunker,
            ..Default::default()
        },
    );
}

pub(super) use super::nuclear::NukeEffect;

// ——— Iron Curtain ————————————————————————————————————————————————————————

pub(super) struct IronCurtainEffect {
    pub side: u8,
    pub x: i32,
    pub y: i32,
}

impl IronCurtainEffect {
    pub(super) fn new(side: u8, x: i32, y: i32) -> Self {
        Self { side, x, y }
    }

    pub(super) fn run(
        &self,
        battle: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        globals: &PowerGlobals,
        missile_spawn: &HashMap<String, bool>,
        powers: &mut Powers,
    ) {
        battle.power_visual(
            self.side,
            self.x,
            self.y,
            rera21_sim::battle::PowerPhase::Curtain,
        );
        let ids = powers.scratch();
        battle.curtain_targets(self.x, self.y, ids);
        let mut lower = [0; super::GRANT_KEY_CAP];
        for &id in ids.iter() {
            let type_id = meta
                .get(&id)
                .and_then(|m| m.type_id.as_deref())
                .unwrap_or("");
            if super::lookup_type(missile_spawn, type_id, &mut lower)
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            let organic = battle.power_organic(id)
                || rules.get(type_id).is_some_and(|t| {
                    t.kind == KIND_INFANTRY || rules.abilities(t.index).is_some_and(|a| a.organic)
                });
            if organic {
                if !battle.status_invulnerable(id) {
                    battle.power_destroy(id, 0);
                }
            } else {
                battle.apply_curtain(id, globals.strike.iron_frames, false);
            }
        }
    }
}

// ——— Force Shield ————————————————————————————————————————————————————————

pub(super) struct ForceShieldEffect {
    pub owner: super::PowerOwner,
    pub x: i32,
    pub y: i32,
}

impl ForceShieldEffect {
    pub(super) fn new(owner: super::PowerOwner, x: i32, y: i32) -> Self {
        Self { owner, x, y }
    }

    pub(super) fn run(
        &self,
        battle: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        globals: &PowerGlobals,
        powers: &mut Powers,
    ) {
        let _ = (rules, meta);
        if !battle.power_in_bounds(self.x, self.y) {
            return;
        }
        let g = &globals.strike;
        battle.force_shield(
            self.owner.side,
            self.x,
            self.y,
            g.force_radius,
            g.force_frames,
        );
        battle.power_visual(
            self.owner.side,
            self.x,
            self.y,
            rera21_sim::battle::PowerPhase::Shield,
        );
        powers.shield_timers(battle.tick_count(), self.owner, self.x, self.y, g);
    }
}

// ——— Genetic Mutator ————————————————————————————————————————————————————

pub(super) struct GeneticEffect {
    pub owner: DamageOwner,
    pub x: i32,
    pub y: i32,
}

impl GeneticEffect {
    pub(super) fn new(owner: super::PowerOwner, x: i32, y: i32) -> Self {
        Self {
            owner: DamageOwner {
                side: owner.side,
                house: owner.house,
            },
            x,
            y,
        }
    }

    pub(super) fn run(&self, battle: &mut Battle, rules: &Rules, globals: &PowerGlobals) {
        let g = &globals.strike;
        battle.power_visual(
            self.owner.side,
            self.x,
            self.y,
            rera21_sim::battle::PowerPhase::Mutate,
        );
        if g.mutate_explosion {
            if let Some(wh) = rules.warhead(&g.mutate_explosion_warhead) {
                power_blast(
                    battle,
                    self.owner,
                    0,
                    self.x,
                    self.y,
                    MUTATE_EXPLOSION_DAMAGE,
                    wh,
                );
            }
        } else if let Some(wh) = rules.warhead(&g.mutate_warhead) {
            for &(dx, dy) in &CELL_3X3 {
                battle.mutate_infantry_cell(
                    self.owner,
                    self.x.saturating_add(dx),
                    self.y.saturating_add(dy),
                    wh.infantry_death,
                );
            }
        }
    }
}

// ——— Psychic Dominator ——————————————————————————————————————————————————

enum DomState {
    Rising,
    Struck,
    Ending,
    Fading,
}

pub(super) struct PsychicDominatorEffect {
    pub side: u8,
    pub x: i32,
    pub y: i32,
    state: DomState,
    age: u32,
    strike_age: u32,
    /// Field ambient captured on first tick (presentation base; not written back).
    light_base: Option<i32>,
    /// Ticks since launch used for the ambient ramp.
    light_age: u32,
    /// Current stepped ambient (milliscale).
    light_ambient: i32,
    /// Ambient at fade start; `None` until Ending → Fading.
    fade_from: Option<i32>,
    /// Elapsed Fading ticks after each advance (0 until the first Fading tick).
    fade_age: u32,
}

pub(super) fn controllable(
    battle: &Battle,
    rules: &Rules,
    meta: &HashMap<u32, UnitMeta>,
    powers: &Powers,
    id: u32,
) -> bool {
    if !powers.allows_damage(battle, id) {
        return false;
    }
    let Some(techno) = meta
        .get(&id)
        .and_then(|m| m.type_id.as_deref())
        .and_then(|id| rules.get(id))
    else {
        return false;
    };
    !techno.special.immune
        && !rules
            .abilities(techno.index)
            .is_some_and(|a| a.immune || a.balloon_hover)
}

impl PsychicDominatorEffect {
    pub(super) fn new(side: u8, x: i32, y: i32) -> Self {
        Self {
            side,
            x,
            y,
            state: DomState::Rising,
            age: 0,
            strike_age: 0,
            light_base: None,
            light_age: 0,
            light_ambient: 1000,
            fade_from: None,
            fade_age: 0,
        }
    }

    /// Live sky ambient and whether tint has returned to the base profile.
    pub(super) fn sky_light(&self) -> (i32, bool) {
        (self.light_ambient, matches!(self.state, DomState::Fading))
    }

    pub(super) fn tick(
        &mut self,
        battle: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        globals: &PowerGlobals,
        powers: &mut Powers,
    ) -> bool {
        let g = &globals.strike;
        let interval = g.dominator_interval.max(1);
        let step = g.ambient_step_1000;
        let profile = g.dominator_ambient_1000;
        if self.light_base.is_none() {
            battle.power_visual(
                self.side,
                self.x,
                self.y,
                rera21_sim::battle::PowerPhase::DominatorRise,
            );
            let base = battle.field_lighting().ambient;
            self.light_base = Some(base);
            self.light_ambient = base;
        }
        let base = self.light_base.unwrap_or(1000);

        match self.state {
            DomState::Rising => {
                self.age = self.age.saturating_add(1);
                self.light_age = self.light_age.saturating_add(1);
                self.light_ambient = super::super::environment::advance_ambient(
                    base,
                    profile,
                    self.light_age,
                    interval,
                    step,
                );
                let fire_at = g.dominator_fire_tick.unwrap_or_else(|| {
                    g.dominator_rise_ticks
                        .saturating_mul(g.dominator_fire_pct)
                        .div_ceil(100)
                });
                if self.age >= fire_at.max(1) {
                    battle.power_visual(
                        self.side,
                        self.x,
                        self.y,
                        rera21_sim::battle::PowerPhase::DominatorStrike,
                    );
                    self.strike(battle, rules, meta, globals, powers);
                    self.state = DomState::Struck;
                    self.strike_age = 0;
                }
            }
            DomState::Struck => {
                self.strike_age = self.strike_age.saturating_add(1);
                self.light_age = self.light_age.saturating_add(1);
                self.light_ambient = super::super::environment::advance_ambient(
                    base,
                    profile,
                    self.light_age,
                    interval,
                    step,
                );
                if self.strike_age + 10 >= g.dominator_second_ticks {
                    self.state = DomState::Ending;
                }
            }
            DomState::Ending => {
                self.strike_age = self.strike_age.saturating_add(1);
                self.light_age = self.light_age.saturating_add(1);
                self.light_ambient = super::super::environment::advance_ambient(
                    base,
                    profile,
                    self.light_age,
                    interval,
                    step,
                );
                if self.strike_age + 1 >= g.dominator_second_ticks {
                    self.state = DomState::Fading;
                    self.fade_from = Some(self.light_ambient);
                    self.fade_age = 0;
                }
            }
            DomState::Fading => {
                // Match rising: age ticks first, then step. Using age-0 before the
                // increment left a redundant hold frame at the fade peak.
                let from = self.fade_from.unwrap_or(self.light_ambient);
                self.fade_age = self.fade_age.saturating_add(1);
                self.light_age = self.light_age.saturating_add(1);
                self.light_ambient = super::super::environment::advance_ambient(
                    from,
                    base,
                    self.fade_age,
                    interval,
                    step,
                );
                if self.light_ambient == base {
                    powers.set_dominator_busy(false);
                    return true;
                }
            }
        }
        false
    }

    fn strike(
        &self,
        battle: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        globals: &PowerGlobals,
        powers: &mut Powers,
    ) {
        let g = &globals.strike;
        if let Some(wh) = rules.warhead(&g.dominator_warhead) {
            super::strikes::power_blast(
                battle,
                powers.storm_owner().unwrap_or(0),
                0,
                self.x,
                self.y,
                g.dominator_damage,
                wh,
            );
        }
        let band = g.dominator_range.clamp(0, 10) as usize;
        let count = CAPTURE_BAND_COUNTS[band];
        powers.capture_order.clear();
        for u in battle.units() {
            if u.kind == KIND_BASE || u.hp <= 0 {
                continue;
            }
            let rank = capture_rank(u.x - self.x, u.y - self.y);
            if rank >= count || !controllable(battle, rules, meta, powers, u.id) {
                continue;
            }
            powers.capture_order.push((rank as u16, u.id));
        }
        powers.capture_order.sort_unstable();
        for &(_, id) in &powers.capture_order {
            if battle.power_capture(id, self.side) {
                powers.captures.push((self.side, id));
            }
        }
    }
}

// ——— Psychic Reveal —————————————————————————————————————————————————————

pub(super) struct PsychicRevealEffect {
    pub side: u8,
    pub x: i32,
    pub y: i32,
}

impl PsychicRevealEffect {
    pub(super) fn new(side: u8, x: i32, y: i32) -> Self {
        Self { side, x, y }
    }

    pub(super) fn run(&self, battle: &mut Battle, globals: &PowerGlobals, powers: &mut Powers) {
        let radius = globals.strike.psychic_reveal_radius;
        powers.push_reveal(self.side, self.x, self.y, radius, 0);
        if sight_contributor(battle, self.side) {
            battle.power_visual(self.side, self.x, self.y, PowerPhase::Reveal);
        }
    }
}

/// A camera is a mission on a physical, interceptable aircraft. Its primary
/// weapon defines the horizontal approach range and the photographed radius.
pub(super) struct SpyPlaneEffect {
    pub side: u8,
    pub x: i32,
    pub y: i32,
    plane: u32,
    next_visit: u32,
    range: i32,
    radius: i32,
    leaving: bool,
}

impl SpyPlaneEffect {
    pub(super) fn launch(
        side: u8,
        (x, y): (i32, i32),
        live: &mut LiveBattle<'_>,
        flights: &Flights,
    ) -> Option<Self> {
        let rules = live.rules;
        let techno = rules.get(SPY_PLANE_TYPE)?;
        let camera = techno.primary.as_ref()?;
        let profile = pass_profile(rules, techno);
        if techno.mobility != MOBILITY_FLY
            || profile.speed == 0
            || !live.battle.power_in_bounds(x, y)
            || !live.battle.cell_playable(x, y)
            || camera.range_256 <= 0
            || camera.damage < 0
        {
            return None;
        }
        let report = live.battle.allocate_unit_report();
        let from = flights.edge(live.battle, side);
        let plane = spawn_plane(live, &techno.id, side, from, report)?;
        if !live.battle.start_airlift(plane, None, (x, y), profile) {
            abort_plane(live.battle, live.meta, plane);
            return None;
        }
        Some(Self {
            side,
            x,
            y,
            plane,
            next_visit: live.battle.tick_count().saturating_add(1),
            range: camera.range_256,
            radius: camera.damage,
            leaving: false,
        })
    }

    pub(super) fn tick(
        &mut self,
        battle: &mut Battle,
        meta: &mut HashMap<u32, UnitMeta>,
        globals: &PowerGlobals,
        powers: &mut Powers,
        flights: &Flights,
    ) -> bool {
        // Each mission visits the craft's position before this frame's thrust.
        // A crash remains a combat event; a normal departure is not a kill.
        if battle.is_crashing(self.plane) {
            return true;
        }
        let Some([px, py, height]) = battle.airlift_position(self.plane, None).filter(|_| {
            super::flights::unit_alive(battle, self.plane) && !battle.is_controlled(self.plane)
        }) else {
            battle.dock_sorties(&[self.plane]);
            meta.remove(&self.plane);
            return true;
        };
        let now = battle.tick_count();
        if now < self.next_visit {
            return false;
        }
        // Outbound flights still take silent exposures in range of the
        // original target. The camera sound belongs to the approach mission.
        self.next_visit = now.saturating_add(if self.leaving {
            SPY_EXIT_CADENCE
        } else {
            globals.strike.camera_frames
        });
        let dx = i64::from(px) - i64::from(self.x) * 256;
        let dy = i64::from(py) - i64::from(self.y) * 256;
        let distance = (dx * dx + dy * dy).isqrt();
        if distance <= i64::from(self.range) {
            let x = (px + 128).div_euclid(256);
            let y = (py + 128).div_euclid(256);
            powers.push_reveal(self.side, x, y, self.radius, height);
            if !self.leaving {
                battle.power_visual(self.side, x, y, PowerPhase::SpyCamera);
            }
        }
        if !self.leaving && distance <= SPY_EXIT_DISTANCE {
            let exit = flights.edge(battle, self.side);
            if globals.strike.spy_flyby {
                battle.depart_flyby(self.plane, exit);
            } else {
                battle.withdraw_airstrike(self.plane, exit);
            }
            self.leaving = true;
            self.next_visit = now.saturating_add(1);
        }
        false
    }
}

#[cfg(test)]
mod sky_tests {
    use super::super::powers::{PowerGlobals, Powers};
    use super::*;
    use rera21_sim::battle::LightingState;
    use std::collections::BTreeMap;

    fn empty_battle() -> Battle {
        let blocked = vec![false; 16];
        let mut b = Battle::new(4, 4, vec![], blocked);
        b.field_set_lighting(LightingState {
            ambient: 1000,
            red: 1000,
            green: 1000,
            blue: 1000,
        });
        b
    }

    fn globals(interval: u32, step: i32, ambient: i32) -> PowerGlobals {
        let mut g = PowerGlobals::default();
        g.strike.dominator_interval = interval;
        g.strike.ambient_step_1000 = step;
        g.strike.dominator_ambient_1000 = ambient;
        g.strike.dominator_rise_ticks = 5;
        g.strike.dominator_fire_pct = 100;
        g.strike.dominator_second_ticks = 12;
        g.strike.apply_defaults();
        g.strike.dominator_interval = interval;
        g.strike.ambient_step_1000 = step;
        g.strike.dominator_ambient_1000 = ambient;
        g
    }

    #[test]
    fn dominator_ambient_ramps_then_restores_without_field_write() {
        let mut battle = empty_battle();
        let before = battle.field_lighting();
        let rules = Rules::new(&BTreeMap::new());
        let meta = HashMap::new();
        let mut powers = Powers::default();
        let g = globals(1, 200, 1500);
        let mut fx = PsychicDominatorEffect::new(0, 1, 1);
        // Rise to fire (5 ticks at 100%).
        for _ in 0..5 {
            assert!(!fx.tick(&mut battle, &rules, &meta, &g, &mut powers));
        }
        let (amb, fading) = fx.sky_light();
        assert!(!fading);
        assert!(
            amb > 1000 && amb <= 1500,
            "ambient steps toward profile, got {amb}"
        );
        assert_eq!(
            battle.field_lighting(),
            before,
            "must not mutate field lighting"
        );
        // Drive through Struck/Ending into Fading and back to base.
        let mut guard = 0;
        while guard < 200 {
            guard += 1;
            if fx.tick(&mut battle, &rules, &meta, &g, &mut powers) {
                break;
            }
        }
        assert!(guard < 200, "fade must complete by ambient restore");
        assert_eq!(fx.sky_light().0, 1000);
        assert_eq!(battle.field_lighting(), before);
    }

    /// Drive until Fading, return peak ambient captured at the transition.
    fn enter_fading(
        fx: &mut PsychicDominatorEffect,
        battle: &mut Battle,
        rules: &Rules,
        meta: &HashMap<u32, UnitMeta>,
        g: &PowerGlobals,
        powers: &mut Powers,
    ) -> i32 {
        let mut guard = 0;
        while guard < 200 {
            guard += 1;
            assert!(!fx.tick(battle, rules, meta, g, powers));
            if matches!(fx.state, DomState::Fading) {
                return fx.fade_from.unwrap_or(fx.light_ambient);
            }
        }
        panic!("never reached fading");
    }

    #[test]
    fn dominator_fade_steps_on_elapsed_ticks_for_intervals() {
        let rules = Rules::new(&BTreeMap::new());
        let meta = HashMap::new();
        // Real elapsed Fading ticks must match advance_ambient(from, base, age, interval, step).
        for interval in [1u32, 3, 9] {
            let mut battle = empty_battle();
            let mut powers = Powers::default();
            let g = globals(interval, 200, 1500);
            let mut fx = PsychicDominatorEffect::new(0, 1, 1);
            let from = enter_fading(&mut fx, &mut battle, &rules, &meta, &g, &mut powers);
            assert!(
                from > 1000,
                "interval {interval}: expected raised ambient, got {from}"
            );
            assert_eq!(
                fx.fade_age, 0,
                "transition tick holds age 0 before first fade advance"
            );
            assert_eq!(fx.sky_light().0, from);

            let mut elapsed = 0u32;
            let mut first_step_at = None;
            let mut done_at = None;
            for _ in 0..500 {
                let finished = fx.tick(&mut battle, &rules, &meta, &g, &mut powers);
                elapsed += 1;
                let expected = (from - 200 * (elapsed / interval) as i32).max(1000);
                assert_eq!(
                    fx.sky_light().0,
                    expected,
                    "interval {interval}: after {elapsed} fade ticks"
                );
                if first_step_at.is_none() && fx.sky_light().0 != from {
                    first_step_at = Some(elapsed);
                }
                if finished {
                    done_at = Some(elapsed);
                    break;
                }
            }
            assert_eq!(
                first_step_at,
                Some(interval),
                "interval {interval}: first ambient change must land on the interval boundary, not a prior zero-hold"
            );
            let done = done_at.expect("fade must finish");
            assert_eq!(fx.sky_light().0, 1000);
            // Reach distance needs ceil(|from-base|/step) steps × interval elapsed ticks.
            let steps = ((from - 1000) as u32).div_ceil(200);
            assert_eq!(done, steps.saturating_mul(interval).max(1));
        }
    }
}
