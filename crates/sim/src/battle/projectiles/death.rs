//! A lethal transition may start another blast before the current one
//! has finished visiting its receivers. Keep those cursors off the call stack.
use super::{Battle, CrashPayload, Flight};
use crate::battle::{
    CombatVisualKind, KIND_INFANTRY, LossCause, Unit, VeteranLevel, WarheadEffects,
};
use alloc::vec::Vec;
use core::ops::Range;

struct Casualty {
    id: u32,
    pieces: Option<crate::combat::debris::Loss>,
    infantry_code: u8,
    source: crate::battle::DamageOwner,
    cause: LossCause,
}

pub(super) struct Trigger {
    unit: Unit,
    position: [i32; 3],
    deck: bool,
    payload: CrashPayload,
    casualty: Option<Casualty>,
}

struct Visit {
    round: Flight,
    effects: WarheadEffects,
    impact: usize,
    base: usize,
    receivers: Range<usize>,
    pending_before: usize,
    casualty: Option<Casualty>,
}

#[derive(Default)]
pub(super) struct Chain {
    active: bool,
    pub(super) pending: Vec<Trigger>,
    suspended: Vec<Visit>,
}

impl Battle {
    /// The current numbered mount arms the death trigger. Merely having a
    /// configured payload does not arm a vehicle carrying a different gunner.
    pub(in crate::battle) fn explodes_on_loss(&self, ui: usize) -> bool {
        self.abilities.rows.get(ui).is_some_and(|r| r.explodes)
            || self.agents[ui].ballistics[usize::from(self.is_braced(ui))].suicide
    }

    pub(super) fn suicide_release(&mut self, ui: usize) {
        let unit = self.units[ui];
        let strength = self.unit_max_hp(ui);
        if self.power_damage(unit.id, strength, 0, unit.side, true) > 0 && self.units[ui].hp <= 0 {
            self.combat_fell(ui, 1);
        }
    }

    pub(in crate::battle) fn resolving_death_weapon(&self) -> bool {
        self.projectiles.deaths.active
    }

    /// Mission actions run after combat has been observed. Keep wounds from
    /// their secondary explosions for the next observation, like early powers.
    pub(in crate::battle) fn scripted_fall(
        &mut self,
        ui: usize,
        infantry_death: u8,
        cause: LossCause,
    ) {
        let previous = core::mem::replace(&mut self.projectiles.before_projectiles, true);
        self.record_fall(ui, infantry_death, self.units[ui].side, cause);
        self.projectiles.before_projectiles = previous;
    }

    /// Everything a casualty sets off, in order: its own death weapon, then the
    /// charge attached to it. Both finish before the next receiver of the
    /// enclosing blast is hurt. Return true if that pass will finish the body.
    pub(in crate::battle) fn release_death_payloads(
        &mut self,
        ui: usize,
        infantry_code: u8,
        source: crate::battle::DamageOwner,
        cause: LossCause,
    ) -> bool {
        let unit = self.units[ui];
        let mut weapon = self
            .death_weapon(ui)
            .filter(|_| cause != LossCause::Drowned);
        let mut charge = self.take_charge(unit.id);
        // A warhead that arms charges has no blast of its own. The casualty
        // attaches a charge to itself, unless it already carries one, and
        // that charge goes off with the body. Only infantry can plant.
        if weapon.is_some_and(|w| w.effects.ivan_bomb) {
            weapon = None;
            if charge.is_none() && unit.kind == KIND_INFANTRY {
                charge = Some((unit.id, unit.side));
                self.emit_visual(ui, CombatVisualKind::ChargeAttached);
            }
        }
        if weapon.is_none() && charge.is_none() {
            return false;
        }
        // The first entry pushed finishes last, after any nested casualties.
        let first = self.projectiles.deaths.pending.len();
        let pieces = self.launch_vehicle_pieces(ui);
        if let Some((planter, side)) = charge {
            self.queue_charge(ui, planter, side);
        }
        if let Some(payload) = weapon {
            let position = self.object_center_256(ui);
            let deck = self.surface_position_at(ui).1;
            self.queue_blast(unit, position, deck, payload);
        }
        self.projectiles.deaths.pending[first].casualty = Some(Casualty {
            id: unit.id,
            pieces,
            infantry_code,
            source,
            cause,
        });
        self.resolve_death_chain();
        true
    }

    fn death_weapon(&self, ui: usize) -> Option<CrashPayload> {
        if !self.explodes_on_loss(ui) {
            return None;
        }
        let row = self.abilities.rows.get(ui)?;
        let mode = self.agents[ui].gunner_mode().unwrap_or(0);
        let elite = row.veteran.level == VeteranLevel::Elite;
        self.death_payloads.get(&(row.type_key, mode))?[usize::from(elite)]
    }

