//! Active superweapon effect bag: shields, pending reveals, and typed effect slots.
//! Match owns clocks; sim `powers` settles HP / capture / relocate.

use std::collections::HashMap;

use rera21_sim::battle::Battle;

use super::super::live::LiveBattle;
use super::chrono::{ChronoEffect, ChronoGlobals};
use super::strikes::{
    ForceShieldEffect, GeneticEffect, IronCurtainEffect, NukeEffect, PsychicDominatorEffect,
    PsychicRevealEffect, SpyPlaneEffect, StrikeGlobals,
};
use super::weather::{Clouds, LightningEffect, WeatherGlobals};
use super::{Flights, Scan};
use crate::rules::Rules;

/// Superweapon type discriminant aligned with baseline `SuperWeaponType`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum PowerKind {
    MultiMissile = 0,
    IronCurtain = 1,
    LightningStorm = 2,
    ChronoSphere = 3,
    ChronoWarp = 4,
    ParaDrop = 5,
    AmerParaDrop = 6,
    ForceShield = 7,
    PsychicDominator = 8,
    GeneticConverter = 9,
    PsychicReveal = 10,
    SpyPlane = 11,
}

impl PowerKind {
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let t = raw.trim();
        if eq(t, "MultiMissile") {
            Some(Self::MultiMissile)
        } else if eq(t, "IronCurtain") {
            Some(Self::IronCurtain)
        } else if eq(t, "LightningStorm") {
            Some(Self::LightningStorm)
        } else if eq(t, "ChronoSphere") {
            Some(Self::ChronoSphere)
        } else if eq(t, "ChronoWarp") {
            Some(Self::ChronoWarp)
        } else if eq(t, "ParaDrop") {
            Some(Self::ParaDrop)
        } else if eq(t, "AmerParaDrop") {
            Some(Self::AmerParaDrop)
        } else if eq(t, "ForceShield") {
            Some(Self::ForceShield)
        } else if eq(t, "PsychicDominator") {
            Some(Self::PsychicDominator)
        } else if eq(t, "GeneticConverter") || eq(t, "GeneticMutator") {
            Some(Self::GeneticConverter)
        } else if eq(t, "PsychicReveal") {
            Some(Self::PsychicReveal)
        } else if eq(t, "SpyPlane") {
            Some(Self::SpyPlane)
        } else {
            None
        }
    }

    pub(super) fn view_kind(self) -> &'static str {
        match self {
            Self::MultiMissile => "nuke",
            Self::IronCurtain => "iron",
            Self::LightningStorm => "storm",
            Self::ChronoSphere | Self::ChronoWarp => "chrono",
            Self::ParaDrop | Self::AmerParaDrop => "paradrop",
            Self::ForceShield => "shield",
            Self::PsychicDominator => "dominator",
            Self::GeneticConverter => "mutate",
            Self::PsychicReveal => "reveal",
            Self::SpyPlane => "spyplane",
        }
    }

    pub(super) fn is_paradrop(self) -> bool {
        matches!(self, Self::ParaDrop | Self::AmerParaDrop)
    }
}

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Chrono warp-out hold until settle (or absolute `until` tick).
#[derive(Clone, Copy, Debug)]
struct WarpHold {
    id: u32,
    /// Exclusive end tick; `u32::MAX` = held until explicit clear.
    until: u32,
}

/// Once-parsed SW globals from General / CombatDamage / AudioVisual.
#[derive(Clone, Debug, Default)]
pub(super) struct PowerGlobals {
    pub chrono: ChronoGlobals,
    pub weather: WeatherGlobals,
    pub strike: StrikeGlobals,
}

/// Snapshot of one running effect (optional HUD / debug).
#[cfg(test)]
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct EffectView {
    pub kind: &'static str,
    pub x: i32,
    pub y: i32,
    pub side: u8,
}

/// Short-lived sky lighting overlay for [`crate::battle::BattleSession::scene_light`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SkyOverlay {
    None,
    /// Ion / LightningStorm profile (snap on manifest).
    Storm,
    /// Dominator profile tint (or base while fading) with stepped ambient.
    Dominator {
        ambient: i32,
        fading: bool,
    },
}

enum Active {
    Chrono(ChronoEffect),
    Storm(LightningEffect),
    Nuke(NukeEffect),
    Iron(IronCurtainEffect),
    Shield(ForceShieldEffect),
    Dominator(PsychicDominatorEffect),
    Mutate(GeneticEffect),
    Reveal(PsychicRevealEffect),
    Spy(SpyPlaneEffect),
}

