//! Explicit fire at a fixed cell. A cell is never converted to an object ID:
//! fog, a departing victim and a later arrival cannot grant a tracking lock.
use super::{
    Battle, KIND_BASE, MOBILITY_FLY, Order, TARGETS_ALL, WeaponRef, kind_stats, naval,
    select_slot, targets_match,
};

impl Battle {
    /// Only a vehicle free to drive can close the distance after the click.
    /// Test a parked gun with its live weapon and firing position; reload
    /// and facing are execution details, not reasons to refuse an order.
    pub(super) fn berth_allows_attack(&self, ui: usize, ti: usize) -> bool {
        if self.bunker_vehicle_link(ui).is_none() {
            return true;
        }
        let (u, t) = (self.units[ui], self.units[ti]);
        self.in_attack_range(ui, ti, super::chebyshev(u.x, u.y, t.x, t.y))
    }

    pub(super) fn accepts_player_attack(&self, ui: usize, ti: usize) -> bool {
        !self.parachuting_at(ui)
            && (self.can_engage_target(ui, ti) || self.c4_pair(ui, ti))
            && self.berth_allows_attack(ui, ti)
    }

    pub fn can_force_attack(&self, ids: &[u32], target: u32) -> bool {
        let Some(ti) = self.index_of(target) else {
            return false;
        };
        self.winner.is_none()
            && self.units[ti].hp > 0
            && ids.iter().any(|&id| {
                id != target
                    && self.index_of(id).is_some_and(|ui| {
                        self.player_controls_at(ui)
                            && !self.is_berserk(id)
                            && self.can_engage_target(ui, ti)
                            && self.berth_allows_attack(ui, ti)
                            && self.tracked_target_visible(ui, ti)
                            && self.hit_damage(ui, ti) > 0
                            && self.agents[ui].special.capacity == 0
                            && !self.charge_weapon_vs(ui, ti)
                    })
            })
    }

    pub(super) fn ground_weapon(&self, ui: usize, x: i32, y: i32) -> Option<(u8, WeaponRef<'_>)> {
        let a = &self.agents[ui];
        let u = self.units[ui];
        if !self.player_controls_at(ui)
            || u.hp <= 0
            || a.motion.bridge_fall != 0
            || a.motion.descent.is_some()
            || a.special.engineer
            || a.special.capacity > 0
            || (a.mobility == MOBILITY_FLY && !self.deck_aircraft(u.id))
            || self.is_berserk(u.id)
            || self.factory_delivering(ui)
            || self.building_up(ui)
            || !self.weapon_powered(ui)
        {
            return None;
        }
        let (slot, mut weapon) = if let Some(spec) = &a.spec {
            let pref = if self.cell_is_water(x, y) {
                naval::sea_slot(&a.naval, &naval::NavalProfile::default(), false)
            } else {
                naval::land_slot(a.naval.land)
            };
            select_slot(spec, pref, a.naval.promoted, |w| {
                w.damage > 0 && w.range_256 > 0 && targets_match(w.targets, false)
            })?
        } else {
            let stats = kind_stats(u.kind);
            if stats.damage <= 0 || stats.range <= 0 {
                return None;
            }
            (
                0,
                WeaponRef {
                    damage: stats.damage,
                    range_256: stats.range * 256,
                    rof: stats.cooldown,
                    verses: &[1000; 11],
                    targets: TARGETS_ALL,
                },
            )
        };
        if self.is_drain_weapon(u.id, slot) || self.warhead_effects(u.id, slot).ivan_bomb {
            return None;
        }
        self.bunker_weapon(ui, &mut weapon).then_some((slot, weapon))
    }

    /// None means the command cannot be issued. Some(false) means move
    /// into range before firing, retaining the cursor's fixed destination.
    pub fn ground_attack_reach(&self, ids: &[u32], x: i32, y: i32) -> Option<bool> {
        self.ground_reach(ids, x, y, false)
    }

    /// Unforced attacks on otherwise untargetable scenery require the
    /// terrain flag on the weapon selected for this particular cell.
    pub fn terrain_fire_reach(&self, ids: &[u32], x: i32, y: i32) -> Option<bool> {
        self.ground_reach(ids, x, y, true)
    }

    fn ground_reach(&self, ids: &[u32], x: i32, y: i32, terrain_only: bool) -> Option<bool> {
        if self.winner.is_some() || !self.in_bounds(x, y) || !self.player_dest_playable(x, y) {
            return None;
        }
        ids.iter().find_map(|&id| {
            let ui = self.index_of(id)?;
            let (slot, weapon) = self.ground_weapon(ui, x, y)?;
            if terrain_only && !self.agents[ui].ballistics[usize::from(slot)].terrain_fire {
                return None;
            }
            let parked = self.bunker_vehicle_link(ui).is_some();
            if ids.len() > 1 && !parked {
                return Some(false);
            }
            let near = self.ground_weapon_reaches(ui, x, y, slot, weapon.range_256);
            (!parked || near).then_some(ids.len() == 1 && near)
        })
    }

