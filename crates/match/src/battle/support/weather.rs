//! LightningStorm: deferment → manifest → cloud bolts with scatter.

use rera21_sim::battle::{Battle, PowerPhase};

use super::entry_value;
use crate::rules::{Rules, parse_bool, parse_i32_floor};

const DEFAULT_DEFERMENT: u32 = 50;
const DEFAULT_DURATION: u32 = 300;
const DEFAULT_DAMAGE: i32 = 250;
const DEFAULT_HIT_DELAY: u32 = 15;
const DEFAULT_SCATTER_DELAY: u32 = 20;
const DEFAULT_CELL_SPREAD: i32 = 8;
const DEFAULT_SEPARATION: i32 = 3;
const DEFAULT_CLOUD_TICKS: u32 = 60;
/// Announcements repeat every fifteen game seconds of the countdown.
const WARNING_INTERVAL: u32 = 15 * 15;

#[derive(Clone, Debug, Default)]
pub(super) struct WeatherGlobals {
    pub deferment: u32,
    pub print_text: bool,
    pub duration: u32,
    pub damage: i32,
    pub hit_delay: u32,
    pub scatter_delay: u32,
    pub cell_spread: i32,
    pub separation: i32,
    pub warhead: String,
    pub cloud_ticks: Vec<u32>,
    pub strike_ticks: Vec<u32>,
    pub bolt_count: usize,
    pub bolt_ticks: Vec<u32>,
    pub sound_count: usize,
    pub explosion_ticks: u32,
    pub metallic: rera21_sim::combat::debris::Profile,
    pub cloud_lift: u16,
}