/// Running effects + shields + queued shroud pulses.
#[derive(Default)]
pub(super) struct Powers {
    active: Vec<Active>,
    fade: Vec<(u32, u8, i32, i32)>,
    reveals: Vec<Scan>,
    /// Scratch victim ids reused by strikes / weather.
    scratch: Vec<u32>,
    pub(super) capture_order: Vec<(u16, u32)>,
    pub(super) captures: Vec<(u8, u32)>,
    /// True while a Psychic Dominator is Rising/Struck (busy gate).
    dominator_busy: bool,
    /// Source of all lightning damage while a storm is active.
    storm_owner: Option<u8>,
    clouds: Clouds,
    opening_clouds: Vec<(i32, i32)>,
    /// Force Shield blackout queued for the firing house: (side, frames).
    pub(super) blackout_pending: Vec<(u8, u32)>,
    /// Units held in chrono warp-out (untargetable / unmovable until settle).
    warped: Vec<WarpHold>,
}

impl Powers {
    pub(super) fn shield_timers(
        &mut self,
        now: u32,
        side: u8,
        x: i32,
        y: i32,
        g: &super::strikes::StrikeGlobals,
    ) {
        if g.force_blackout > 0 {
            self.blackout_pending.push((side, g.force_blackout));
        }
        if g.force_fade > 0 && g.force_fade < g.force_frames {
            self.fade.push((
                now.saturating_add(g.force_frames - g.force_fade),
                side,
                x,
                y,
            ));
        }
    }

    pub(super) fn is_warped(&self, id: u32, tick: u32) -> bool {
        self.warped.iter().any(|w| w.id == id && tick < w.until)
    }

    /// Match-side shield / chrono-warp gate (tick-relative).
    pub(super) fn allows_hit(&self, id: u32, tick: u32) -> bool {
        !self.is_warped(id, tick)
    }

    /// Unified protection gate: match shields / warp **and** sim invulnerability
    /// (Iron Curtain, Force Shield, crate invuln, chrono hold).
    pub(super) fn allows_damage(&self, battle: &Battle, id: u32) -> bool {
        let tick = battle.tick_count();
        self.allows_hit(id, tick) && !battle.status_invulnerable(id)
    }

    pub(super) fn set_warped(&mut self, id: u32, until: u32) {
        if let Some(w) = self.warped.iter_mut().find(|w| w.id == id) {
            w.until = until;
            return;
        }
        self.warped.push(WarpHold { id, until });
    }

    pub(super) fn clear_warped(&mut self, id: u32) {
        self.warped.retain(|w| w.id != id);
    }

    pub(super) fn push_reveal(&mut self, side: u8, x: i32, y: i32, radius: i32, height: i32) {
        self.reveals.push(Scan {
            side,
            x,
            y,
            radius,
            height,
        });
    }