    pub(super) fn in_ground_range(&self, ui: usize, x: i32, y: i32) -> bool {
        let Some((slot, w)) = self.ground_weapon(ui, x, y) else {
            return false;
        };
        self.ground_weapon_reaches(ui, x, y, slot, w.range_256)
    }

    fn ground_weapon_point(&self, gun: &super::Ballistics, x: i32, y: i32) -> [i32; 3] {
        if gun.sonic_damage.is_some() {
            self.sonic_cell_point(x, y)
        } else {
            self.ground_aim_point(x, y)
        }
    }

    fn ground_weapon_reaches(&self, ui: usize, x: i32, y: i32, slot: u8, reach: i32) -> bool {
        let a = &self.agents[ui];
        let gun = a.ballistics[usize::from(slot)];
        let origin = self.surface_position_at(ui).0;
        let dest = self.ground_weapon_point(&gun, x, y);
        let range = a.target_range(reach, false);
        if !Self::cell_reach_from(origin, dest).allows(range, gun.minimum_256, gun.style == 1) {
            return false;
        }
        if !gun.subject_to_cliffs && !gun.subject_to_walls {
            return true;
        }
        let u = self.units[ui];
        let m = &a.motion;
        let from = if a.move_cooldown != 0 && self.is_ground_drive(ui) {
            (i32::from(m.from_x), i32::from(m.from_y), m.from_bridge)
        } else {
            (u.x, u.y, self.unit_on_bridge(u.id))
        };
        self.clear_to_cell(from.0, from.1, from.2, (x, y), gun)
    }

    pub(super) fn has_scenery(&self, x: i32, y: i32) -> bool {
        self.terrain_grid().and_then(|g| g.get(x, y)).is_some_and(|c| c.terrain_object)
    }

    pub(super) fn order_ground_one(&mut self, id: u32, x: i32, y: i32) -> bool {
        if self.ground_attack_reach(&[id], x, y).is_none() {
            return false;
        }
        self.cancel_boarding(&[id]);
        self.cancel_capture(&[id]);
        let Some(ui) = self.index_of(id) else {
            return false;
        };
        let scenery = self.has_scenery(x, y);
        self.assign_attack_order(ui, Order::AttackGround { x, y, scenery });
        let a = &mut self.agents[ui];
        a.garrison_target = None;
        a.sleeping = false;
        a.hunting = false;
        true
    }

    pub(super) fn ground_firing_destination(
        &mut self,
        ui: usize,
        x: i32,
        y: i32,
    ) -> Option<(i32, i32)> {
        let Some((slot, weapon)) = self.ground_weapon(ui, x, y) else {
            self.agents[ui].order = Order::Idle;
            return None;
        };
        let gun = self.agents[ui].ballistics[usize::from(slot)];
        let range = self.agents[ui].target_range(weapon.range_256, false);
        if self.in_ground_range(ui, x, y) || self.is_braced(ui) || self.units[ui].kind == KIND_BASE
        {
            self.agents[ui].firing_goal = None;
            return None;
        }
        self.seek_ground_firing_cell(ui, self.ground_weapon_point(&gun, x, y), range, gun)
    }

