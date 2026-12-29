//! Hunt scores a candidate only when a contact is needed. A held target
//! keeps its order until it dies, leaves visibility or becomes ineligible.
use super::{Battle, Order};
use core::cmp::Reverse;

impl Battle {
    pub(in crate::battle) fn threat_distance(&self, origin: [i32; 3], ti: usize) -> i128 {
        Self::threat_separation(origin, self.object_center_256(ti))
    }

    pub(in crate::battle) fn threat_separation(origin: [i32; 3], center: [i32; 3]) -> i128 {
        let mut square = 0_u64;
        for axis in 0..3 {
            let d = u64::from(origin[axis].abs_diff(center[axis]));
            square = square.saturating_add(d * d);
        }
        i128::from(square.isqrt())
    }

    /// Hunt uses world coordinates. A guard scores whole cells within a search band.
    pub(in crate::battle) fn threat_score(&self, ui: usize, ti: usize, distance: i128) -> i128 {
        let override_weights = self
            .abilities
            .threat_overrides
            .get(&self.abilities.rows[ui].type_key);
        let weights = override_weights.unwrap_or(&self.abilities.globals.threat);
        let hunter = self.units[ui];
        let target = self.units[ti];
        let enemy = self.campaign_anger(hunter.side);
        if override_weights.is_none() && *weights == Default::default() {
            -distance
        } else {
            // Keep fractional coefficients until the final score.
            let armor = |i: usize| {
                self.agents[i]
                    .spec
                    .as_ref()
                    .map_or(0, |s| usize::from(s.armor.min(10)))
            };
            let mut rate = 0_i128;
            // Threat measures the opposing warhead against our armour. A
            // projectile unable to acquire us can still have a rated warhead.
            let opponent = self
                .select_engage_weapon(ti, ui)
                .map(|(_, gun)| gun)
                .or_else(|| {
                    let spec = self.agents[ti].spec.as_ref()?;
                    (spec.targets != 0).then(|| super::super::primary_weapon(spec))
                });
            if let Some(weapon) = opponent {
                let directed = matches!(self.agents[ti].order,
                    Order::Attack { target } | Order::Guard { target } if target == hunter.id);
                let multiplier = i128::from(weapon.verses[armor(ui)]);
                rate += i128::from(weights.target_effectiveness_q16)
                    * multiplier
                    * if directed { -1 } else { 1 }
                    / 1000;
            }
            let special = self.abilities.rows[ti].special_threat_q16;
            rate += i128::from(weights.target_special_threat_q16) * i128::from(special) / 65536;
            if enemy == Some(target.side) {
                rate += i128::from(weights.enemy_house_bonus_q16);
            }
            let mut range = 0;
            if let Some((_, weapon)) = self.select_engage_weapon(ui, ti) {
                range = weapon.range_256 / 256;
                rate += i128::from(weights.my_effectiveness_q16)
                    * i128::from(weapon.verses[armor(ti)])
                    / 1000;
            }
            rate += i128::from(weights.target_strength_q16) * i128::from(target.hp)
                / i128::from(self.unit_max_hp(ti).max(1));
            rate += i128::from(weights.target_distance_q16) * (distance - i128::from(range)).max(0);
            ((100_000 * 65536_i128 + rate) / 65536).max(1)
        }
    }

    pub(super) fn berserk_hunt_target(&self, ui: usize) -> Option<u32> {
        let origin = self.object_center_256(ui);
        let mut best = None;
        for (ti, target) in self.units.iter().enumerate() {
            if target.hp <= 0
                || target.in_parasite_limbo()
                || !self.combat_may_target(ui, ti)
                || !self.auto_target_visible(ui, ti)
                || !self.can_engage_target(ui, ti)
                || !self.worth_firing_at(ui, ti)
            {
                continue;
            }
            let distance = self.threat_distance(origin, ti);
            let score = self.threat_score(ui, ti, distance);
            let key = (score, Reverse(target.id));
            if best.is_none_or(|old| key > old) {
                best = Some(key);
            }
        }
        best.map(|(_, Reverse(id))| id)
    }
}