    pub(super) fn drain_sight(&mut self) -> impl Iterator<Item = Scan> + '_ {
        self.reveals.drain(..)
    }

    pub(super) fn dominator_busy(&self) -> bool {
        self.dominator_busy
    }

    /// Presentation sky override. Dominator outranks a manifesting storm.
    pub(super) fn sky_overlay(&self) -> SkyOverlay {
        let mut storm = false;
        let mut dominator = None;
        for effect in &self.active {
            match effect {
                Active::Storm(s) if s.visible() => storm = true,
                Active::Dominator(d) => {
                    let (ambient, fading) = d.sky_light();
                    dominator = Some(SkyOverlay::Dominator { ambient, fading });
                }
                _ => {}
            }
        }
        if let Some(dom) = dominator {
            return dom;
        }
        if storm {
            SkyOverlay::Storm
        } else {
            SkyOverlay::None
        }
    }

    pub(super) fn lightning_at(
        &mut self,
        battle: &mut Battle,
        x: i32,
        y: i32,
        weather: &WeatherGlobals,
    ) {
        // Opening triggers run before art clocks are bound and before the
        // first batch of world visuals can be presented.
        if battle.tick_count() == 0 {
            self.opening_clouds.push((x, y));
        } else {
            let side = self.storm_owner.unwrap_or(rera21_sim::battle::SIDE_NEUTRAL);
            self.clouds.spawn(side, x, y, weather, battle);
        }
    }

    pub(super) fn discharge_clouds(
        &mut self,
        battle: &mut Battle,
        rules: &Rules,
        weather: &WeatherGlobals,
    ) {
        let side = self.storm_owner.unwrap_or(rera21_sim::battle::SIDE_NEUTRAL);
        for (x, y) in self.opening_clouds.drain(..) {
            self.clouds.spawn(side, x, y, weather, battle);
        }
        self.clouds.discharge(battle, rules, weather, side);
        if self.storm_owner.is_some() {
            for effect in &mut self.active {
                if let Active::Storm(storm) = effect {
                    storm.generate(battle, weather, &mut self.clouds);
                }
            }
        }
    }

    pub(super) fn storm_owner(&self) -> Option<u8> {
        self.storm_owner
    }

    pub(super) fn set_dominator_busy(&mut self, busy: bool) {
        self.dominator_busy = busy;
    }

    pub(super) fn add_chrono(&mut self, effect: ChronoEffect) {
        self.active.push(Active::Chrono(effect));
    }

    pub(super) fn add_storm(&mut self, effect: LightningEffect, owner_side: u8) {
        self.storm_owner = Some(owner_side);
        self.active.push(Active::Storm(effect));
    }

    pub(super) fn nuclear_samples(&self) -> impl Iterator<Item = super::NuclearSample<'_>> {
        self.active.iter().filter_map(|entry| match entry {
            Active::Nuke(nuke) => nuke.sample(),
            _ => None,
        })
    }

    pub(super) fn add_nuke(&mut self, effect: NukeEffect) {
        self.active.push(Active::Nuke(effect));
    }

    pub(super) fn add_iron(&mut self, effect: IronCurtainEffect) {
        self.active.push(Active::Iron(effect));
    }

    pub(super) fn add_force_shield(&mut self, effect: ForceShieldEffect) {
        self.active.push(Active::Shield(effect));
    }

    pub(super) fn add_dominator(&mut self, effect: PsychicDominatorEffect) {
        self.dominator_busy = true;
        self.active.push(Active::Dominator(effect));
    }

    pub(super) fn add_mutate(&mut self, effect: GeneticEffect) {
        self.active.push(Active::Mutate(effect));
    }

    pub(super) fn add_reveal(&mut self, effect: PsychicRevealEffect) {
        self.active.push(Active::Reveal(effect));
    }

    pub(super) fn add_spy(&mut self, effect: SpyPlaneEffect) {
        self.active.push(Active::Spy(effect));
    }

    /// Advance shields and every running effect. Paradrop flights stay in `flights`.
    pub(super) fn tick(
        &mut self,
        live: &mut LiveBattle<'_>,
        globals: &PowerGlobals,
        missile_spawn: &HashMap<String, bool>,
        flights: &Flights,
    ) {
        let rules = live.rules;
        let tick = live.battle.tick_count();
        self.warped.retain(|w| tick < w.until);
        self.fade.retain(|&(until, side, x, y)| {
            if until > tick {
                return true;
            }
            live.battle
                .power_visual(side, x, y, rera21_sim::battle::PowerPhase::ShieldFading);
            false
        });

        // Keep allocation and insertion order across frames, including overlapping casts.
        self.clouds.expire(live.battle);
        let mut active = core::mem::take(&mut self.active);
        active.retain_mut(|effect| {
            let ended = match effect {
                Active::Chrono(e) => e.tick(live.battle, rules, live.meta, self, missile_spawn),
                Active::Storm(e) => e.tick(live.battle, &globals.weather, &self.clouds),
                Active::Nuke(e) => e.tick(live.battle, rules),
                Active::Iron(e) => {
                    e.run(live.battle, rules, live.meta, globals, missile_spawn, self);
                    true
                }
                Active::Shield(e) => {
                    e.run(live.battle, rules, live.meta, globals, self);
                    true
                }
                Active::Dominator(e) => e.tick(live.battle, rules, live.meta, globals, self),
                Active::Mutate(e) => {
                    e.run(live.battle, rules, globals);
                    true
                }
                Active::Reveal(e) => {
                    e.run(live.battle, globals, self);
                    true
                }
                Active::Spy(e) => e.tick(live.battle, live.meta, globals, self, flights),
            };
            !ended
        });
        active.append(&mut self.active);
        self.dominator_busy = active.iter().any(|e| matches!(e, Active::Dominator(_)));
        self.storm_owner = active.iter().rev().find_map(|e| match e {
            Active::Storm(storm) => Some(storm.side),
            _ => None,
        });
        self.active = active;
    }

    pub(super) fn scratch(&mut self) -> &mut Vec<u32> {
        &mut self.scratch
    }

    #[cfg(test)]
    pub(super) fn views(&self) -> Option<Box<[EffectView]>> {
        if self.active.is_empty() {
            return None;
        }
        let mut out = Vec::with_capacity(self.active.len());
        for e in &self.active {
            let (kind, x, y, side) = match e {
                Active::Chrono(c) => ("chrono", c.x, c.y, c.side),
                Active::Storm(s) => ("storm", s.x, s.y, s.side),
                Active::Nuke(n) => ("nuke", n.x, n.y, n.side),
                Active::Iron(i) => ("iron", i.x, i.y, i.side),
                Active::Shield(s) => ("shield", s.x, s.y, s.side),
                Active::Dominator(d) => ("dominator", d.x, d.y, d.side),
                Active::Mutate(m) => ("mutate", m.x, m.y, m.owner.side),
                Active::Reveal(r) if r.side == rera21_sim::battle::SIDE_PLAYER => {
                    ("reveal", r.x, r.y, r.side)
                }
                Active::Spy(s) if s.side == rera21_sim::battle::SIDE_PLAYER => {
                    ("spyplane", s.x, s.y, s.side)
                }
                Active::Reveal(_) | Active::Spy(_) => continue,
            };
            out.push(EffectView { kind, x, y, side });
        }
        (!out.is_empty()).then(|| out.into_boxed_slice())
    }
}