impl WeatherGlobals {
    /// Read the storm keys of `[General]`.
    pub(super) fn read(general: &[(String, String)]) -> Self {
        let number = |key| entry_value(general, key).and_then(parse_i32_floor);
        let ticks = |key| number(key).and_then(|v| u32::try_from(v).ok());
        Self {
            deferment: ticks("LightningDeferment").unwrap_or(DEFAULT_DEFERMENT),
            print_text: entry_value(general, "LightningPrintText")
                .is_none_or(|value| parse_bool(value, true)),
            duration: ticks("LightningStormDuration")
                .unwrap_or(DEFAULT_DURATION)
                .max(1),
            damage: number("LightningDamage").unwrap_or(DEFAULT_DAMAGE).max(0),
            hit_delay: ticks("LightningHitDelay")
                .unwrap_or(DEFAULT_HIT_DELAY)
                .max(1),
            scatter_delay: ticks("LightningScatterDelay")
                .unwrap_or(DEFAULT_SCATTER_DELAY)
                .max(1),
            cell_spread: number("LightningCellSpread")
                .unwrap_or(DEFAULT_CELL_SPREAD)
                .max(0),
            separation: number("LightningSeparation")
                .unwrap_or(DEFAULT_SEPARATION)
                .max(0),
            warhead: entry_value(general, "LightningWarhead")
                .unwrap_or("")
                .to_string(),
            cloud_ticks: Vec::new(),
            strike_ticks: Vec::new(),
            bolt_count: 0,
            bolt_ticks: Vec::new(),
            sound_count: 0,
            explosion_ticks: 0,
            metallic: Default::default(),
            cloud_lift: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Cloud {
    x: i32,
    y: i32,
    animation: u64,
    strike_at: Option<u32>,
}

enum StormState {
    Approaching,
    Manifesting,
}

pub(super) struct LightningEffect {
    pub side: u8,
    pub x: i32,
    pub y: i32,
    state: StormState,
    start_left: u32,
    end_left: u32,
}

impl LightningEffect {
    pub(super) fn visible(&self) -> bool {
        matches!(self.state, StormState::Manifesting)
    }

    pub(super) fn new(side: u8, x: i32, y: i32, g: &WeatherGlobals) -> Self {
        Self {
            side,
            x,
            y,
            state: StormState::Approaching,
            start_left: g.deferment,
            end_left: g.duration,
        }
    }

    /// Returns true when finished.
    pub(super) fn tick(
        &mut self,
        battle: &mut Battle,
        g: &WeatherGlobals,
        clouds: &Clouds,
    ) -> bool {
        if !self.visible() {
            if self.start_left > 0 {
                // Only countdown transitions issue warnings. The initial value
                // has not yet been reached by a transition, even for exact multiples.
                if g.print_text
                    && self.start_left < g.deferment
                    && self.start_left.is_multiple_of(WARNING_INTERVAL)
                {
                    battle.power_visual(self.side, self.x, self.y, PowerPhase::StormApproaching);
                }
                self.start_left -= 1;
                return false;
            }
            self.state = StormState::Manifesting;
            if g.deferment > 0 {
                battle.begin_storm_outage(self.side, self.end_left);
            }
            if g.print_text {
                battle.power_visual(self.side, self.x, self.y, PowerPhase::StormStart);
            }
        }

        self.end_left == 0 && clouds.live.is_empty()
    }

    pub(super) fn generate(
        &mut self,
        battle: &mut Battle,
        g: &WeatherGlobals,
        clouds: &mut Clouds,
    ) {
        // The environment visits the outgoing world frame before actors.
        // Resolve all mature bolts before consuming the next cloud's draws.
        // Inserting it here also gives it its first animation visit this step.
        if !self.visible() || self.end_left == 0 {
            return;
        }
        self.end_left -= 1;
        let frame = battle.tick_count().saturating_sub(1);
        if frame.is_multiple_of(g.hit_delay.max(1)) {
            clouds.spawn(self.side, self.x, self.y, g, battle);
        }
        if g.scatter_delay != 0
            && g.cell_spread > 0
            && frame.is_multiple_of(g.scatter_delay)
            && let Some((x, y)) = self.pick_scatter(battle, g, clouds)
        {
            clouds.spawn(self.side, x, y, g, battle);
        }
    }

    fn pick_scatter(
        &self,
        battle: &mut Battle,
        g: &WeatherGlobals,
        clouds: &Clouds,
    ) -> Option<(i32, i32)> {
        let half = (g.cell_spread / 2) as u32;
        for _ in 0..3 {
            let x = self.x.saturating_add(battle.power_scatter(half));
            let y = self.y.saturating_add(battle.power_scatter(half));
            if battle.power_in_bounds(x, y)
                && clouds
                    .live
                    .iter()
                    .all(|c| (c.x - x).abs() + (c.y - y).abs() >= g.separation)
            {
                return Some((x, y));
            }
        }
        None
    }
}

/// Scripted bolts and storms share one ordered list, including the clouds
/// still fading after discharge. Only a storm controls lighting and radar.
#[derive(Default)]
pub(super) struct Clouds {
    live: Vec<Cloud>,
}

impl Clouds {
    pub(super) fn expire(&mut self, battle: &Battle) {
        self.live
            .retain(|cloud| battle.impact_logic_age(cloud.animation).is_some());
    }

    /// The weather pass precedes the world object pass. A cloud which
    /// crossed its middle during the last visit discharges exactly once.
    pub(super) fn discharge(
        &mut self,
        battle: &mut Battle,
        rules: &Rules,
        g: &WeatherGlobals,
        side: u8,
    ) {
        for cloud in self.live.iter_mut().rev() {
            let Some(strike) = cloud.strike_at else {
                continue;
            };
            if !battle
                .impact_logic_age(cloud.animation)
                .is_some_and(|age| age >= strike)
            {
                continue;
            }
            cloud.strike_at = None;
            let (x, y) = (cloud.x, cloud.y);
            let variant = (g.bolt_count > 0).then(|| battle.power_variant(g.bolt_count) as u16);
            let ticks = variant
                .and_then(|i| g.bolt_ticks.get(usize::from(i)))
                .copied()
                .unwrap_or(0);
            let animation = battle.admit_power_animation(ticks);
            // Selection is part of the world stream, even when audio is muted.
            let sound = (g.sound_count > 0).then(|| battle.power_variant(g.sound_count) as u16);
            battle.power_visual(
                side,
                x,
                y,
                PowerPhase::StormBolt {
                    variant,
                    sound,
                    animation,
                },
            );
            let animation = battle.admit_power_animation(g.explosion_ticks);
            battle.power_visual(side, x, y, PowerPhase::StormImpact { animation });
            if let Some(wh) = rules.warhead(&g.warhead) {
                let before = battle.strike_site(x, y);
                super::strikes::power_blast(battle, side, 0, x, y, g.damage, wh);
                battle.finish_lightning(side, x, y, before, &g.metallic);
            }
        }
    }

    pub(super) fn spawn(
        &mut self,
        side: u8,
        x: i32,
        y: i32,
        g: &WeatherGlobals,
        battle: &mut Battle,
    ) {
        let (index, duration) = if g.cloud_ticks.is_empty() {
            (0, DEFAULT_CLOUD_TICKS)
        } else {
            let i = battle.power_variant(g.cloud_ticks.len());
            (i, g.cloud_ticks[i])
        };
        if duration == 0 {
            return;
        }
        let strike_at = g
            .strike_ticks
            .get(index)
            .copied()
            .unwrap_or(duration / 2 + 1);
        let animation = battle.admit_power_animation(duration);
        self.live.push(Cloud {
            x,
            y,
            animation,
            strike_at: Some(strike_at),
        });
        battle.power_visual(
            side,
            x,
            y,
            PowerPhase::StormCloud {
                variant: index as u16,
                lift: g.cloud_lift,
                animation,
            },
        );
    }
}

#[cfg(test)]
mod tests;
