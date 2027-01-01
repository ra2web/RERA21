//! Laser splinters use the impact cell as their origin and retain the
//! original shooter for hostility, armor, experience and kill accounting.
use super::{Battle, Flight, ImpactCollision, Shot, ShotEffect};
use crate::battle::{KIND_BASE, LaserSplit};

#[derive(Clone, Copy)]
pub(super) struct Optics {
    pub id: u32,
    pub firepower: crate::battle::VeteranRate,
}

impl Battle {
    pub(super) fn reflect_laser(&mut self, parent: &Flight, optics: Optics, x: i32, y: i32) {
        let Some(split) = self.laser_profile(optics.id).and_then(|p| p.split) else {
            return;
        };
        let upper = parent.collision == ImpactCollision::OnBridge;
        let Some(cell) = self.cell_index(x, y) else {
            return;
        };
        let Some(mark) = self
            .deck_mark(cell, upper && self.high_deck_at(cell))
            .checked_sub(1)
        else {
            return;
        };
        if parent.collision == ImpactCollision::Wall
            || self.index_of(parent.from_id).is_none()
            || self.units[mark as usize].kind == KIND_BASE
        {
            return;
        }

        // Visit occupied cells in concentric rings. A large footprint may be
        // reached from several cells. Each visit spends one ray.
        let radius = split.weapon.range_256 / 256;
        let mut cells = core::mem::take(&mut self.projectiles.reflection_cells);
        cells.clear();
        for cy in (y - radius).max(0)..=(y + radius).min(self.height - 1) {
            for cx in (x - radius).max(0)..=(x + radius).min(self.width - 1) {
                let Some(cell) = self.cell_index(cx, cy) else {
                    continue;
                };
                let Some(i) = self
                    .deck_mark(cell, upper && self.high_deck_at(cell))
                    .checked_sub(1)
                else {
                    continue;
                };
                let u = &self.units[i as usize];
                if u.hp <= 0 || u.id == parent.from_id || self.allied(parent.firer_side, u.side) {
                    continue;
                }
                let dx = (cx - x).abs();
                let dy = (cy - y).abs();
                let ring = dx.max(dy) + dx.min(dy) / 2;
                if ring == 0 || ring > radius {
                    continue;
                }
                // Only the northern row of the innermost ring runs east to west.
                let column = if ring == 1 && cy < y { -cx } else { cx };
                cells.push((ring, cy, column, i));
            }
        }
        cells.sort_unstable();
        let directed = cells.len().min(usize::from(split.count));
        for &(_, _, _, i) in &cells[..directed] {
            let u = self.units[i as usize];
            self.emit_reflection(parent, optics, split, (x, y), (u.id, u.x, u.y));
        }
        cells.clear();
        self.projectiles.reflection_cells = cells;

        // Independent ground rolls may coincide with a unit, another ray or
        // the origin. They have a coordinate target, never an object lock.
        for _ in directed..usize::from(split.count) {
            let tx = x + self.scenario_rng.range(0..=4) as i32 - 2;
            let ty = y + self.scenario_rng.range(0..=4) as i32 - 2;
            self.emit_reflection(parent, optics, split, (x, y), (0, tx, ty));
        }
    }

    fn emit_reflection(
        &mut self,
        parent: &Flight,
        optics: Optics,
        split: LaserSplit,
        origin: (i32, i32),
        target: (u32, i32, i32),
    ) {
        let Some(profile) = self.laser_profile(split.child) else {
            return;
        };
        let mut trace = profile.trace(parent.firer_side, self.mission_house(parent.from_id));
        trace.reflected = true;
        trace.width = 1;
        let color = profile.color;
        let (x, y) = origin;
        let (mut to, mut tx, mut ty) = target;
        let mut collision = if to != 0 && self.unit_on_bridge(to) {
            ImpactCollision::OnBridge
        } else {
            ImpactCollision::None
        };
        if split.subject_to_walls
            && let Some([wx, wy]) = self.wall_contact(
                [x * 256, y * 256, 0],
                [tx * 256, ty * 256, 0],
                (!split.inviso).then_some(256),
            )
        {
            (to, tx, ty) = (0, wx, wy);
            collision = ImpactCollision::Wall;
        }
        let damage = optics.firepower.apply(split.weapon.damage);
        let from_air_height = self.air_height(parent.to_id);
        self.shot_buf.push(Shot {
            from: parent.from_id,
            to,
            x,
            y,
            tx,
            ty,
            tick: self.tick,
            flight: 0,
            style: 0,
            anim: split.anim,
            beam: Some(color),
            slot: parent.slot,
            yaw32: 0,
            hull_yaw32: 0,
            effect: ShotEffect {
                laser: Some(trace),
                elite: parent.elite,
                gunner_mode: parent.gunner_mode,
                source_air_height: from_air_height,
                target_air_height: self.air_height(to),
                damage,
                profile: split.impact_id,
                ..ShotEffect::default()
            },
        });
        let child = Flight {
            rider_host: parent.rider_host,
            control: false,
            particle_carrier: false,
            boarding: false,
            rest_contact: false,
            launch_row: None,
            after_unit: self.order_bank.next_activation.saturating_sub(1),
            displaced: false,
            effect_prefix: self.projectiles.animation_id,
            elite: parent.elite,
            gunner_mode: parent.gunner_mode,
            inviso: split.inviso,
            cluster: split.cluster,
            rocket: 0,
            missile: None,
            shell: None,
            contact_point: None,
            optics: Some(Optics {
                id: split.child,
                ..optics
            }),
            due_tick: self.tick,
            from_id: parent.from_id,
            to_id: to,
            from_x: x,
            from_y: y,
            from_air_height,
            aim_x: tx,
            aim_y: ty,
            style: 0,
            flight: 0,
            anim: split.anim,
            impact_id: split.impact_id,
            damage,
            verses: split.weapon.verses,
            firer_side: parent.firer_side,
            targets: split.weapon.targets,
            spread_256: 0,
            edge_1000: 1000,
            affects_allies: false,
            slot: parent.slot,
            payload_id: split.payload_id,
            infantry_death: split.infantry_death,
            collision,
            wall: false,
            wall_absolute: false,
            wood: false,
            shrapnel_count: 0,
            shrapnel_damage: 0,
            shrapnel_range_256: 0,
            shrapnel_speed_256: 0,
            shrapnel_targets: 0,
            is_shrapnel: true,
            rad_level: 0,
            rad_radius_256: 0,
        };
        self.projectiles.flights.push(child);
    }
}
