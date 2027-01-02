use super::*;
use rera21_sim::battle::TICKS_PER_SECOND;

const BERTH: (i32, i32) = (5, 3);
const QUEUE: (i32, i32) = (6, 3);
const ORE: u32 = 25;
const GEM: u32 = 50;

struct Traffic {
    battle: Battle,
    harvest: Harvest,
    rules: Rules,
    meta: HashMap<u32, UnitMeta>,
}

impl Traffic {
    fn new(campaign: bool, truck: &str, parked: &str, side: u8, cell: (i32, i32)) -> Self {
        let rules = profile_rules("50");
        let meta = HashMap::from([
            meta_entry(1, truck),
            meta_entry(2, "GAREFN"),
            meta_entry(3, parked),
        ]);
        let unit = |id, side, kind, (x, y)| Unit {
            id,
            side,
            x,
            y,
            hp: 500,
            kind,
        };
        let mut battle = open_battle(vec![
            unit(1, SIDE_PLAYER, KIND_TANK, (8, 3)),
            unit(2, SIDE_PLAYER, KIND_BASE, (2, 2)),
            unit(3, side, KIND_TANK, cell),
            unit(4, SIDE_ENEMY, KIND_BASE, (11, 11)),
        ]);
        if campaign {
            battle.set_campaign(true);
            battle.configure_mission_houses(Some(0), []);
            for id in [1, 2, 3, 4] {
                battle.assign_mission_house(
                    id,
                    u32::from(id == 4 || (id == 3 && side == SIDE_ENEMY)),
                );
            }
        } else {
            assert!(battle.set_skirmish_teams(&[(SIDE_PLAYER, 0), (SIDE_ENEMY, 0)]));
        }
        assert!(battle.reserve_starting_factory(2, 4, 3));
        assert!(battle.set_refinery_access(2, true));
        // A parked combat vehicle has its normal map Guard mission. Suppress
        // fire so an enemy blocker can be observed without starting a fight.
        if parked == "MTNK" {
            battle.scenario_ground_guard(3, rules.general.guard_ground_ticks);
            assert!(battle.configure_guard(3, 0, true));
        }
        let mut harvest = Harvest::default();
        harvest.bind_player_miners(&mut battle, &rules, &meta, &[]);
        harvest
            .miners
            .get_mut(&1)
            .unwrap()
            .add_portion(ResourceKind::Ore, ORE);
        Self {
            battle,
            harvest,
            rules,
            meta,
        }
    }

    fn step(&mut self) {
        self.harvest.dispatch_harvest_routes(
            &mut self.battle,
            &self.rules,
            &self.meta,
            None,
            |_, _| false,
        );
        self.battle.tick();
        self.harvest
            .visit_missions(&mut self.battle, &self.rules, &self.meta);
        self.harvest.tick(&mut self.battle, &self.rules, &self.meta);
    }

    fn cell(&self, id: u32) -> (i32, i32) {
        let u = self.battle.units().iter().find(|u| u.id == id).unwrap();
        (u.x, u.y)
    }

    fn expect_wait(&mut self) {
        let start = self.battle.credits();
        for _ in 0..3 * TICKS_PER_SECOND {
            self.step();
            assert_eq!(self.cell(3), BERTH);
            assert_ne!(self.cell(1), BERTH);
            assert_eq!(self.battle.credits(), start);
        }
        assert_eq!(self.cell(1), QUEUE);
        assert_eq!(self.harvest.miners[&1].cargo, ORE);
    }

    fn expect_payment(&mut self, id: u32, amount: u32) {
        let start = self.battle.credits();
        let already_docked = self.cell(id) == BERTH;
        for _ in 0..20 * TICKS_PER_SECOND {
            self.step();
            if already_docked {
                assert_eq!(self.cell(id), BERTH, "a loaded worker must keep its berth");
            }
            if self.battle.credits() != start {
                assert_eq!(self.cell(id), BERTH);
                assert_eq!(self.battle.credits(), start + amount);
                return;
            }
        }
        panic!("worker {id} failed to unload");
    }
}

#[test]
fn ordinary_return_clears_guard_and_empty_worker_before_the_no_ore_revisit() {
    for campaign in [true, false] {
        for parked in ["MTNK", "HARV"] {
            let mut t = Traffic::new(campaign, "HARV", parked, SIDE_PLAYER, BERTH);
            for _ in 0..3 * TICKS_PER_SECOND {
                t.step();
                if t.cell(3) != BERTH {
                    break;
                }
            }
            assert_ne!(t.cell(3), BERTH, "{parked}, campaign={campaign}");
            t.expect_payment(1, ORE);
        }
    }
}

#[test]
fn recall_waits_for_a_free_berth_but_not_a_free_queue_cell() {
    for campaign in [true, false] {
        let mut t = Traffic::new(campaign, "CMIN", "HARV", SIDE_PLAYER, BERTH);
        t.expect_wait();
        t.expect_payment(1, ORE);
        let mut t = Traffic::new(campaign, "CMIN", "MTNK", SIDE_PLAYER, BERTH);
        t.battle.guard(&[3]);
        t.expect_wait();
        t.battle.move_to(&[3], 5, 8);
        t.expect_payment(1, ORE);
        let mut t = Traffic::new(campaign, "CMIN", "MTNK", SIDE_PLAYER, QUEUE);
        t.expect_payment(1, ORE);
        assert_eq!(t.cell(3), QUEUE);
    }
}

#[test]
fn ordinary_return_respects_existing_cargo_hostile_occupants_and_player_hold() {
    for campaign in [true, false] {
        let mut t = Traffic::new(campaign, "HARV", "HARV", SIDE_PLAYER, BERTH);
        t.harvest
            .miners
            .get_mut(&3)
            .unwrap()
            .add_portion(ResourceKind::Gem, GEM);
        t.expect_payment(3, GEM);
        assert_eq!(t.harvest.miners[&1].cargo, ORE);
        t.expect_payment(1, ORE);

        let mut enemy = Traffic::new(campaign, "HARV", "MTNK", SIDE_ENEMY, BERTH);
        enemy.expect_wait();

        let mut held = Traffic::new(campaign, "HARV", "MTNK", SIDE_PLAYER, BERTH);
        held.battle.guard(&[3]);
        assert!(held.battle.worker_order_active(3));
        held.expect_wait();
        assert!(held.battle.worker_order_active(3));
    }
}

#[test]
fn blocked_recall_only_asks_a_guard_to_scatter_on_the_next_ground_step() {
    let mut t = Traffic::new(true, "CMIN", "MTNK", SIDE_PLAYER, BERTH);
    assert!(t.battle.configure_motion(3, 65));
    assert!(
        t.battle
            .configure_locomotor(3, rera21_sim::battle::LocomotorKind::Drive)
    );
    t.step();
    assert_eq!(t.cell(3), BERTH);
    assert!(!t.battle.worker_order_active(3));
    t.expect_payment(1, ORE);
    assert_ne!(t.cell(3), BERTH);
}