    /// An attached charge explodes with the global charge damage and warhead,
    /// whoever planted it. A living planter is spared by its own charge.
    /// Without one, the blast has no source and no treaty to respect.
    pub(in crate::battle) fn queue_charge(&mut self, host: usize, planter: u32, side: u8) {
        let mut payload = *self.charge_payload();
        payload.blast.damage = self.combat_damage_rules().ivan_damage;
        payload.blast.affects_allies |= planter == 0;
        let source = Unit {
            id: planter,
            side: if planter == 0 { 0 } else { side },
            ..self.units[host]
        };
        // A charge sits at the origin of its host. On a structure that is the
        // first cell of the foundation, not the centre.
        let (mut position, deck) = self.surface_position_at(host);
        let height = i32::try_from(self.agents[host].motion.air_height).unwrap_or(i32::MAX);
        position[2] = position[2].saturating_add(height);
        self.queue_blast(source, position, deck, payload);
    }

    pub(super) fn queue_blast(
        &mut self,
        mut unit: Unit,
        position: [i32; 3],
        deck: bool,
        payload: CrashPayload,
    ) {
        unit.x = (position[0] + 128).div_euclid(256);
        unit.y = (position[1] + 128).div_euclid(256);
        self.projectiles.deaths.pending.push(Trigger {
            unit,
            position,
            deck,
            payload,
            casualty: None,
        });
    }

    /// Run the queued blasts. A nested call leaves them to the chain in progress.
    pub(in crate::battle) fn resolve_death_chain(&mut self) {
        if self.projectiles.deaths.active {
            return;
        }
        self.projectiles.deaths.active = true;
        self.ensure_occupancy();
        let mut current: Option<Visit> = None;
        loop {
            // A waiting charge belongs to the outer casualty. Only blasts
            // added by this visit may interrupt its remaining receivers.
            let waiting = current.as_ref().map_or(0, |v| v.pending_before);
            if self.projectiles.deaths.pending.len() > waiting
                && let Some(next) = self.projectiles.deaths.pending.pop()
            {
                self.projectiles.deaths.suspended.extend(current.take());
                current = Some(self.open_death_blast(next));
                continue;
            }
            let Some(visit) = current.as_mut() else { break };
            if !visit.receivers.is_empty() {
                self.damage_receivers(
                    &visit.round,
                    &mut visit.receivers,
                    visit.effects,
                    Some(visit.impact),
                );
                continue;
            }
            self.projectiles.candidates.truncate(visit.base);
            let round = visit.round;
            if !visit.effects.psychedelic && !visit.effects.psychic_damage {
                self.apply_terrain_damage(&round, round.aim_x, round.aim_y);
            }
            if let Some(point) = round.contact_point.filter(|_| round.inviso) {
                self.offset_impact_image(visit.impact, point);
            }
            if !self.projectiles.debris_profiles.is_empty() {
                self.admit_impact_debris(&round, round.contact_point, round.aim_x, round.aim_y);
            }
            self.admit_impact(visit.impact);
            if let Some(body) = visit.casualty.take()
                && let Some(ui) = self.index_of(body.id)
            {
                self.finish_fall(ui, body.infantry_code, body.source, body.cause, body.pieces);
            }
            current = self.projectiles.deaths.suspended.pop();
        }
        self.projectiles.deaths.active = false;
    }

    /// Casualties of `act` go off once it has finished moving units about.
    pub(in crate::battle) fn defer_death_chain(&mut self, act: impl FnOnce(&mut Self)) {
        let nested = core::mem::replace(&mut self.projectiles.deaths.active, true);
        act(self);
        self.projectiles.deaths.active = nested;
        self.resolve_death_chain();
    }

    fn open_death_blast(&mut self, trigger: Trigger) -> Visit {
        let Trigger {
            unit,
            position,
            deck,
            payload,
            casualty,
        } = trigger;
        let pending_before = self.projectiles.deaths.pending.len();
        let round = Self::death_round(unit, position, deck, payload);
        let (x, y) = (unit.x, unit.y);
        let impact = self.open_impact(&round, x, y, false);
        if let Some((level, radius)) = payload.radiation {
            self.create_rad_site_256(x, y, level, radius);
        }
        let effects = payload.effects;
        self.blast_scenery(&round, (x, y), effects);
        // Without CellSpread the blast still reaches what stands exactly on
        // the point, such as the carrier of a charge.
        let base = self.projectiles.candidates.len();
        self.area_receivers(&round, (x, y), false);
        let receivers = base..self.projectiles.candidates.len();
        Visit {
            pending_before,
            casualty,
            round,
            effects,
            impact,
            base,
            receivers,
        }
    }
}

#[cfg(test)]
mod tests;