    pub(super) fn collect_ground_shot(&mut self, ui: usize, x: i32, y: i32) {
        if self.agents[ui].cooldown != 0 || !self.in_ground_range(ui, x, y)
            || (self.agents[ui].mobility == MOBILITY_FLY && !self.fixed_wing_can_fire(ui))
        {
            return;
        }
        if let Some((slot, weapon)) = self.ground_weapon(ui, x, y)
            && self.turret_slot_ready(ui, slot)
            && self.body_facing_cell(ui, slot, x, y)
        {
            let rof = weapon.rof;
            if self.agents[ui].wing_slots != 0 && self.dispatch_air_launch(ui, None, slot, rof) {
                return;
            }
            if self.agents[ui].naval.dive_enabled()
                && !self.agents[ui].ballistics[usize::from(slot)].silent_fire
                && self.prepare_dive_fire(self.units[ui].id)
            {
                return;
            }
            if self.units[ui].kind == KIND_BASE
                && !self.prepare_building_fire(ui, super::abilities::FireTarget::Ground(x, y), slot)
            {
                return;
            }
            self.collect_shot(ui, 0, x, y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::{Ballistics, KIND_TANK, OrderTarget, SIDE_ENEMY, SIDE_PLAYER, Unit};
    use crate::orders::{OrderFocus, OrderKind, OrderSpec};
    use alloc::vec;

    fn scene() -> Battle {
        let tank = |id, side, x, y| Unit {
            id,
            side,
            kind: KIND_TANK,
            x,
            y,
            hp: 240,
        };
        let mut b = Battle::new(
            20,
            20,
            vec![
                tank(1, SIDE_PLAYER, 2, 2),
                tank(2, SIDE_PLAYER, 4, 2),
                tank(3, SIDE_ENEMY, 18, 18),
            ],
            vec![false; 400],
        );
        let mut gun = Ballistics::default();
        gun.affects_allies = true;
        assert!(b.configure_ballistics(1, gun, Ballistics::default()));
        b
    }

    #[test]
    fn installed_gun_only_accepts_reachable_orders_without_blocking_other_members() {
        use crate::battle::{BuildingUse, MemberAction, Quarters, UnitSpec};
        let unit = |id, side, kind, x| Unit { id, side, kind, x, y: 2, hp: 5000 };
        let mut b = Battle::new(32, 5, vec![
            unit(1, SIDE_PLAYER, KIND_BASE, 3),
            unit(2, SIDE_PLAYER, KIND_TANK, 2),
            unit(3, SIDE_PLAYER, KIND_TANK, 8),
            unit(4, SIDE_ENEMY, KIND_BASE, 24),
            unit(5, SIDE_PLAYER, KIND_BASE, 19),
        ], vec![false; 160]);
        assert!(b.configure_quarters(1, Quarters { bunker: true, ..Quarters::default() }));
        assert!(b.configure_quarters(2, Quarters { bunkerable: true, ..Quarters::default() }));
        b.configure_driveway(1, Some(0), None, 0);
        assert!(b.configure_lift(1, 1, 1, 1));
        assert!(b.configure_lift(2, 0, 1, 1));
        assert!(b.enter(&[2], 1, BuildingUse::TankBunker));
        for _ in 0..130 {
            b.tick();
        }
        assert_eq!(b.bunker_host(2), Some(1));
        assert!(b.configure(2, UnitSpec {
            max_hp: 5000, targets: TARGETS_ALL, range_256: 3 * 256, damage: 40,
            rof: 20, speed: 6, armor: 0, verses: [1000; 11], secondary: None,
        }));
        b.set_bunker_combat(1000, 1000, 2);
        assert_eq!(b.ground_attack_reach(&[2], 8, 2), Some(true));
        assert_eq!(b.ground_attack_reach(&[2], 9, 2), None);
        assert_eq!(b.ground_attack_reach(&[2, 3], 15, 2), Some(false));
        assert!(b.can_force_attack(&[2], 3));
        assert!(!b.can_force_attack(&[2], 5));
        assert!(!b.can_player_attack(&[2], 4));
        assert!(!b.can_force_attack(&[2], 4));
        assert_eq!(b.group_pointer(&[2], 4), None);
        assert_eq!(b.group_pointer(&[2, 3], 4), Some(MemberAction::Fire));
        let cell = |x| OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x, y: 2 });
        assert_eq!(b.issue_player_orders(&[2], cell(8)), 1);
        assert_eq!(b.order_attack(&[2], 4, true), 0);
        assert_eq!(b.order_force_attack(&[2], 5, true), 0);
        assert_eq!(b.issue_player_orders(&[2, 3], cell(15)), 1);
        assert_eq!(b.order_force_attack(&[2, 3], 5, false), 1);
        assert_eq!(b.order_attack_now(&[2, 3], 4), &[3]);
        assert_eq!(b.player_order_target(2), Some(OrderTarget::AttackGround { x: 8, y: 2 }));
        assert_eq!(b.unit_order_depth(2), 0);
        assert_eq!(b.order_force_attack(&[2], 3, false), 1);
    }

    #[test]
    fn force_is_explicit_and_survives_the_launch_pass() {
        let mut b = scene();
        assert!(!b.can_player_attack(&[1], 2));
        assert!(!b.can_force_attack(&[2], 2));
        assert!(b.can_force_attack(&[1], 2));
        assert_eq!(b.order_force_attack(&[1], 2, false), 1);
        b.tick();
        assert!(b.shots().iter().any(|s| s.from == 1 && s.to == 2));
        assert!(b.units[1].hp < 240);
        assert!(!b.combat_may_target(1, 0));
        assert_eq!(
            b.player_order_target(1),
            Some(OrderTarget::Attack { target: 2 })
        );
        b.order_stop(&[1]);
        assert!(!b.directed_fire(0, 1));
    }

    #[test]
    fn force_cell_keeps_a_fixed_target_through_queue_fire_and_stop() {
        let mut b = scene();
        let focus = |x| OrderSpec {
            kind: OrderKind::ForceAttack,
            focus: OrderFocus::Cell { x, y: 3 },
            queued: true,
        };
        assert_eq!(b.ground_attack_reach(&[1], 3, 3), Some(true));
        assert_eq!(b.ground_attack_reach(&[1], 16, 3), Some(false));
        assert_eq!(b.ground_attack_reach(&[3], 3, 3), None);
        assert_eq!(b.issue_player_orders(&[1], focus(-1)), 0);
        assert_eq!(b.issue_player_orders(&[1], focus(3)), 1);
        assert_eq!(b.unit_order_depth(1), 1);
        b.tick();
        assert_eq!(b.unit_order_depth(1), 0);
        assert!(b.shots().iter().all(|s| s.from != 1));
        b.tick();
        assert_eq!(
            b.player_order_target(1),
            Some(OrderTarget::AttackGround { x: 3, y: 3 })
        );
        assert!(
            b.shots()
                .iter()
                .any(|s| (s.from, s.to, s.tx, s.ty) == (1, 0, 3, 3))
        );
        assert_eq!(b.units[1].hp, 240);
        b.order_stop(&[1]);
        assert_eq!(b.player_order_target(1), None);
    }

    #[test]
    fn shared_scenery_health_gates_damage_and_reopens_every_cell() {
        use crate::combat::debris::Blast;
        use crate::map::terrain::{Grid, TerrainObject};

        let mut b = scene();
        let mut grid = Grid::default();
        grid.resize(20, 20);
        let piece = TerrainObject {
            x: 7, y: 4, width: 2, height: 1, mask: 4, hp: 40, armor: 6, immune: false,
            legal_target: false,
        };
        assert!(grid.place_object(piece));
        assert!(!grid.place_object(TerrainObject { x: 6, ..piece }));
        assert!(!grid.get(6, 4).unwrap().terrain_object);
        assert!(grid.place_object(TerrainObject { y: 5, immune: true, ..piece }));
        let generation = grid.generation();
        assert!(b.bind_terrain(grid));
        assert_eq!(b.island_id(7, 4, false, 1), None);
        assert_eq!(b.terrain_fire_reach(&[1], 8, 4), None);
        b.agents[0].ballistics[0].terrain_fire = true;
        assert_eq!(
            b.terrain_fire_reach(&[1], 8, 4),
            b.ground_attack_reach(&[1], 8, 4)
        );
        assert!(b.order_ground_one(1, 8, 4));
        let before = b.save_stamp();
        let mut blast = Blast { damage: 40, spread_256: 384, edge_1000: 1000, ..Blast::default() };
        blast.verses[6] = 500;
        b.detonate_power(0, 1, (7, 4), blast, Default::default());
        assert_eq!(before, b.save_stamp(), "a non-wood hit must leave scenery alone");
        blast.wood = true;
        b.detonate_power(0, 1, (7, 4), blast, Default::default());
        assert_ne!(before, b.save_stamp());
        let grid = b.terrain_grid().unwrap();
        assert_eq!(grid.object_at(8, 4).unwrap().hp, 20);
        assert_eq!(grid.generation(), generation);
        assert!(grid.get(8, 4).unwrap().object_blocks(false));
        assert!(!grid.get(8, 4).unwrap().object_blocks(true));
        b.detonate_power(0, 1, (8, 4), blast, Default::default());
        let grid = b.terrain_grid().unwrap();
        assert_eq!(grid.generation(), generation + 1);
        for x in [7, 8] {
            let cell = grid.get(x, 4).unwrap();
            assert!(!cell.terrain_object);
            assert_eq!(cell.occupy_bits, 0);
            assert!(grid.object_at(x, 4).is_none());
            assert_eq!(grid.object_at(x, 5).unwrap().hp, 40);
        }
        assert!(b.island_id(7, 4, false, 1).is_some());
        b.tick();
        assert_eq!(b.player_order_target(1), None);
        assert!(b.order_ground_one(1, 8, 4));
        b.tick();
        assert_eq!(b.player_order_target(1), Some(OrderTarget::AttackGround { x: 8, y: 4 }));
    }

    #[test]
    fn cell_splash_is_resolved_at_impact_not_by_a_lock_on_the_occupant() {
        let mut b = scene();
        let mut gun = Ballistics::default();
        gun.spread_256 = 256;
        gun.affects_allies = true;
        assert!(b.configure_ballistics(1, gun, Ballistics::default()));
        let spec = OrderSpec::immediate(OrderKind::ForceAttack, OrderFocus::Cell { x: 4, y: 2 });
        assert_eq!(b.issue_player_orders(&[1], spec), 1);
        b.tick();
        assert!(b.shots().iter().any(|s| s.from == 1 && s.to == 0));
        assert!(b.units[1].hp < 240);
        assert_eq!(
            b.player_order_target(1),
            Some(OrderTarget::AttackGround { x: 4, y: 2 })
        );
    }
}