/// Iron Curtain / Genetic 3×3 launch order (baseline SuperClass::Launch).
pub(super) const CELL_3X3: [(i32, i32); 9] = [
    (0, 0),
    (1, 0),
    (1, -1),
    (0, -1),
    (-1, -1),
    (-1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// PsyDom::MindControlArea band → cumulative cell count (bands 0..=10).
pub(super) const CAPTURE_BAND_COUNTS: [usize; 11] = [1, 9, 21, 37, 61, 89, 121, 161, 205, 253, 309];

/// Native cell-spread offsets (first 309 entries; band 10).
pub(super) const NATIVE_SPREAD: [(i32, i32); 309] = include_spread();

/// Reverse lookup avoids rescanning the entire roster for every cell.
pub(super) fn capture_rank(dx: i32, dy: i32) -> usize {
    const RANK: [[u16; 21]; 21] = {
        let mut rank = [[u16::MAX; 21]; 21];
        let mut i = 0;
        while i < NATIVE_SPREAD.len() {
            let (x, y) = NATIVE_SPREAD[i];
            rank[(y + 10) as usize][(x + 10) as usize] = i as u16;
            i += 1;
        }
        rank
    };
    if dx.unsigned_abs() > 10 || dy.unsigned_abs() > 10 {
        return usize::MAX;
    }
    usize::from(RANK[(dy + 10) as usize][(dx + 10) as usize])
}

const fn include_spread() -> [(i32, i32); 309] {
    // Compact embedding of baseline NativeCellSpread[0..309].
    [
        (0, 0),
        (1, -1),
        (0, -1),
        (-1, -1),
        (-1, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
        (-1, -2),
        (0, -2),
        (1, -2),
        (-2, -1),
        (2, -1),
        (-2, 0),
        (2, 0),
        (-2, 1),
        (2, 1),
        (-1, 2),
        (0, 2),
        (1, 2),
        (-1, -3),
        (0, -3),
        (1, -3),
        (-2, -2),
        (2, -2),
        (-3, -1),
        (3, -1),
        (-3, 0),
        (3, 0),
        (-3, 1),
        (3, 1),
        (-2, 2),
        (2, 2),
        (-1, 3),
        (0, 3),
        (1, 3),
        (-1, -4),
        (0, -4),
        (1, -4),
        (-3, -3),
        (-2, -3),
        (2, -3),
        (3, -3),
        (-3, -2),
        (3, -2),
        (-4, -1),
        (4, -1),
        (-4, 0),
        (4, 0),
        (-4, 1),
        (4, 1),
        (-3, 2),
        (3, 2),
        (-3, 3),
        (-2, 3),
        (2, 3),
        (3, 3),
        (-1, 4),
        (0, 4),
        (1, 4),
        (-1, -5),
        (0, -5),
        (1, -5),
        (-3, -4),
        (-2, -4),
        (2, -4),
        (3, -4),
        (-4, -3),
        (4, -3),
        (-4, -2),
        (4, -2),
        (-5, -1),
        (5, -1),
        (-5, 0),
        (5, 0),
        (-5, 1),
        (5, 1),
        (-4, 2),
        (4, 2),
        (-4, 3),
        (4, 3),
        (-3, 4),
        (-2, 4),
        (2, 4),
        (3, 4),
        (-1, 5),
        (0, 5),
        (1, 5),
        (-1, -6),
        (0, -6),
        (1, -6),
        (-3, -5),
        (-2, -5),
        (2, -5),
        (3, -5),
        (-4, -4),
        (4, -4),
        (-5, -3),
        (5, -3),
        (-5, -2),
        (5, -2),
        (-6, -1),
        (6, -1),
        (-6, 0),
        (6, 0),
        (-6, 1),
        (6, 1),
        (-5, 2),
        (5, 2),
        (-5, 3),
        (5, 3),
        (-4, 4),
        (4, 4),
        (-3, 5),
        (-2, 5),
        (2, 5),
        (3, 5),
        (-1, 6),
        (0, 6),
        (1, 6),
        (-1, -7),
        (0, -7),
        (1, -7),
        (-3, -6),
        (-2, -6),
        (2, -6),
        (3, -6),
        (-5, -5),
        (-4, -5),
        (4, -5),
        (5, -5),
        (-5, -4),
        (5, -4),
        (-6, -3),
        (6, -3),
        (-6, -2),
        (6, -2),
        (-7, -1),
        (7, -1),
        (-7, 0),
        (7, 0),
        (-7, 1),
        (7, 1),
        (-6, 2),
        (6, 2),
        (-6, 3),
        (6, 3),
        (-5, 4),
        (5, 4),
        (-5, 5),
        (-4, 5),
        (4, 5),
        (5, 5),
        (-3, 6),
        (-2, 6),
        (2, 6),
        (3, 6),
        (-1, 7),
        (0, 7),
        (1, 7),
        (-1, -8),
        (0, -8),
        (1, -8),
        (-3, -7),
        (-2, -7),
        (2, -7),
        (3, -7),
        (-5, -6),
        (-4, -6),
        (4, -6),
        (5, -6),
        (-6, -5),
        (6, -5),
        (-6, -4),
        (6, -4),
        (-7, -3),
        (7, -3),
        (-7, -2),
        (7, -2),
        (-8, -1),
        (8, -1),
        (-8, 0),
        (8, 0),
        (-8, 1),
        (8, 1),
        (-7, 2),
        (7, 2),
        (-7, 3),
        (7, 3),
        (-6, 4),
        (6, 4),
        (-6, 5),
        (6, 5),
        (-5, 6),
        (-4, 6),
        (4, 6),
        (5, 6),
        (-3, 7),
        (-2, 7),
        (2, 7),
        (3, 7),
        (-1, 8),
        (0, 8),
        (1, 8),
        (-1, -9),
        (0, -9),
        (1, -9),
        (-3, -8),
        (-2, -8),
        (2, -8),
        (3, -8),
        (-5, -7),
        (-4, -7),
        (4, -7),
        (5, -7),
        (-6, -6),
        (6, -6),
        (-7, -5),
        (7, -5),
        (-7, -4),
        (7, -4),
        (-8, -3),
        (8, -3),
        (-8, -2),
        (8, -2),
        (-9, -1),
        (9, -1),
        (-9, 0),
        (9, 0),
        (-9, 1),
        (9, 1),
        (-8, 2),
        (8, 2),
        (-8, 3),
        (8, 3),
        (-7, 4),
        (7, 4),
        (-7, 5),
        (7, 5),
        (-6, 6),
        (6, 6),
        (-5, 7),
        (-4, 7),
        (4, 7),
        (5, 7),
        (-3, 8),
        (-2, 8),
        (2, 8),
        (3, 8),
        (-1, 9),
        (0, 9),
        (1, 9),
        (-1, -10),
        (0, -10),
        (1, -10),
        (-3, -9),
        (-2, -9),
        (2, -9),
        (3, -9),
        (-5, -8),
        (-4, -8),
        (4, -8),
        (5, -8),
        (-7, -7),
        (-6, -7),
        (6, -7),
        (7, -7),
        (-7, -6),
        (7, -6),
        (-8, -5),
        (8, -5),
        (-8, -4),
        (8, -4),
        (-9, -3),
        (9, -3),
        (-9, -2),
        (9, -2),
        (-10, -1),
        (10, -1),
        (-10, 0),
        (10, 0),
        (-10, 1),
        (10, 1),
        (-9, 2),
        (9, 2),
        (-9, 3),
        (9, 3),
        (-8, 4),
        (8, 4),
        (-8, 5),
        (8, 5),
        (-7, 6),
        (7, 6),
        (-7, 7),
        (-6, 7),
        (6, 7),
        (7, 7),
        (-5, 8),
        (-4, 8),
        (4, 8),
        (5, 8),
        (-3, 9),
        (-2, 9),
        (2, 9),
        (3, 9),
        (-1, 10),
        (0, 10),
        (1, 10),
    ]
}

#[cfg(test)]
mod sky_tests {
    use super::super::weather::{LightningEffect, WeatherGlobals};
    use super::*;
    use crate::rules::Rules;
    use rera21_sim::battle::Battle;
    use std::collections::BTreeMap;

    #[test]
    fn simultaneous_powers_and_protections_keep_early_and_late_targets() {
        let mut powers = Powers::default();
        for id in 1..=513 {
            powers.set_warped(id, 120);
            powers.add_iron(IronCurtainEffect::new(1, id as i32, 0));
        }
        let views = powers.views().unwrap();
        assert_eq!(views.len(), 513);
        for id in 1..=513 {
            assert_eq!(views[id as usize - 1].x, id as i32);
            assert!(powers.is_warped(id, 119));
            assert!(!powers.is_warped(id, 120));
        }
        powers.clear_warped(1);
        assert!(powers.allows_hit(1, 100));
        assert!(!powers.allows_hit(2, 100));
    }

    #[test]
    fn shields_notify_each_caster_at_the_authored_lead_time_once() {
        use rera21_sim::battle::{CombatVisualKind, PowerPhase};
        let mut powers = Powers::default();
        let mut battle = Battle::new(4, 4, vec![], vec![false; 16]);
        battle.set_campaign(true);
        let rules = Rules::new(&BTreeMap::new());
        let mut globals = PowerGlobals::default();
        globals.strike.force_frames = 500;
        globals.strike.force_fade = 75;
        globals.strike.force_blackout = 1000;
        for side in [0, 1] {
            powers.shield_timers(0, side, 1, 1, &globals.strike);
        }
        assert_eq!(powers.blackout_pending, [(0, 1000), (1, 1000)]);
        let mut meta = HashMap::new();
        let mut next = 10;
        for tick in 1..=426 {
            battle.tick();
            powers.tick(
                &mut LiveBattle::new(&mut battle, &rules, &mut meta, &mut next),
                &globals,
                &HashMap::new(),
                &Flights::default(),
            );
            let mut voices = battle.combat_visuals().iter().filter_map(|e| {
                (e.kind == CombatVisualKind::Power(PowerPhase::ShieldFading)).then_some(e.side)
            });
            if tick == 425 {
                assert_eq!(voices.next(), Some(0));
                assert_eq!(voices.next(), Some(1));
            }
            assert_eq!(voices.next(), None);
        }
    }

    #[test]
    fn dominator_outranks_manifesting_storm() {
        let weather = WeatherGlobals::read(&[
            ("LightningDeferment".into(), "0".into()),
            ("LightningStormDuration".into(), "40".into()),
        ]);
        let mut powers = Powers::default();
        powers.add_storm(LightningEffect::new(1, 3, 3, &weather), 1);
        let blocked = vec![false; 16];
        let mut battle = Battle::new(4, 4, vec![], blocked);
        let rules = Rules::new(&BTreeMap::new());
        let globals = PowerGlobals {
            weather,
            ..PowerGlobals::default()
        };
        let mut meta = HashMap::new();
        let mut next_id = 10u32;
        // First tick: deferment 0 → manifest.
        powers.tick(
            &mut LiveBattle::new(&mut battle, &rules, &mut meta, &mut next_id),
            &globals,
            &HashMap::new(),
            &Flights::default(),
        );
        assert!(matches!(powers.sky_overlay(), SkyOverlay::Storm));
        powers.add_dominator(PsychicDominatorEffect::new(0, 1, 1));
        assert!(matches!(
            powers.sky_overlay(),
            SkyOverlay::Dominator { fading: false, .. }
        ));
    }
}
