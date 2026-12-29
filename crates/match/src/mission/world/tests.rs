use super::*;
use rera21_sim::battle::{KIND_INFANTRY, KIND_TANK, SIDE_ENEMY, SIDE_PLAYER, Unit, default_hp};

fn sections(rows: &[(&str, &[(&str, &str)])]) -> Sections {
    let mut map = Sections::new();
    for (name, entries) in rows {
        map.insert(
            (*name).to_string(),
            entries
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        );
    }
    map
}

fn unit(id: u32, side: u8, kind: u8, x: i32, y: i32) -> Unit {
    Unit {
        id,
        side,
        x,
        y,
        hp: default_hp(kind),
        kind,
    }
}

fn battle(units: Vec<Unit>) -> Battle {
    Battle::new(20, 20, units, vec![false; 20 * 20])
}

fn by_id(ids: &[(&str, usize)]) -> HashMap<String, usize> {
    ids.iter().map(|(k, v)| (normalize(k), *v)).collect()
}

fn ev(kind: u32) -> TriggerEvent {
    TriggerEvent {
        kind,
        param: -1,
        type_name: None,
    }
}

fn ev_param(kind: u32, param: i64) -> TriggerEvent {
    TriggerEvent {
        kind,
        param,
        type_name: None,
    }
}

fn map_enter() -> (Sections, HashMap<String, usize>) {
    let secs = sections(&[
        (
            "Tags",
            &[("tagA", "2,EnterGate,trigA"), ("tagB", "1,AllGates,trigB")],
        ),
        (
            "Triggers",
            &[
                ("trigA", "Greece,<none>,EnterGate,0,1,1,1,0"),
                ("trigB", "Greece,trigB2,AllGates,0,1,1,1,0"),
                ("trigB2", "Greece,<none>,AllGatesAttached,0,1,1,1,0"),
                ("trigC", "Greece,<none>,Orphan,0,1,1,1,0"),
            ],
        ),
        (
            "CellTags",
            &[("5005", "tagA"), ("6006", "tagB"), ("7007", "tagB")],
        ),
    ]);
    let ids = by_id(&[("trigA", 0), ("trigB", 1), ("trigB2", 2), ("trigC", 3)]);
    (secs, ids)
}

#[test]
fn initial_stand_and_spawn_do_not_enter_cell_tags() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    world.configure(None, &BTreeMap::new());
    let owners = HashMap::new();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(0, 1, -1, None));
    world.clear();

    // Newborn at tagged cell: still no pulse.
    let b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(0, 1, -1, None));
}

#[test]
fn canopy_touches_down_on_its_own_cell_once_for_the_landing_house() {
    use rera21_sim::battle::MOBILITY_LAND;
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let owners = [(1, 0)].into_iter().collect();
    let mut b = battle(vec![]);
    b.set_campaign(true);
    world.observe(&b, |_| None, &owners);
    let mut reports = b.board_airlift(1);
    let foot = unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5);
    assert!(
        b.release_paratrooper(foot, MOBILITY_LAND, 0, 256, false, &mut reports)
            .is_some()
    );
    assert!(b.advance_paratrooper(1, 1));
    world.observe(&b, |_| Some(("E1", true)), &owners);
    assert!(!world.matches(0, 1, -1, None));
    world.clear();
    assert!(!b.advance_paratrooper(1, 0));
    assert!(!b.advance_paratrooper(1, 0));
    assert_eq!(
        b.campaign_events(),
        &[CampaignEvent::Touchdown { id: 1, x: 5, y: 5 }]
    );
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 1, -1, Some(0)));
    assert!(!world.matches(0, 1, -1, Some(1)));
    b.clear_campaign_events();
    world.clear();
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(0, 1, -1, None));
}

#[test]
fn elevated_cell_tag_observes_the_deck_instead_of_the_lane_below() {
    use rera21_sim::map::terrain::{BridgeDeck, Grid, LandKind};
    let (secs, ids) = map_enter();
    let owners = [(1, 0)].into_iter().collect();
    for deck in [false, true] {
        let mut world = WorldEvents::new(&secs, &ids);
        let start = battle(vec![unit(1, SIDE_PLAYER, KIND_TANK, 5, 4)]);
        world.observe(&start, |_| Some(("Tank", false)), &owners);
        let mut b = battle(vec![unit(1, SIDE_PLAYER, KIND_TANK, 5, 5)]);
        let mut grid = Grid::default();
        grid.resize(20, 20);
        assert!(grid.set_bridge(5, 5, BridgeDeck::High, 4, Some(LandKind::Road)));
        assert!(b.bind_terrain(grid));
        if deck {
            assert!(b.set_unit_on_bridge(1, true));
        }
        world.observe(&b, |_| Some(("Tank", false)), &owners);
        assert_eq!(world.matches(0, 1, -1, Some(0)), deck);
    }
}

#[test]
fn move_into_cell_tag_pulses_and_repeat_can_reenter() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 1, -1, None));
    assert!(world.matches(0, 1, -1, Some(0)));
    assert!(
        !world.matches(0, 1, -1, Some(1)),
        "wrong house must not match"
    );
    assert_eq!(world.repeat(0), Some(RepeatMode::Repeat));
    assert!(world.consume(0, &[ev(1)]));
    world.clear();

    // Leave and re-enter: Repeat allows another pulse.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 1, -1, None));
}

#[test]
fn campaign_profile_selects_extended_entry_for_the_same_overflight() {
    use rera21_profiles::classic;
    let (mut sections, _) = map_enter();
    sections.insert(
        "Triggers".into(),
        vec![("trigA".into(), "House,<none>,n,0,1,1,1,0".into())],
    );
    sections.insert("Events".into(), vec![("trigA".into(), "1,59,0,-1".into())]);
    sections.insert(
        "Actions".into(),
        vec![("trigA".into(), "1,46,0,0,0,0,0,0,A".into())],
    );
    for (profile, allowed) in [(classic::RA2, false), (classic::YURI, true)] {
        let mut m = Mission::new(&sections);
        m.bind_campaign_profile(&profile.module);
        for (tick, x) in [(0, 4), (1, 5)] {
            let b = battle(vec![unit(1, SIDE_PLAYER, KIND_TANK, x, 5)]);
            m.observe_world(&b, |_| Some(("Air", true)));
            m.advance(tick);
        }
        assert_eq!(m.input_locked(), allowed, "{}", profile.id);
    }
}

#[test]
fn airborne_overflight_counts_for_59_not_1() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let owners: HashMap<u32, usize> = [(9, 0)].into_iter().collect();
    let b = battle(vec![unit(9, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("ORCA", true)), &owners);
    world.clear();
    let b = battle(vec![unit(9, SIDE_PLAYER, KIND_INFANTRY, 5, 5)]);
    world.observe(&b, |_| Some(("ORCA", true)), &owners);
    assert!(!world.matches(0, 1, -1, None));
    assert!(world.matches(0, 59, -1, None));
}

#[test]
fn empty_tag_trigger_never_matches_world_events() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(3, 1, -1, None), "orphan trigger has no tag");
}

#[test]
fn tagged_ids_follow_inherited_tag_and_ignore_unrelated() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    // tagB binds trigB (1) and attaches to trigB2 (2); tagA binds trigA (0).
    tags.insert("11".into(), "tagB".into());
    tags.insert("7".into(), "tagB".into());
    tags.insert("3".into(), "tagA".into());
    tags.insert("99".into(), "other".into());
    world.configure(None, &tags);

    assert_eq!(world.tagged_ids(1), vec![7, 11]);
    assert_eq!(
        world.tagged_ids(2),
        vec![7, 11],
        "attached trigger inherits the same object tag"
    );
    assert_eq!(world.tagged_ids(0), vec![3]);
    assert!(
        world.tagged_ids(3).is_empty(),
        "orphan trigger has no inherited tag"
    );
    assert!(
        !world.tagged_ids(1).contains(&3),
        "tagA object must not hit tagB trigger"
    );
    assert!(
        !world.tagged_ids(1).contains(&99),
        "unrelated object tag must not hit"
    );
}

#[test]
fn attached_trigger_inherits_once_all_and_multi_cell_accumulates() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    assert_eq!(world.repeat(1), Some(RepeatMode::OnceAll));
    assert_eq!(world.repeat(2), Some(RepeatMode::OnceAll));
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 6, 6)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(1, 1, -1, None));
    assert!(
        world.matches(2, 1, -1, None),
        "attached inherits same tag pulses"
    );
    assert!(
        !world.consume(1, &[ev(1)]),
        "one of two cells still remaining"
    );
    assert!(!world.consume(2, &[ev(1)]));
    world.clear();

    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 7, 7)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(1, 1, -1, None));
    assert!(world.consume(1, &[ev(1)]));
    assert!(
        world.consume(2, &[ev(1)]),
        "attached OnceAll clears independently"
    );
}

#[test]
fn mind_control_and_its_end_take_the_object_from_its_house() {
    let secs = sections(&[
        ("Tags", &[("obj", "2,Taken,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Taken,0,1,1,1,0")]),
    ]);
    let mut world = WorldEvents::new(&secs, &by_id(&[("trig", 0)]));
    world.configure(None, &BTreeMap::from([("10".into(), "obj".into())]));
    let owners = HashMap::from([(10, 0)]);
    let mut b = battle(vec![unit(10, SIDE_PLAYER, KIND_TANK, 1, 1)]);
    b.set_campaign(true);
    world.observe(&b, |_| None, &owners); // opening population
    let taken = CampaignEvent::Controlled {
        target: 10,
        controller: 5,
        controller_house: None,
    };
    for (event, attack) in [
        (taken, true),
        (CampaignEvent::OwnerChanged { id: 10 }, false),
    ] {
        world.clear();
        b.clear_campaign_events();
        b.record_campaign_event(event);
        world.observe(&b, |_| None, &owners);
        assert!(world.matches(0, 48, 0, None));
        assert!(world.matches(0, 29, 0, None));
        assert!(!world.matches(0, 7, 0, None));
        assert_eq!(world.matches(0, 6, 0, None), attack);
    }
}

#[test]
fn state_polls_only_complete_once_all_with_one_attachment() {
    let map = sections(&[
        (
            "Tags",
            &[
                ("all", "1,All,watch"),
                ("single", "0,Single,any"),
                ("repeat", "2,Repeat,again"),
            ],
        ),
        (
            "Triggers",
            &[
                ("watch", "Owner,<none>,Watch,0,1,1,1,0"),
                ("any", "Owner,<none>,Any,0,1,1,1,0"),
                ("again", "Owner,<none>,Again,0,1,1,1,0"),
            ],
        ),
    ]);
    let ids = by_id(&[("watch", 0), ("any", 1), ("again", 2)]);
    for count in 0..=2 {
        let mut world = WorldEvents::new(&map, &ids);
        let attached = (1..=count).map(|i| (i.to_string(), "all".into())).collect();
        world.configure(None, &attached);
        assert_eq!(world.consume(0, &[ev(58)]), count == 1);
        assert_eq!(world.consume(0, &[ev(47)]), count == 1);
        assert_eq!(world.consume(0, &[ev(32), ev(32), ev(37)]), count == 1);
        assert!(world.consume(1, &[ev(58)]));
        assert!(world.consume(2, &[ev(58)]));
    }
}

#[test]
fn once_all_objects_accumulate_across_frames() {
    let secs = sections(&[
        ("Tags", &[("obj", "1,KillAll,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,KillAll,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("10".into(), "obj".into());
    tags.insert("11".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(10, 0), (11, 0)].into_iter().collect();
    let b = battle(vec![
        unit(10, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        unit(11, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    // OwnerChanged alone raises 29 (and 48), never 7.
    let mut b = battle(vec![
        unit(10, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
        unit(11, SIDE_ENEMY, KIND_INFANTRY, 2, 2),
    ]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::OwnerChanged { id: 10 });
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 29, 0, None));
    assert!(world.matches(0, 48, 0, None));
    assert!(!world.matches(0, 7, 0, None));
    assert!(!world.consume(0, &[ev(29)]));
    world.clear();

    // Consumed only satisfies 48.
    let mut b = battle(vec![unit(11, SIDE_ENEMY, KIND_INFANTRY, 2, 2)]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Consumed { id: 11 });
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(0, 29, 0, None));
    assert!(world.matches(0, 48, 0, None));
    assert!(world.consume(0, &[ev(48)]));
}

#[test]
fn never_lived_object_cannot_die() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Die,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Die,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("42".into(), "obj".into());
    world.configure(None, &tags);
    let owners = HashMap::new();
    // Seed with unrelated unit only.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    // Untagged / never-configured id 42: campaign event must not invent a pulse.
    let mut b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Destroyed {
        id: 99,
        attacker: 1,
    });
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(0, 29, 0, None));
    assert!(!world.matches(0, 7, 0, None));
}

#[test]
fn attachment_damage_raises_attack_only_on_the_damage_tick() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Hit,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Hit,0,1,1,1,0")]),
    ]);
    let mut world = WorldEvents::new(&secs, &by_id(&[("trig", 0)]));
    world.configure(None, &BTreeMap::from([("2".into(), "obj".into())]));
    let owners = HashMap::from([(1, 4), (2, 7)]);
    let mut b = battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            kind: KIND_TANK,
            x: 0,
            y: 0,
            hp: 100,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            kind: KIND_TANK,
            x: 1,
            y: 0,
            hp: 100,
        },
    ]);
    // Seed the mission observer before a hit can occur. Use a weapon with
    // a quiet interval, so first contact and periodic pulses are distinct.
    let period = 7;
    assert!(b.configure(
        1,
        rera21_sim::battle::UnitSpec {
            max_hp: 100,
            targets: rera21_sim::battle::TARGETS_GROUND,
            range_256: 384,
            damage: 10,
            rof: period,
            speed: 0,
            armor: 0,
            verses: [1000; 11],
            secondary: None,
        }
    ));
    world.observe(&b, |_| Some(("Tank", false)), &owners);
    assert!(!world.matches(0, 6, 0, None));
    world.clear();
    b.warhead_hit(
        0,
        1,
        10,
        0,
        Some(rera21_sim::battle::WarheadEffects {
            parasite: true,
            ..Default::default()
        }),
    );
    assert!(b.is_infested(2));
    for step in 0..=period * 2 {
        b.tick();
        world.observe(&b, |_| Some(("Tank", false)), &owners);
        assert!(b.hits().is_empty());
        let expected = step % period == 0;
        assert_eq!(b.settled_wounds().len(), usize::from(expected));
        assert_eq!(world.matches(0, 6, 0, None), expected);
        assert_eq!(world.matches(0, 44, 0, Some(4)), expected);
        assert!(!world.matches(0, 44, 0, Some(7)));
        world.clear();
    }
}

#[test]
fn attack_pulse_and_sourced_destroy_from_shots() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Hit,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Hit,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("2".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(1, 0), (2, 1)].into_iter().collect();

    let mut b = battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 1,
            y: 0,
            hp: 20,
            kind: KIND_INFANTRY,
        },
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    b.attack(&[1], 2);
    b.tick();
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 6, 0, None));
    assert!(world.matches(0, 44, 0, Some(0)));
    assert!(!world.matches(0, 44, 0, Some(1)), "wrong attacker house");
    // Target still alive after one shot in this fixture.
    assert!(!world.matches(0, 7, 0, None));
    assert!(!world.matches(0, 29, 0, None));
    world.clear();

    // Finish the kill; sourced Destroyed is recorded by the campaign writer.
    for _ in 0..40 {
        if b.units().iter().all(|u| u.id != 2) {
            break;
        }
        b.attack(&[1], 2);
        b.tick();
    }
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Destroyed { id: 2, attacker: 1 });
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 29, 0, None), "Destroyed raises 29");
    assert!(
        world.matches(0, 7, 0, None),
        "sourced Destroyed raises event 7"
    );
}

#[test]
fn building_exists_uses_occurrence_order_not_key_value() {
    let secs = sections(&[
        ("Tags", &[("t", "0,Build,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Build,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let rules = sections(&[(
        "BuildingTypes",
        &[
            ("0", "GAREFN"),
            ("5", "FACT"),
            ("1", "GAREFN"), // duplicate value ignored
            ("9", "PILL"),
        ],
    )]);
    world.configure(Some(&rules), &BTreeMap::new());
    // Indices: GAREFN=0, FACT=1, PILL=2 — not key numbers.
    let owners: HashMap<u32, usize> = [(10, 3)].into_iter().collect();
    let b = battle(vec![unit(10, SIDE_PLAYER, KIND_BASE, 2, 2)]);
    world.observe(
        &b,
        |id| {
            if id == 10 {
                Some(("FACT", false))
            } else {
                None
            }
        },
        &owners,
    );
    assert!(world.matches(0, 32, 1, Some(3)));
    assert!(!world.matches(0, 32, 0, Some(3)));
    assert!(world.matches(0, 57, 0, Some(3)));
    assert!(!world.matches(0, 32, 1, None), "unresolved house");
    assert!(!world.matches(0, 32, 99, Some(3)), "invalid building index");
    assert!(
        !world.matches(0, 57, 99, Some(3)),
        "invalid index is not absence"
    );
    assert!(!world.matches(0, 32, 5, Some(3)), "key 5 is not index 5");
}

#[test]
fn building_ordinals_index_ownerless_in_order_and_drop_on_death() {
    let secs = sections(&[
        ("Tags", &[("t", "0,Build,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Build,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let rules = sections(&[(
        "BuildingTypes",
        &[("0", "GAREFN"), ("1", "FACT"), ("2", "PILL")],
    )]);
    world.configure(Some(&rules), &BTreeMap::new());
    // No house owners: ordinals must still follow BuildingTypes occurrence order.
    let owners = HashMap::new();
    let b = battle(vec![
        unit(20, SIDE_ENEMY, KIND_BASE, 1, 1),
        unit(21, SIDE_ENEMY, KIND_BASE, 2, 2),
        unit(22, SIDE_PLAYER, KIND_BASE, 3, 3),
    ]);
    world.observe(
        &b,
        |id| match id {
            20 => Some(("FACT", false)),
            21 => Some(("PILL", false)),
            22 => Some(("GAREFN", false)),
            _ => None,
        },
        &owners,
    );
    assert_eq!(world.building_ordinals.get(&20), Some(&1));
    assert_eq!(world.building_ordinals.get(&21), Some(&2));
    assert_eq!(world.building_ordinals.get(&22), Some(&0));
    assert_eq!(world.building_ordinals.len(), 3);
    world.clear();
    assert_eq!(
        world.building_ordinals.len(),
        3,
        "clear drops pulses only; ordinals survive for same-frame tick_teams"
    );

    let b = battle(vec![unit(22, SIDE_PLAYER, KIND_BASE, 3, 3)]);
    world.observe(
        &b,
        |id| {
            if id == 22 {
                Some(("GAREFN", false))
            } else {
                None
            }
        },
        &owners,
    );
    assert_eq!(world.building_ordinals.get(&22), Some(&0));
    assert!(!world.building_ordinals.contains_key(&20));
    assert!(!world.building_ordinals.contains_key(&21));
    assert_eq!(world.building_ordinals.len(), 1);
}

#[test]
fn clear_drops_pulses_but_keeps_once_all_progress() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 6, 6)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(1, 1, -1, None));
    assert!(!world.consume(1, &[ev(1)]));
    world.clear();
    assert!(!world.matches(1, 1, -1, None), "pulses cleared");
    // Progress retained: one cell still required.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 7, 7)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.consume(1, &[ev(1)]));
}

#[test]
fn once_all_consume_only_debits_matching_house_pulses() {
    // Shared OnceAll tag, two cells. Sorted house keys: Greece=0, Soviets=1.
    let secs = sections(&[
        ("Houses", &[("0", "Greece"), ("1", "Soviets")]),
        ("Tags", &[("shared", "1,Shared,trigG")]),
        (
            "Triggers",
            &[
                ("trigG", "Greece,trigS,Shared,0,1,1,1,0"),
                ("trigS", "Soviets,<none>,SharedAtt,0,1,1,1,0"),
            ],
        ),
        ("CellTags", &[("5005", "shared"), ("6006", "shared")]),
    ]);
    let ids = by_id(&[("trigG", 0), ("trigS", 1)]);
    let mut world = WorldEvents::new(&secs, &ids);
    assert_eq!(world.repeat(0), Some(RepeatMode::OnceAll));
    assert_eq!(world.repeat(1), Some(RepeatMode::OnceAll));

    let owners: HashMap<u32, usize> = [(1, 0), (2, 1)].into_iter().collect();
    let b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 1),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    // Same frame: Greece enters 5,5; Soviets enters 6,6.
    let b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 6, 6),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 1, 0, Some(0)));
    assert!(world.matches(1, 1, 1, Some(1)));

    // House-0 consume must only clear cell 5005, leaving 6006.
    assert!(!world.consume(0, &[ev_param(1, 0)]));
    let left = world.once_all.get(&0).expect("once_all");
    assert!(left.contains(&TargetId::Cell(6006)));
    assert!(!left.contains(&TargetId::Cell(5005)));

    // House-1 consume on attached trigger only clears 6006 for its own set.
    assert!(!world.consume(1, &[ev_param(1, 1)]));
    let left1 = world.once_all.get(&1).expect("once_all");
    assert!(left1.contains(&TargetId::Cell(5005)));
    assert!(!left1.contains(&TargetId::Cell(6006)));
}

#[test]
fn tag_bind_follows_ini_order_on_conflict() {
    // Two Tags rows: first claims trigX with tagA; second overwrites with tagB.
    let secs = sections(&[
        (
            "Tags",
            &[("tagA", "0,First,trigX"), ("tagB", "2,Second,trigX")],
        ),
        ("Triggers", &[("trigX", "Greece,<none>,X,0,1,1,1,0")]),
        ("CellTags", &[("5005", "tagA"), ("6006", "tagB")]),
    ]);
    let ids = by_id(&[("trigX", 0)]);
    let world = WorldEvents::new(&secs, &ids);
    assert_eq!(world.repeat(0), Some(RepeatMode::Repeat));
    assert_eq!(world.bind(0).map(|b| b.tag.as_str()), Some("TAGB"));
}

#[test]
fn carried_passenger_stays_alive_for_object_removal() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Die,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Die,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("1".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(1, 0), (3, 0)].into_iter().collect();

    let mut b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(3, SIDE_PLAYER, KIND_TANK, 1, 2),
    ]);
    b.set_campaign(true);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    assert!(b.board(&[(1, 1)], 3, 4, 1));
    assert!(b.is_carried(1));
    assert!(b.units().iter().all(|u| u.id != 1));
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(
        !world.matches(0, 29, 0, None),
        "boarding must not count as object removal"
    );
    assert!(!world.matches(0, 7, 0, None));
    world.clear();

    // Absence without a campaign event is not a loss pulse.
    let b = battle(vec![]);
    world.observe(&b, |_| None, &owners);
    assert!(!world.matches(0, 29, 0, None));
    assert!(!world.matches(0, 7, 0, None));
    world.clear();

    // Real combat destroy of the passenger still raises 29 / 7.
    let mut b = battle(vec![]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Destroyed { id: 1, attacker: 3 });
    world.observe(&b, |_| None, &owners);
    assert!(world.matches(0, 29, 0, None));
    assert!(world.matches(0, 7, 0, None));
}

#[test]
fn carried_passenger_does_not_enter_cell_tags() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let owners: HashMap<u32, usize> = [(1, 0), (3, 0)].into_iter().collect();
    let mut b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(3, SIDE_PLAYER, KIND_TANK, 1, 0),
    ]);
    b.set_campaign(true);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    assert!(b.board(&[(1, 1)], 3, 4, 1));
    assert!(b.is_carried(1));
    // Move only the carrier onto a CellTag; passenger must not add a second pulse.
    b.move_to(&[3], 5, 5);
    for _ in 0..40 {
        let tank = b.units().iter().find(|u| u.id == 3).expect("carrier");
        if tank.x == 5 && tank.y == 5 {
            break;
        }
        b.tick();
    }
    let tank = b.units().iter().find(|u| u.id == 3).expect("carrier");
    assert_eq!((tank.x, tank.y), (5, 5));
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 1, -1, None));
    let pulses = world.enters.get("TAGA").expect("tagA enter");
    assert_eq!(
        pulses.len(),
        1,
        "only the carrier enters; passenger has no tile pulse"
    );
    world.clear();

    assert!(b.unload(3));
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(
        !world.matches(0, 1, -1, None),
        "unload restore is first sight, not an enter"
    );
}

/// Blue is the player. `seen` waits for event 4 of the tag, `house` for event 5 of Red.
fn scouting(tagged: &[u32]) -> Mission {
    let mut m = Mission::new(&sections(&[
        ("Basic", &[("Player", "Blue")]),
        ("Houses", &[("0", "Blue"), ("1", "Red")]),
        ("Blue", &[("Country", "Blue")]),
        ("Red", &[("Country", "Red")]),
        ("Tags", &[("obj", "2,Seen,seen"), ("map", "0,House,house")]),
        (
            "Triggers",
            &[
                ("seen", "Red,<none>,Seen,0,1,1,1,0"),
                ("house", "Red,<none>,House,0,1,1,1,0"),
            ],
        ),
        ("Events", &[("seen", "1,4,0,0"), ("house", "1,5,0,1")]),
        ("CellTags", &[("5005", "obj")]),
    ]));
    let tags = tagged.iter().map(|id| (id.to_string(), "obj".into()));
    m.configure_world(None, &tags.collect());
    m
}

fn found(m: &Mission) -> Vec<TargetId> {
    m.world.discovered.get("OBJ").cloned().unwrap_or_default()
}

/// Objects left of `edge` are visible.
fn left_of(b: &Battle, edge: i32) -> impl Fn(usize, bool) -> Glimpse + '_ {
    move |i, _| {
        if b.units()[i].x < edge {
            Glimpse::Reported
        } else {
            Glimpse::Hidden
        }
    }
}

fn step(m: &mut Mission, b: &Battle, edge: i32) {
    m.world.clear();
    m.observe_world(b, |_| None);
    m.discover(b, Survey::Step, left_of(b, edge));
}

#[test]
fn an_object_reports_once_and_the_opening_is_silent() {
    let mut m = scouting(&[1, 2]);
    let b = battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 2, 2),
        unit(2, SIDE_ENEMY, KIND_TANK, 3, 3),
        unit(3, SIDE_ENEMY, KIND_TANK, 5, 5),
    ]);
    m.register_owner(1, "Red");
    m.observe_world(&b, |_| None);
    assert!(!m.discover(&b, Survey::Opening, left_of(&b, 3)));
    assert!(!m.awaits_house());
    step(&mut m, &b, 3);
    assert!(found(&m).is_empty());
    assert!(m.discover(&b, Survey::Reveal, left_of(&b, 9)));
    assert!(
        found(&m) == [TargetId::Unit(2)],
        "the cell tag never reports"
    );
    for edge in [0, 9] {
        step(&mut m, &b, edge);
        assert!(found(&m).is_empty());
    }
}

#[test]
fn tagged_markers_report_discovery_without_tactical_objects() {
    let mut m = scouting(&[]);
    let marker = |x, owner: &str| crate::battle::MapMarker {
        owner: owner.to_owned(),
        origin: [x, 2],
        foundation: [1, 1],
        tag: "Obj".to_owned(),
    };
    m.register_markers(vec![
        marker(1, "Red"),
        marker(2, "Blue"),
        marker(3, "Red"),
        marker(4, "Red"),
        marker(5, "Red"),
    ]);
    let through = |edge| move |[x, _]: [i32; 2], _| x <= edge;
    m.discover_markers(Survey::Opening, through(1));
    assert!(!m.awaits_house());
    m.discover_markers(Survey::Placed, through(5));
    m.discover_markers(Survey::Step, through(2));
    assert!(found(&m).is_empty());
    m.discover_markers(Survey::Reveal, through(3));
    assert!(found(&m) == [TargetId::Marker(2)]);
    assert!(m.world.received(conditions::Notice::Discovery, "OBJ"));
    assert!(m.world.object_tags.is_empty());

    m.world.clear();
    m.discover_markers(Survey::BeforeFeed, through(4));
    m.discover_markers(Survey::Feed, through(5));
    assert!(found(&m).is_empty());
    m.discover_markers(Survey::Step, through(5));
    assert!(found(&m) == [TargetId::Marker(3)]);
    m.world.clear();
    m.discover_markers(Survey::Step, through(5));
    assert!(found(&m).is_empty());
}

#[test]
fn a_feed_makes_visible_objects_known_without_any_event() {
    let mut m = scouting(&[1, 2, 3]);
    let at = |x| {
        battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, 2, 2),
            unit(2, SIDE_ENEMY, KIND_TANK, x, 3),
            unit(3, SIDE_ENEMY, KIND_TANK, 15, 3),
        ])
    };
    for id in 1..=3 {
        m.register_owner(id, "Red");
    }
    step(&mut m, &at(4), 0);
    assert!(!m.discover(&at(4), Survey::Feed, left_of(&at(4), 9)));
    for x in [4, 5] {
        step(&mut m, &at(x), 9);
        assert!(found(&m).is_empty());
    }
    assert!(m.awaits_house());
    // The third tank stood outside the feed.
    step(&mut m, &at(5), 20);
    assert!(found(&m) == [TargetId::Unit(3)]);
    assert!(!m.awaits_house());
}

#[test]
fn a_survey_before_a_feed_reports_in_the_same_step() {
    let mut m = scouting(&[1, 2]);
    let at = |x| {
        battle(vec![
            unit(1, SIDE_ENEMY, KIND_TANK, x, 2),
            unit(2, SIDE_ENEMY, KIND_TANK, 15, 3),
        ])
    };
    step(&mut m, &at(6), 5);
    // The first tank drives into sight. Then the whole map opens.
    let b = at(4);
    m.discover(&b, Survey::BeforeFeed, left_of(&b, 5));
    m.discover(&b, Survey::Feed, left_of(&b, 20));
    for reports in [&[TargetId::Unit(1)][..], &[]] {
        step(&mut m, &b, 20);
        assert!(found(&m) == reports);
    }
}

#[test]
fn an_arrival_in_sight_shows_its_house_but_not_its_tag() {
    let mut m = scouting(&[1, 2, 3]);
    for id in 1..=3 {
        m.register_owner(id, "Red");
    }
    step(&mut m, &battle(vec![]), 9);
    // A trigger places one tank in the dark and one in sight.
    let b = battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 12, 2),
        unit(2, SIDE_ENEMY, KIND_TANK, 4, 3),
    ]);
    assert!(!m.discover(&b, Survey::Placed, left_of(&b, 9)));
    assert!(!m.awaits_house());
    // The map opens in the same step or in the next one.
    step(&mut m, &b, 20);
    assert!(found(&m) == [TargetId::Unit(1)]);
    // A tank that leaves a factory in sight.
    let b = battle(vec![unit(3, SIDE_ENEMY, KIND_TANK, 4, 4)]);
    step(&mut m, &b, 20);
    assert!(found(&m).is_empty());
}

#[test]
fn a_tank_that_enters_a_visible_cell_reports() {
    let mut m = scouting(&[1]);
    m.register_owner(1, "Red");
    let at = |x| battle(vec![unit(1, SIDE_ENEMY, KIND_TANK, x, 2)]);
    step(&mut m, &at(9), 0);
    let entering = |_: usize, entered: bool| {
        if entered {
            Glimpse::Reported
        } else {
            Glimpse::Hidden
        }
    };
    for (x, reports) in [(9, false), (8, true)] {
        m.world.clear();
        m.observe_world(&at(x), |_| None);
        assert_eq!(m.discover(&at(x), Survey::Step, entering), reports);
    }
}

#[test]
fn a_foreign_passenger_becomes_unknown_again() {
    let mut m = scouting(&[2]);
    m.register_owner(2, "Red");
    let mut b = battle(vec![
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
        unit(3, SIDE_PLAYER, KIND_TANK, 3, 3),
    ]);
    b.set_campaign(true);
    step(&mut m, &b, 0);
    step(&mut m, &b, 9);
    assert!(found(&m) == [TargetId::Unit(2)]);
    assert!(b.board(&[(2, 1)], 3, 4, 1));
    step(&mut m, &b, 9);
    assert!(b.unload(3));
    step(&mut m, &b, 0);
    step(&mut m, &b, 9);
    assert!(found(&m) == [TargetId::Unit(2)]);
}

#[test]
fn a_sourced_kill_reports_a_known_object() {
    let mut m = scouting(&[1, 2]);
    let mut b = battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 2, 2),
        unit(2, SIDE_ENEMY, KIND_TANK, 3, 3),
    ]);
    b.set_campaign(true);
    step(&mut m, &b, 0);
    step(&mut m, &b, 9);
    b.record_campaign_event(CampaignEvent::Destroyed { id: 1, attacker: 7 });
    b.record_campaign_event(CampaignEvent::Destroyed { id: 2, attacker: 0 });
    step(&mut m, &b, 9);
    assert!(found(&m) == [TargetId::Unit(1)]);
}

#[test]
fn discover_once_all_waits_for_every_object() {
    let secs = sections(&[
        ("Tags", &[("shared", "1,Disc,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Disc,0,1,1,1,0")]),
    ]);
    let mut world = WorldEvents::new(&secs, &by_id(&[("trig", 0)]));
    let tags = BTreeMap::from([("7".into(), "shared".into()), ("8".into(), "shared".into())]);
    world.configure(None, &tags);
    for (id, done) in [(7, false), (8, true)] {
        world.report(id);
        assert!(world.matches(0, 4, -1, None));
        assert_eq!(world.consume(0, &[ev(4)]), done);
        world.clear();
        assert!(!world.matches(0, 4, -1, None));
    }
}

#[test]
fn selected_requires_on_field_tagged_unit() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Sel,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Sel,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("1".into(), "obj".into());
    tags.insert("2".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(1, 0), (2, 0), (3, 0)].into_iter().collect();

    let mut b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
        unit(3, SIDE_PLAYER, KIND_TANK, 3, 3),
    ]);
    b.set_campaign(true);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.observe_selection(&[1]);
    assert!(world.matches(0, 33, -1, None));
    world.clear();

    // Board unit 2: still alive for survival, but not on-field → no select.
    assert!(b.board(&[(2, 1)], 3, 4, 1));
    assert!(b.is_carried(2));
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.observe_selection(&[2]);
    assert!(
        !world.matches(0, 33, -1, None),
        "passenger selection must not match"
    );
    // Selecting the on-field tagged unit still works.
    world.observe_selection(&[1]);
    assert!(world.matches(0, 33, -1, None));
    world.clear();
    assert!(!world.matches(0, 33, -1, None));
}

#[test]
fn selected_once_all_consume_debits_units() {
    let secs = sections(&[
        ("Tags", &[("obj", "1,SelAll,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,SelAll,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("10".into(), "obj".into());
    tags.insert("11".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(10, 0), (11, 0)].into_iter().collect();
    let b = battle(vec![
        unit(10, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(11, SIDE_PLAYER, KIND_INFANTRY, 2, 2),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.observe_selection(&[10]);
    assert!(world.matches(0, 33, -1, None));
    assert!(!world.consume(0, &[ev(33)]), "one unit still remaining");
    world.clear();

    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.observe_selection(&[11]);
    assert!(world.consume(0, &[ev(33)]));
}

#[test]
fn only_successful_placements_update_the_last_building() {
    let secs = sections(&[
        ("Tags", &[("t", "0,Build,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Build,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let rules = sections(&[(
        "BuildingTypes",
        &[
            ("0", "GAREFN"),
            ("5", "FACT"),
            ("1", "GAREFN"),
            ("9", "PILL"),
        ],
    )]);
    world.configure(Some(&rules), &BTreeMap::new());
    // Indices: GAREFN=0, FACT=1, PILL=2.
    let mut owners: HashMap<u32, usize> = [(10, 3)].into_iter().collect();
    let b = battle(vec![unit(10, SIDE_PLAYER, KIND_BASE, 2, 2)]);
    world.observe(
        &b,
        |id| {
            if id == 10 {
                Some(("FACT", false))
            } else {
                None
            }
        },
        &owners,
    );
    assert!(
        !world.matches(0, 19, 1, Some(3)),
        "starting building must not pulse"
    );
    world.clear();

    // New building id 11 of type PILL (index 2).
    owners.insert(11, 3);
    let b = battle(vec![
        unit(10, SIDE_PLAYER, KIND_BASE, 2, 2),
        unit(11, SIDE_PLAYER, KIND_BASE, 4, 4),
    ]);
    world.observe(
        &b,
        |id| match id {
            10 => Some(("FACT", false)),
            11 => Some(("PILL", false)),
            _ => None,
        },
        &owners,
    );
    assert!(
        !world.matches(0, 19, 2, Some(3)),
        "spawn is not a placement"
    );
    world.record_product(3, KIND_BASE, "pill");
    assert!(world.matches(0, 19, 2, Some(3)));
    assert!(
        !world.matches(0, 19, 1, Some(3)),
        "existing FACT is not new"
    );
    assert!(!world.matches(0, 19, 2, Some(0)), "wrong house");
    assert!(!world.matches(0, 19, 2, None), "unresolved house");
    assert!(!world.matches(0, 19, 99, Some(3)), "invalid index");
    world.clear();
    assert!(
        world.matches(0, 19, 2, Some(3)),
        "survives the observation pass"
    );
    world.record_product(3, KIND_BASE, "GAREFN");
    assert!(!world.matches(0, 19, 2, Some(3)));
    assert!(world.matches(0, 19, 0, Some(3)));
    assert!(!world.matches(0, 19, -1, Some(3)));
}

#[test]
fn neither_mcv_deployment_nor_owner_transfer_is_a_factory_build() {
    let secs = sections(&[
        ("Tags", &[("t", "0,Build,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Build,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let rules = sections(&[("BuildingTypes", &[("0", "FACT"), ("1", "PILL")])]);
    world.configure(Some(&rules), &BTreeMap::new());
    let mut owners: HashMap<u32, usize> = [(5, 1)].into_iter().collect();

    // Seed as mobile (non-base): not a building yet.
    let b = battle(vec![unit(5, SIDE_PLAYER, KIND_TANK, 1, 1)]);
    world.observe(&b, |_| Some(("MCV", false)), &owners);
    assert!(!world.matches(0, 19, 0, Some(1)));
    world.clear();

    // Same id becomes KIND_BASE FACT → first building appearance.
    let b = battle(vec![unit(5, SIDE_PLAYER, KIND_BASE, 1, 1)]);
    world.observe(
        &b,
        |id| {
            if id == 5 { Some(("FACT", false)) } else { None }
        },
        &owners,
    );
    assert!(!world.matches(0, 19, 0, Some(1)), "MCV unpacked");
    world.clear();

    // Owner transfer of the same building id must not pulse again.
    owners.insert(5, 2);
    let b = battle(vec![unit(5, SIDE_ENEMY, KIND_BASE, 1, 1)]);
    world.observe(
        &b,
        |id| {
            if id == 5 { Some(("FACT", false)) } else { None }
        },
        &owners,
    );
    assert!(
        !world.matches(0, 19, 0, Some(2)),
        "existing building transfer is not a build pulse"
    );
    assert!(!world.matches(0, 19, 0, Some(1)));
}

#[test]
fn has_tag_normalizes_inherited_binding() {
    let (secs, ids) = map_enter();
    let world = WorldEvents::new(&secs, &ids);
    assert!(world.has_tag(0, "tagA"));
    assert!(world.has_tag(0, "TAGA"));
    assert!(world.has_tag(0, " tagA "));
    assert!(!world.has_tag(0, "tagB"));
    assert!(world.has_tag(1, "tagB"));
    assert!(world.has_tag(2, "tagB"), "attached inherits tag");
    assert!(!world.has_tag(3, "tagA"), "orphan has no tag");
    assert!(!world.has_tag(99, "tagA"));
}

#[test]
fn cross_horizontal_and_vertical_without_landing_on_tag_cell() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    // CellTag 5005 → (5,5). Enter (8,5): same y ⇒ 25, not EnterTile(1).
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 8, 5)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 25, -1, None));
    assert!(world.matches(0, 25, -1, Some(0)));
    assert!(!world.matches(0, 25, -1, Some(1)), "wrong house");
    assert!(!world.matches(0, 1, -1, None), "not on tagged cell");
    assert!(!world.matches(0, 26, -1, None), "x differs from tag cell");
    world.clear();

    // Enter (5,8): same x ⇒ 26 only.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 8)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 26, -1, None));
    assert!(!world.matches(0, 25, -1, None));
    assert!(!world.matches(0, 1, -1, None));
    world.clear();
    assert!(!world.matches(0, 26, -1, None), "clear drops line pulses");
}

#[test]
fn cross_line_rejects_air_like_enter_tile() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("ORCA", true)), &owners);
    world.clear();
    // Land on tagged (5,5): EnterTile air rejected; overflown (59) ok; lines reject air.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5)]);
    world.observe(&b, |_| Some(("ORCA", true)), &owners);
    assert!(!world.matches(0, 1, -1, None));
    assert!(!world.matches(0, 25, -1, None));
    assert!(!world.matches(0, 26, -1, None));
    assert!(
        world.matches(0, 59, -1, None),
        "air still enters tagged cell path"
    );
}

#[test]
fn cross_horizontal_once_all_debits_only_entered_cells() {
    // OnceAll tagB: 6006=(6,6) and 7007=(7,7). Line match ≠ consume markers.
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    assert_eq!(world.repeat(1), Some(RepeatMode::OnceAll));
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    // Enter (0,6): same y as (6,6) ⇒ matches 25, but consumes neither marker.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 6)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(1, 25, -1, None));
    assert!(
        !world.consume(1, &[ev(25)]),
        "off-cell line cross must not consume markers"
    );
    let left = world.once_all.get(&1).expect("once_all");
    assert!(left.contains(&TargetId::Cell(6006)));
    assert!(left.contains(&TargetId::Cell(7007)));
    world.clear();

    // Actually enter (6,6): debits only that real cell.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 6, 6)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(1, 25, -1, None));
    assert!(!world.consume(1, &[ev(25)]));
    let left = world.once_all.get(&1).expect("once_all");
    assert!(!left.contains(&TargetId::Cell(6006)));
    assert!(left.contains(&TargetId::Cell(7007)));
    world.clear();

    // Second target on its own row.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 7, 7)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.consume(1, &[ev(25)]));
}

#[test]
fn once_all_same_row_line_match_without_consume_then_sequential_enters() {
    // Markers (6,6) and (7,6): enter (8,6) matches the row but consumes neither.
    let secs = sections(&[
        ("Tags", &[("row", "1,RowAll,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,RowAll,0,1,1,1,0")]),
        (
            "Events",
            &[("trig", "1,25,0,-1")], // Cross Horizontal
        ),
        // (6,6)=6006, (7,6)=6007 — cell key is y*1000+x (not x*1000+y).
        ("CellTags", &[("6006", "row"), ("6007", "row")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    assert_eq!(world.repeat(0), Some(RepeatMode::OnceAll));
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 8, 6)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 25, -1, None), "same y matches the line");
    assert!(!world.consume(0, &[ev(25)]));
    let left = world.once_all.get(&0).expect("once_all");
    assert!(left.contains(&TargetId::Cell(6006)));
    assert!(left.contains(&TargetId::Cell(6007)));
    world.clear();

    // Multi-target sequential: enter each marker cell in turn.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 6, 6)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.consume(0, &[ev(25)]), "second marker still open");
    world.clear();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 7, 6)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.consume(0, &[ev(25)]), "both real cells entered");
}

#[test]
fn once_all_same_col_vertical_debits_only_entered_cell() {
    // Markers (5,5) and (5,7): enter (5,8) matches x but consumes neither.
    let secs = sections(&[
        ("Tags", &[("col", "1,ColAll,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,ColAll,0,1,1,1,0")]),
        ("Events", &[("trig", "1,26,0,-1")]),
        ("CellTags", &[("5005", "col"), ("7005", "col")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 8)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 26, -1, None));
    assert!(!world.consume(0, &[ev(26)]));
    let left = world.once_all.get(&0).expect("once_all");
    assert!(left.contains(&TargetId::Cell(5005)));
    assert!(left.contains(&TargetId::Cell(7005)));
    world.clear();

    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.consume(0, &[ev(26)]));
    world.clear();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 7)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.consume(0, &[ev(26)]));
}

#[test]
fn once_all_debits_cells_and_dead_units_without_reopening() {
    let secs = sections(&[
        ("Tags", &[("mix", "1,Mix,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Mix,0,1,1,1,0")]),
        ("CellTags", &[("5005", "mix"), ("6006", "mix")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("10".into(), "mix".into());
    tags.insert("11".into(), "mix".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(10, 0), (11, 0)].into_iter().collect();
    let b = battle(vec![
        unit(10, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(11, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    // Drain cells via EnterTile, then remove both tagged units.
    let b = battle(vec![
        unit(10, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
        unit(11, SIDE_PLAYER, KIND_INFANTRY, 1, 0),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.consume(0, &[ev(1)]));
    world.clear();

    let b = battle(vec![
        unit(10, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
        unit(11, SIDE_PLAYER, KIND_INFANTRY, 6, 6),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.consume(0, &[ev(1)]));
    world.clear();

    let mut b = battle(vec![]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Destroyed {
        id: 10,
        attacker: 1,
    });
    b.record_campaign_event(CampaignEvent::Destroyed {
        id: 11,
        attacker: 1,
    });
    world.observe(&b, |_| None, &owners);
    assert!(world.consume(0, &[ev(29)]));
    assert!(world.once_all.get(&0).expect("once_all").is_empty());

    world.finish_tag(0, 10);
    assert!(!world.tag_expired(0, 10));
    assert!(world.tag_expired(0, 11));
}

#[test]
fn health_any_multi_band_from_script_damage_not_combat() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Hp,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Hp,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("1".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();

    let mut b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    b.set_campaign(true);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    // max=100: 100→20 crosses 100/50/25. Script damage is non-combat.
    b.scenario_damage(1, 1, 80);
    b.tick();
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 41, -1, None));
    assert!(world.matches(0, 42, -1, None));
    assert!(world.matches(0, 43, -1, None));
    assert!(!world.matches(0, 38, -1, None), "script is not combat");
    assert!(!world.matches(0, 39, -1, None));
    assert!(!world.matches(0, 40, -1, None));
    world.clear();
    assert!(!world.matches(0, 41, -1, None), "clear drops health pulses");
}

#[test]
fn health_combat_pulses_and_removal_is_not_injury() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Hp,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Hp,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("2".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(1, 0), (2, 1)].into_iter().collect();

    let mut b = battle(vec![
        Unit {
            id: 1,
            side: SIDE_PLAYER,
            x: 0,
            y: 0,
            hp: 40,
            kind: KIND_INFANTRY,
        },
        Unit {
            id: 2,
            side: SIDE_ENEMY,
            x: 1,
            y: 0,
            hp: default_hp(KIND_INFANTRY),
            kind: KIND_INFANTRY,
        },
    ]);
    b.set_campaign(true);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    b.attack(&[1], 2);
    b.tick();
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 38, -1, None), "first combat damage");
    assert!(world.matches(0, 41, -1, None), "Any includes Combat");
    world.clear();

    // Pure absence without a health event must not raise 38..=43;
    // Destroyed still raises 29 without inventing injury bands.
    let mut b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Destroyed { id: 2, attacker: 1 });
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 29, 0, None), "Destroyed still observed");
    assert!(!world.matches(0, 41, -1, None));
    assert!(!world.matches(0, 38, -1, None));
}

#[test]
fn health_lethal_keeps_id_and_once_all_consumes_unit() {
    let secs = sections(&[
        ("Tags", &[("obj", "1,HpAll,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,HpAll,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("1".into(), "obj".into());
    tags.insert("2".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(1, 0), (2, 0)].into_iter().collect();

    let mut b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_PLAYER, KIND_INFANTRY, 3, 1),
    ]);
    b.set_campaign(true);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    // Drop unit 1 to 20 HP (below Quarter) via script; id remains in the event.
    b.scenario_damage(1, 1, 80);
    b.tick();
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 43, -1, None));
    assert!(
        !world.consume(0, &[ev(43)]),
        "second tagged unit still open"
    );
    world.clear();

    b.scenario_damage(3, 1, 80);
    b.tick();
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.consume(0, &[ev(43)]));
}

#[test]
fn health_ignores_untagged_and_requires_real_campaign_events() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Hp,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Hp,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    world.configure(None, &BTreeMap::new());
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let mut b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1)]);
    b.set_campaign(true);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    b.scenario_damage(1, 1, 50);
    b.tick();
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(
        !world.matches(0, 41, -1, None),
        "untagged object must not pulse"
    );
    assert!(!world.matches(3, 41, -1, None), "orphan trigger");
}

#[test]
fn events_section_filters_line_tags_and_idle_maps_skip_moves() {
    // Only vertical 26 on tagA; tagB has CellTags but no line event → ignored.
    let secs = sections(&[
        (
            "Tags",
            &[("tagA", "0,Cross,trigA"), ("tagB", "0,Other,trigB")],
        ),
        (
            "Triggers",
            &[
                ("trigA", "Greece,<none>,Cross,0,1,1,1,0"),
                ("trigB", "Greece,<none>,Other,0,1,1,1,0"),
            ],
        ),
        ("Events", &[("trigA", "1,26,0,-1")]),
        (
            "CellTags",
            &[("5005", "tagA"), ("6006", "tagB"), ("7007", "tagB")],
        ),
    ]);
    let ids = by_id(&[("trigA", 0), ("trigB", 1)]);
    let mut world = WorldEvents::new(&secs, &ids);
    assert!(world.line_watch);
    assert!(world.line_cells_v.contains_key("TAGA"));
    assert!(!world.line_cells_h.contains_key("TAGA"));
    assert!(!world.line_cells_v.contains_key("TAGB"));
    assert!(!world.line_cells_h.contains_key("TAGB"));

    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    // Same y as tagB cells must not raise 25 (tagB not line-indexed).
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 6)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(1, 25, -1, None));
    assert!(!world.matches(0, 25, -1, None));
    world.clear();

    // Same x as tagA cell 5005=(5,5) raises 26 only.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 9)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 26, -1, None));
    assert!(!world.matches(0, 25, -1, None));
}

#[test]
fn no_line_events_means_no_line_watch() {
    let secs = sections(&[
        ("Tags", &[("tagA", "0,Enter,trigA")]),
        ("Triggers", &[("trigA", "Greece,<none>,Enter,0,1,1,1,0")]),
        ("Events", &[("trigA", "1,1,0,-1")]),
        ("CellTags", &[("5005", "tagA")]),
    ]);
    let ids = by_id(&[("trigA", 0)]);
    let world = WorldEvents::new(&secs, &ids);
    assert!(!world.line_watch);
    assert!(world.line_cells_h.is_empty());
    assert!(world.line_cells_v.is_empty());
}

#[test]
fn multi_unit_same_axis_and_multi_tag_cells() {
    let (secs, ids) = map_enter();
    let mut world = WorldEvents::new(&secs, &ids);
    let owners: HashMap<u32, usize> = [(1, 0), (2, 1)].into_iter().collect();
    let b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    // Two movers onto y=5 (tagA cell) and y=6 (tagB cell) in one observe.
    let b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 8, 5),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 3, 6),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 25, -1, Some(0)));
    assert!(!world.matches(0, 25, -1, Some(1)), "house filter");
    assert!(world.matches(1, 25, -1, Some(1)));
    assert!(!world.matches(1, 25, -1, Some(0)));
}

#[test]
fn production_history_follows_deliveries_not_lifecycle_or_ownership() {
    let secs = sections(&[
        ("Tags", &[("t", "0,Build,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Build,0,1,1,1,0")]),
        ("Events", &[("trig", "1,20,0,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let rules = sections(&[
        (
            "VehicleTypes",
            &[("0", "HTK"), ("7", "APC"), ("1", "HTK"), ("9", "MTNK")],
        ),
        (
            "InfantryTypes",
            &[("0", "E1"), ("3", "E2"), ("1", "ENGINEER")],
        ),
        (
            "AircraftTypes",
            &[("0", "ORCA"), ("5", "BEAG"), ("2", "ORCA")],
        ),
    ]);
    world.configure(Some(&rules), &BTreeMap::new());
    // Indices: HTK=0, APC=1, MTNK=2; E1=0, E2=1, ENGINEER=2; ORCA=0, BEAG=1.
    let mut owners: HashMap<u32, usize> = [(10, 3), (11, 3)].into_iter().collect();
    let mut b = battle(vec![
        unit(10, SIDE_PLAYER, KIND_TANK, 1, 1),
        unit(11, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
    ]);
    b.set_campaign(true);
    world.observe(
        &b,
        |id| match id {
            10 => Some(("HTK", false)),
            11 => Some(("E1", false)),
            _ => None,
        },
        &owners,
    );
    assert!(!world.matches(0, 20, 0, Some(3)), "seed vehicle");
    assert!(!world.matches(0, 21, 0, Some(3)), "seed infantry");
    world.clear();

    // Simultaneous new vehicle (APC idx 1) + infantry (E2 idx 1) + aircraft (BEAG idx 1).
    owners.insert(12, 3);
    owners.insert(13, 3);
    owners.insert(14, 3);
    let b = battle(vec![
        unit(10, SIDE_PLAYER, KIND_TANK, 1, 1),
        unit(11, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
        unit(12, SIDE_PLAYER, KIND_TANK, 3, 1),
        unit(13, SIDE_PLAYER, KIND_INFANTRY, 4, 1),
        unit(14, SIDE_PLAYER, KIND_TANK, 5, 1),
    ]);
    world.observe(
        &b,
        |id| match id {
            10 => Some(("HTK", false)),
            11 => Some(("E1", false)),
            12 => Some(("APC", false)),
            13 => Some(("E2", false)),
            14 => Some(("BEAG", true)),
            _ => None,
        },
        &owners,
    );
    for kind in 20..=22 {
        assert!(!world.matches(0, kind, 1, Some(3)), "reinforcement");
    }
    world.record_product(3, KIND_TANK, "APC");
    world.record_product(3, KIND_INFANTRY, "E2");
    world.record_product(3, KIND_TANK, "BEAG");
    world.clear();
    for kind in 20..=22 {
        assert!(world.matches(0, kind, 1, Some(3)));
        assert!(!world.matches(0, kind, 0, Some(3)));
        assert!(!world.matches(0, kind, 1, Some(0)));
        assert!(!world.matches(0, kind, 99, Some(3)));
    }
    world.record_product(3, KIND_TANK, "MTNK");
    assert!(!world.matches(0, 20, 1, Some(3)));
    assert!(world.matches(0, 20, 2, Some(3)));
    assert!(world.matches(0, 22, 1, Some(3)));

    // Owner transfer of existing vehicle id must not pulse.
    owners.insert(12, 7);
    let b = battle(vec![
        unit(10, SIDE_PLAYER, KIND_TANK, 1, 1),
        unit(11, SIDE_PLAYER, KIND_INFANTRY, 2, 1),
        unit(12, SIDE_ENEMY, KIND_TANK, 3, 1),
        unit(13, SIDE_PLAYER, KIND_INFANTRY, 4, 1),
        unit(14, SIDE_PLAYER, KIND_TANK, 5, 1),
    ]);
    world.observe(
        &b,
        |id| match id {
            10 => Some(("HTK", false)),
            11 => Some(("E1", false)),
            12 => Some(("APC", false)),
            13 => Some(("E2", false)),
            14 => Some(("BEAG", true)),
            _ => None,
        },
        &owners,
    );
    assert!(!world.matches(0, 20, 1, Some(7)), "transfer is not produce");
    assert!(!world.matches(0, 20, 1, Some(3)));
    world.clear();

    // Board then unload: cargo exit must not report new production.
    let mut b = battle(vec![
        unit(11, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(10, SIDE_PLAYER, KIND_TANK, 1, 2),
    ]);
    b.set_campaign(true);
    owners.clear();
    owners.insert(10, 3);
    owners.insert(11, 3);
    world.observe(
        &b,
        |id| match id {
            10 => Some(("HTK", false)),
            11 => Some(("E1", false)),
            _ => None,
        },
        &owners,
    );
    world.clear();
    assert!(b.board(&[(11, 1)], 10, 4, 1));
    world.observe(
        &b,
        |id| match id {
            10 => Some(("HTK", false)),
            11 => Some(("E1", false)),
            _ => None,
        },
        &owners,
    );
    assert!(!world.matches(0, 21, 0, Some(3)), "board is not produce");
    world.clear();
    assert!(b.unload(10));
    world.observe(
        &b,
        |id| match id {
            10 => Some(("HTK", false)),
            11 => Some(("E1", false)),
            _ => None,
        },
        &owners,
    );
    assert!(
        !world.matches(0, 21, 0, Some(3)),
        "unload restore must not pulse BuildInfantry"
    );
}

#[test]
fn comes_near_waypoint_real_enter_house_and_distance() {
    let secs = sections(&[
        ("Tags", &[("t", "0,Near,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Near,0,1,1,1,0")]),
        ("Events", &[("trig", "1,34,0,5")]),
        // Waypoint 5 → (8,7); sparse 26 kept unused.
        ("Waypoints", &[("5", "7008"), ("26", "20030")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    assert!(world.near_watch);
    let owners: HashMap<u32, usize> = [(1, 2), (2, 9)].into_iter().collect();
    let b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(0, 34, 5, Some(2)), "seed is not EnterTile");
    world.clear();

    // Birth onto (8,7): no prev_pos → must not fire.
    let b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 8, 7),
    ]);
    let mut owners = owners;
    owners.insert(3, 2);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(
        !world.matches(0, 34, 5, Some(2)),
        "birth near waypoint ignored"
    );
    world.clear();

    // Real move onto (8,7): dx=0,dy=0 → dist² 0 < 4.
    let b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 8, 7),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 1, 0),
        unit(3, SIDE_PLAYER, KIND_INFANTRY, 8, 7),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 34, 5, Some(2)));
    assert!(!world.matches(0, 34, 5, Some(9)), "wrong house");
    assert!(!world.matches(0, 34, 5, None), "unresolved house");
    assert!(!world.matches(0, 34, 99, Some(2)), "missing waypoint");
    world.clear();
    assert!(!world.matches(0, 34, 5, Some(2)), "clear drops tile enters");

    // Edge: (9,8) vs (8,7) → dx=1,dy=1 → dist² 2 < 4.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 9, 8)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 34, 5, Some(2)), "diagonal within range");
    world.clear();

    // Edge reject: (10,7) → dx=2 → dist² 4 not < 4.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 10, 7)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(0, 34, 5, Some(2)), "distance 2 excluded");
}

#[test]
fn no_near_events_means_no_near_watch() {
    let secs = sections(&[
        ("Tags", &[("t", "0,Enter,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Enter,0,1,1,1,0")]),
        ("Events", &[("trig", "1,1,0,-1")]),
        ("Waypoints", &[("0", "1001")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let world = WorldEvents::new(&secs, &ids);
    assert!(!world.near_watch);
    assert!(world.enter_watch, "event 1 keeps enter_watch");
}

#[test]
fn no_enter_events_means_no_enter_watch() {
    let secs = sections(&[
        ("Tags", &[("t", "0,Near,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Near,0,1,1,1,0")]),
        ("Events", &[("trig", "1,34,0,0")]),
        ("Waypoints", &[("0", "1001")]),
        ("CellTags", &[("5005", "t")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    assert!(!world.enter_watch);
    assert!(world.near_watch);
    let owners: HashMap<u32, usize> = [(1, 0)].into_iter().collect();
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 0, 0)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();
    // Real move onto a CellTag must not build enter pulses without event 1/59.
    let b = battle(vec![unit(1, SIDE_PLAYER, KIND_INFANTRY, 5, 5)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(
        world.enters.is_empty(),
        "no enter_watch → no cell enter pulses"
    );
    assert!(!world.matches(0, 1, -1, None));
}

#[test]
fn object_enter_and_cell_enter_same_tick_use_real_actor_house() {
    let secs = sections(&[
        (
            "Tags",
            &[("gate", "1,EnterGate,trig"), ("pad", "0,Pad,trigPad")],
        ),
        (
            "Triggers",
            &[
                ("trig", "Greece,<none>,EnterGate,0,1,1,1,0"),
                ("trigPad", "Greece,<none>,Pad,0,1,1,1,0"),
            ],
        ),
        ("CellTags", &[("5005", "pad")]),
        ("Houses", &[("0", "Greece"), ("1", "Soviets")]),
    ]);
    let ids = by_id(&[("trig", 0), ("trigPad", 1)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("20".into(), "gate".into());
    world.configure(None, &tags);
    assert_eq!(world.repeat(0), Some(RepeatMode::OnceAll));
    // Actor house slot 0; building owner slot must not substitute.
    let owners: HashMap<u32, usize> = [(9, 0), (20, 1)].into_iter().collect();
    let b = battle(vec![
        unit(9, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(20, SIDE_ENEMY, KIND_BASE, 4, 4),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    let mut b = battle(vec![
        unit(9, SIDE_PLAYER, KIND_INFANTRY, 5, 5),
        unit(20, SIDE_ENEMY, KIND_BASE, 4, 4),
    ]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Enter {
        target: 20,
        actor: 9,
    });
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(
        world.matches(0, 1, -1, Some(0)),
        "object enter uses actor house"
    );
    assert!(
        !world.matches(0, 1, -1, Some(1)),
        "building owner is not the entrant"
    );
    assert!(
        world.matches(1, 1, -1, Some(0)),
        "cell enter shares the mover house"
    );
    assert!(world.matches(0, 59, -1, Some(0)));
    // OnceAll debit for object enter targets the building unit id.
    assert!(world.consume(0, &[ev(1)]));
    assert!(world.once_all.get(&0).expect("once_all").is_empty());
}

#[test]
fn loss_events_sold_owner_consumed_deleted_and_unknown() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Loss,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Loss,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("5".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(5, 0)].into_iter().collect();
    let b = battle(vec![unit(5, SIDE_ENEMY, KIND_BASE, 1, 1)]);
    world.observe(&b, |_| Some(("FACT", false)), &owners);
    world.clear();

    // No campaign events → no 7 / 29 / 48, even if the roster shrinks.
    let b = battle(vec![]);
    world.observe(&b, |_| None, &owners);
    assert!(!world.matches(0, 7, 0, None));
    assert!(!world.matches(0, 29, 0, None));
    assert!(!world.matches(0, 48, 0, None));
    world.clear();

    let mut b = battle(vec![unit(5, SIDE_ENEMY, KIND_BASE, 1, 1)]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Sold { id: 5 });
    world.observe(&b, |_| Some(("FACT", false)), &owners);
    assert!(world.matches(0, 29, 0, None));
    assert!(world.matches(0, 48, 0, None));
    assert!(!world.matches(0, 7, 0, None));
    world.clear();

    // Unsourced Destroyed (attacker 0) raises 29/48, never event 7.
    let mut b = battle(vec![unit(5, SIDE_ENEMY, KIND_BASE, 1, 1)]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Destroyed { id: 5, attacker: 0 });
    world.observe(&b, |_| Some(("FACT", false)), &owners);
    assert!(world.matches(0, 29, 0, None));
    assert!(world.matches(0, 48, 0, None));
    assert!(
        !world.matches(0, 7, 0, None),
        "source-free removal is not 7"
    );
    world.clear();

    let mut b = battle(vec![unit(5, SIDE_ENEMY, KIND_BASE, 1, 1)]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Deleted { id: 5 });
    world.observe(&b, |_| Some(("FACT", false)), &owners);
    assert!(!world.matches(0, 29, 0, None), "Deleted is silent");
    assert!(!world.matches(0, 48, 0, None));
    world.clear();

    // Unknown / untagged id must not pulse the bound tag.
    let mut b = battle(vec![unit(5, SIDE_ENEMY, KIND_BASE, 1, 1)]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Destroyed {
        id: 77,
        attacker: 1,
    });
    b.record_campaign_event(CampaignEvent::Consumed { id: 77 });
    world.observe(&b, |_| Some(("FACT", false)), &owners);
    assert!(!world.matches(0, 7, 0, None));
    assert!(!world.matches(0, 29, 0, None));
    assert!(!world.matches(0, 48, 0, None));
    world.clear();

    // Fresh mission seed ignores pending events until after seed.
    let mut fresh = WorldEvents::new(&secs, &ids);
    fresh.configure(None, &tags);
    let mut b = battle(vec![unit(5, SIDE_ENEMY, KIND_BASE, 1, 1)]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Destroyed { id: 5, attacker: 1 });
    fresh.observe(&b, |_| Some(("FACT", false)), &owners);
    assert!(!fresh.matches(0, 7, 0, None), "seed frame drops pulses");
    assert!(!fresh.matches(0, 29, 0, None));
}

#[test]
fn same_tick_enter_then_loss_keeps_order_without_duplicate() {
    let secs = sections(&[
        ("Tags", &[("obj", "0,Cap,trig")]),
        ("Triggers", &[("trig", "Greece,<none>,Cap,0,1,1,1,0")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("8".into(), "obj".into());
    tags.insert("9".into(), "obj".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(8, 1), (9, 0)].into_iter().collect();
    let b = battle(vec![
        unit(8, SIDE_ENEMY, KIND_BASE, 2, 2),
        unit(9, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    let mut b = battle(vec![unit(8, SIDE_PLAYER, KIND_BASE, 2, 2)]);
    b.set_campaign(true);
    // Real capture chain: Enter → Consumed → OwnerChanged.
    b.record_campaign_event(CampaignEvent::Enter {
        target: 8,
        actor: 9,
    });
    b.record_campaign_event(CampaignEvent::Consumed { id: 9 });
    b.record_campaign_event(CampaignEvent::OwnerChanged { id: 8 });
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.matches(0, 1, -1, Some(0)));
    assert!(world.matches(0, 29, 0, None), "OwnerChanged satisfies 29");
    assert!(
        world.matches(0, 48, 0, None),
        "OwnerChanged + Consumed for 48"
    );
    assert!(!world.matches(0, 7, 0, None));
    let removed = world.losses.removed.get("OBJ").expect("removed");
    assert_eq!(removed, &vec![8]);
    let consumed = world.losses.consumed.get("OBJ").expect("consumed");
    assert_eq!(consumed, &vec![9]);
    assert!(WorldEvents::immediate_entry_events(&[ev(1)]));
    assert!(!WorldEvents::immediate_entry_events(&[ev(1), ev(29)]));
    world.clear();
    // Cleared buffer: re-observe with no events must not re-fire.
    let b = battle(vec![unit(8, SIDE_PLAYER, KIND_BASE, 2, 2)]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(!world.matches(0, 1, -1, None));
    assert!(!world.matches(0, 29, 0, None));
    assert!(!world.matches(0, 48, 0, None));
}

#[test]
fn bridge_collapse_matches_cell_tag_and_dedups_loss_ids() {
    let secs = sections(&[
        ("Tags", &[("br", "0,Bridge,trig"), ("obj", "0,Obj,trigObj")]),
        (
            "Triggers",
            &[
                ("trig", "Greece,<none>,Bridge,0,1,1,1,0"),
                ("trigObj", "Greece,<none>,Obj,0,1,1,1,0"),
            ],
        ),
        ("CellTags", &[("3002", "br")]), // (2,3)
        ("Houses", &[("0", "Greece")]),
    ]);
    let ids = by_id(&[("trig", 0), ("trigObj", 1)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("5".into(), "obj".into());
    world.configure(None, &tags);

    let owners: HashMap<u32, usize> = [(5, 0)].into_iter().collect();
    let b = battle(vec![unit(5, SIDE_ENEMY, KIND_BASE, 0, 0)]);
    world.observe(&b, |_| Some(("FACT", false)), &owners);
    // Seed bridge piece at CellTag (2,3).
    world.observe_bridges([(2, 3, 100)].into_iter());
    world.clear();

    // Collapse the tagged bridge cell (hp → 0 wreck still listed).
    world.observe_bridges([(2, 3, 0)].into_iter());
    assert!(
        world.matches(0, 31, 0, None),
        "Collapsed CellTag bridge raises 31"
    );
    assert!(!world.matches(1, 31, 0, None), "other tag must not match");
    assert_eq!(world.bridge.pulses(), &[3002]);

    // Duplicate Destroyed + OwnerChanged on same id → one removed entry.
    world.clear();
    let mut b = battle(vec![]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Destroyed { id: 5, attacker: 0 });
    b.record_campaign_event(CampaignEvent::OwnerChanged { id: 5 });
    world.observe(&b, |_| None, &owners);
    let removed = world.losses.removed.get("OBJ").expect("removed");
    assert_eq!(removed, &vec![5], "compound loss pulses dedup by id");
    assert!(
        !world.matches(1, 7, 0, None),
        "attacker 0 never raises event 7"
    );
    assert!(world.matches(1, 29, 0, None));
}

#[test]
fn delivered_entry_skips_same_trigger_once_all_debit() {
    let secs = sections(&[
        ("Tags", &[("gate", "1,Gate,trig")]), // OnceAll
        ("Triggers", &[("trig", "Greece,<none>,Gate,0,1,1,1,0")]),
        ("Houses", &[("0", "Greece")]),
    ]);
    let ids = by_id(&[("trig", 0)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("20".into(), "gate".into());
    world.configure(None, &tags);
    let owners: HashMap<u32, usize> = [(9, 0), (20, 0)].into_iter().collect();
    let b = battle(vec![
        unit(9, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(20, SIDE_ENEMY, KIND_BASE, 1, 1),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    let mut b = battle(vec![
        unit(9, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(20, SIDE_ENEMY, KIND_BASE, 1, 1),
    ]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Enter {
        target: 20,
        actor: 9,
    });
    world.observe(&b, |_| Some(("E1", false)), &owners);
    assert!(world.note_delivered_entry(0, 20));
    // Same trigger already delivered → OnceAll must not re-debit.
    assert!(
        !world.consume(0, &[ev(1)]),
        "already-delivered entry leaves OnceAll open"
    );
    assert!(
        world
            .once_all
            .get(&0)
            .expect("once_all")
            .contains(&TargetId::Unit(20))
    );
}

#[test]
fn delivered_entry_peer_compound_still_debits_enter() {
    // Two Tag rows share the normalized name so both triggers watch object 20.
    let secs = sections(&[
        (
            "Tags",
            &[("pad", "0,Immed,trigA"), ("pad", "1,Compound,trigB")],
        ),
        (
            "Triggers",
            &[
                ("trigA", "Greece,<none>,Immed,0,1,1,1,0"),
                ("trigB", "Greece,<none>,Compound,0,1,1,1,0"),
            ],
        ),
        ("Houses", &[("0", "Greece")]),
    ]);
    let ids = by_id(&[("trigA", 0), ("trigB", 1)]);
    let mut world = WorldEvents::new(&secs, &ids);
    let mut tags = BTreeMap::new();
    tags.insert("20".into(), "pad".into());
    world.configure(None, &tags);
    assert!(world.once_all.contains_key(&1), "trigB is OnceAll");
    let owners: HashMap<u32, usize> = [(9, 0), (20, 0)].into_iter().collect();
    let b = battle(vec![
        unit(9, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(20, SIDE_ENEMY, KIND_BASE, 1, 1),
    ]);
    world.observe(&b, |_| Some(("E1", false)), &owners);
    world.clear();

    let mut b = battle(vec![
        unit(9, SIDE_PLAYER, KIND_INFANTRY, 0, 0),
        unit(20, SIDE_ENEMY, KIND_BASE, 1, 1),
    ]);
    b.set_campaign(true);
    b.record_campaign_event(CampaignEvent::Enter {
        target: 20,
        actor: 9,
    });
    world.observe(&b, |_| Some(("E1", false)), &owners);
    // Immediate trigger 0 noted; compound peer 1 must still debit enter.
    assert!(world.note_delivered_entry(0, 20));
    assert!(
        world.consume(1, &[ev(1), ev(29)]),
        "peer compound OnceAll still consumes enter"
    );
    assert!(
        !world
            .once_all
            .get(&1)
            .expect("once_all B")
            .contains(&TargetId::Unit(20))
    );
}

#[test]
fn team_tag_control_uses_capture_house_after_orders_detach_and_does_not_damage() {
    let secs = sections(&[
        ("Basic", &[("Player", "Blue")]),
        ("Houses", &[("7", "Blue"), ("2", "Red")]),
        ("Blue", &[("Country", "Blue")]),
        ("Red", &[("Country", "Red")]),
        ("TeamTypes", &[("0", "escort")]),
        ("escort", &[("Tag", " obj "), ("Script", "wait")]),
        ("ScriptTypes", &[("0", "wait")]),
        ("wait", &[("0", "5,8")]),
        ("Tags", &[("Obj", "0,Watch,hurt")]),
        (
            "Triggers",
            &[
                ("hurt", "Red,taken,Hurt,0,1,1,1,0"),
                ("taken", "Red,<none>,Taken,0,1,1,1,0"),
            ],
        ),
        ("Events", &[("hurt", "1,41,0,0"), ("taken", "1,44,0,7")]),
        (
            "Actions",
            &[
                ("hurt", "1,2,0,7,0,0,0,0,A"),
                ("taken", "1,1,0,7,0,0,0,0,A"),
            ],
        ),
    ]);
    let mut m = Mission::new(&secs);
    let group = m.scripted.start_arrival("escort", SIDE_ENEMY);
    let mut b = battle(vec![
        unit(1, SIDE_PLAYER, KIND_INFANTRY, 1, 1),
        unit(2, SIDE_ENEMY, KIND_INFANTRY, 2, 1),
    ]);
    b.set_campaign(true);
    m.bind_arrival(group, 2);
    m.detach_orders(&[2]);
    let blue = m.house_slot("Blue").unwrap();
    let red = m.house_slot("Red").unwrap();
    m.register_owner(1, "Red");
    m.observe_world(&b, |_| Some(("Foot", false))); // opening population, before any attack
    for (tick, house) in [red, blue].into_iter().enumerate() {
        b.record_campaign_event(CampaignEvent::Controlled {
            target: 2,
            controller: 1,
            controller_house: Some(house),
        });
        m.observe_world(&b, |_| Some(("Foot", false)));
        m.advance(tick as u32);
        b.clear_campaign_events();
        assert_eq!(
            m.ending.map(|result| result.won),
            (house == blue).then_some(true)
        );
    }
    assert!(b.settled_wounds().is_empty());
    assert_eq!(m.triggers.iter().map(|t| t.execution_count).sum::<u32>(), 1);
}

#[test]
fn team_tag_once_all_keeps_instances_and_static_objects_independent() {
    let data = sections(&[
        ("TeamTypes", &[("0", "group")]),
        ("group", &[("Tag", "loss")]),
        ("Tags", &[("loss", "1,Loss,watch")]),
        ("Triggers", &[("watch", "Red,<none>,Watch,0,1,1,1,0")]),
        ("Events", &[("watch", "1,48,0,0")]),
    ]);
    let mut m = Mission::new(&data);
    m.world
        .configure(None, &BTreeMap::from([("4".into(), "loss".into())]));
    let first = m.scripted.start_arrival("group", SIDE_ENEMY);
    let second = m.scripted.start_arrival("group", SIDE_ENEMY);
    let mut b = battle(
        (1..=4)
            .map(|id| unit(id, SIDE_ENEMY, KIND_INFANTRY, id as i32, 1))
            .collect(),
    );
    b.set_campaign(true);
    m.bind_arrival(first, 1);
    m.bind_arrival(first, 2);
    m.bind_arrival(second, 3);
    m.observe_world(&b, |_| Some(("Foot", false))); // opening population, before any death
    assert_eq!(m.world.tagged_ids(0), vec![4]);
    assert_eq!(m.world.tagged_ids(1), vec![1, 2]);
    assert_eq!(m.world.tagged_ids(2), vec![3]);
    for (tick, (id, counts)) in [
        (1, [0, 0, 0]),
        (3, [0, 0, 1]),
        (2, [0, 1, 1]),
        (4, [1, 1, 1]),
    ]
    .into_iter()
    .enumerate()
    {
        b.record_campaign_event(CampaignEvent::Destroyed { id, attacker: 0 });
        m.observe_world(&b, |_| Some(("Foot", false)));
        m.advance(tick as u32);
        b.clear_campaign_events();
        assert_eq!(
            m.triggers
                .iter()
                .map(|t| t.execution_count)
                .collect::<Vec<_>>(),
            counts
        );
    }
}

/// The loss has no source, so only the event for a loss by an attacker does
/// not run. All others run in the step of the fall.
#[test]
fn a_fighter_that_falls_without_an_airfield_runs_the_triggers_of_its_tag() {
    use rera21_sim::battle::{FixedWingProfile, MOBILITY_FLY};
    let kinds = [7, 29, 48, 41];
    let ids = ["a", "b", "c", "d"];
    let tags = ids.map(|id| format!("0,Loss,{id}"));
    let events = kinds.map(|kind| format!("1,{kind},0,0"));
    let tags: Vec<_> = ids.into_iter().zip(tags.iter().map(|v| &**v)).collect();
    let events: Vec<_> = ids.into_iter().zip(events.iter().map(|v| &**v)).collect();
    let triggers = ids.map(|id| (id, "Red,<none>,Watch,0,1,1,1,0"));
    let mut m = Mission::new(&sections(&[
        ("Tags", &tags),
        ("Triggers", &triggers),
        ("Events", &events),
    ]));
    let bound = (1..).zip(ids);
    let bound = bound.map(|(id, tag): (u32, _)| (id.to_string(), tag.to_owned()));
    m.world.configure(None, &bound.collect());
    let mut b = battle(
        (1..=4)
            .map(|id| unit(id, SIDE_ENEMY, KIND_TANK, 2, id as i32))
            .collect(),
    );
    b.set_campaign(true);
    for id in 1..=4 {
        assert!(b.set_mobility(id, MOBILITY_FLY));
        assert!(b.configure_craft(id, 1, 1, true));
        assert!(b.configure_fixed_wing(
            id,
            FixedWingProfile {
                speed: 14,
                turn_step32: 135,
                flight_level: 1500,
                ammo: 1,
                initial_ammo: 1,
                reload_ticks: 6,
                attack_rate_ticks: 14,
                slowdown_distance: 500,
                attitude: Default::default(),
                landing: Default::default(),
            },
            None
        ));
        b.script_move(SIDE_ENEMY, &[id], 7, id as i32);
    }
    for tick in 0..400 {
        b.tick();
        m.observe_world(&b, |_| Some(("Plane", true)));
        m.advance(tick);
        b.clear_campaign_events();
        let runs: Vec<_> = m.triggers.iter().map(|t| t.execution_count).collect();
        let fallen = |id: u32| u32::from(b.units().iter().all(|u| u.id != id));
        assert_eq!(runs, [0, fallen(2), fallen(3), fallen(4)]);
    }
    assert!(b.units().is_empty());
}

#[test]
fn team_tag_transport_filter_checks_passengers_not_unit_category() {
    let data = sections(&[
        ("TeamTypes", &[("0", "column")]),
        ("column", &[("Tag", "loss"), ("OnTransOnly", "yes")]),
        ("Tags", &[("loss", "0,Loss,watch")]),
        ("Triggers", &[("watch", "Red,<none>,Watch,0,1,1,1,0")]),
        ("Events", &[("watch", "1,48,0,0")]),
    ]);
    let mut m = Mission::new(&data);
    let group = m.scripted.start_arrival("column", SIDE_ENEMY);
    let mut b = battle(vec![
        unit(1, SIDE_ENEMY, KIND_TANK, 1, 1),
        unit(2, SIDE_ENEMY, KIND_TANK, 2, 1),
    ]);
    b.set_campaign(true);
    assert!(b.configure_lift(1, 0, 1, 1));
    assert!(b.configure_lift(2, 2, 1, 1));
    m.bind_arrival(group, 1);
    m.bind_arrival(group, 2);
    m.bind_team_tags(&b);
    assert_eq!(m.world.tagged_ids(1), vec![2]);
}

#[test]
fn team_tag_reuses_dead_wave_slots_after_delivery_without_keeping_old_latches() {
    let data = sections(&[
        ("TeamTypes", &[("0", "wave")]),
        ("wave", &[("Tag", "loss")]),
        ("Tags", &[("loss", "1,Loss,watch")]),
        ("Triggers", &[("watch", "Red,<none>,Watch,0,1,1,1,0")]),
        ("Events", &[("watch", "1,48,0,0")]),
    ]);
    let mut m = Mission::new(&data);
    let mut b = battle(vec![]);
    b.set_campaign(true);
    m.observe_world(&b, |_| None);
    for id in 1..=256 {
        let group = m.scripted.start_arrival("wave", SIDE_ENEMY);
        m.bind_arrival(group, id);
        m.detach_orders(&[id]);
        b.record_campaign_event(CampaignEvent::Destroyed { id, attacker: 0 });
        m.observe_world(&b, |_| None);
        assert_eq!(m.world.tagged_ids(1), vec![id]);
        assert_eq!(m.triggers.len(), 2);
        assert_eq!(m.triggers[1].execution_count, 0);
        m.advance(id);
        assert_eq!(m.triggers[1].execution_count, 1);
        b.clear_campaign_events();
    }
    m.observe_world(&b, |_| None);
    assert_eq!(m.run_order, vec![0]);
    assert!(m.world.object_tags.is_empty());
}

#[test]
fn team_tag_follows_attached_links_through_a_global_listener_after_slot_reuse() {
    use crate::mission::WorldEffect::{Evict, Wake};

    // The table lists tail first. The chain is head -> middle -> tail.
    // Only the two object actions belong in a team copy.
    let data = sections(&[
        ("TeamTypes", &[("0", "wave")]),
        ("wave", &[("Tag", "visitors")]),
        ("Tags", &[("visitors", "2,Visitors,head")]),
        (
            "Triggers",
            &[
                ("tail", "Red,<none>,Tail,0,1,1,1,0"),
                ("middle", "Red,tail,Middle,0,1,1,1,0"),
                ("head", "Red,middle,Head,0,1,1,1,0"),
            ],
        ),
        (
            "Events",
            &[
                ("tail", "1,8,0,0"),
                ("middle", "1,8,0,0"),
                ("head", "1,8,0,0"),
            ],
        ),
        (
            "Actions",
            &[
                ("tail", "1,81,0,0,0,0,0,0,A"),
                ("middle", "1,56,0,47,0,0,0,0,A"),
                ("head", "1,111,0,0,0,0,0,0,A"),
            ],
        ),
    ]);
    let mut m = Mission::new(&data);
    m.world
        .configure(None, &BTreeMap::from([("90".into(), "visitors".into())]));
    let mut b = battle(vec![]);
    b.set_campaign(true);
    for (id, tail, head) in [(1, 3, 4), (2, 4, 3)] {
        let group = m.scripted.start_arrival("wave", SIDE_ENEMY);
        m.bind_arrival(group, id);
        m.bind_team_tags(&b);
        assert_eq!(m.triggers.len(), 5);
        assert_eq!(m.run_order, [0, tail, 1, 2, head]);
        assert_eq!(m.world.live_tags, [0, tail]);
        let first = m.world.bind(tail).unwrap();
        assert_eq!(
            (first.prototype, first.next, first.head),
            (Some(0), Some(head), head)
        );
        let last = m.world.bind(head).unwrap();
        assert_eq!(
            (last.prototype, last.next, last.head),
            (Some(2), None, head)
        );
        m.advance(id);
        assert_eq!(
            m.drain_effects(),
            [
                Wake(vec![90]),
                Evict(vec![90]),
                Wake(vec![id]),
                Evict(vec![id])
            ]
        );
        m.detach_orders(&[id]);
        b.record_campaign_event(CampaignEvent::Destroyed { id, attacker: 0 });
        m.note_team_losses(&b);
        m.recycle_team_tags();
        b.clear_campaign_events();
        assert_eq!(m.world.live_tags, [0]);
        assert_eq!(m.run_order, [0, 1, 2]);
    }
}

#[test]
fn team_tag_named_actions_affect_only_existing_instances_of_the_named_trigger() {
    let data = sections(&[
        ("TeamTypes", &[("0", "wave")]),
        ("wave", &[("Tag", "visitors")]),
        (
            "Tags",
            &[("visitors", "1,Visitors,watch"), ("clock", "0,Clock,timer")],
        ),
        (
            "Triggers",
            &[
                ("timer", "Blue,<none>,Clock,0,1,1,1,0"),
                ("watch", "Red,peer,Watch,1,1,1,1,0"),
                ("peer", "Red,<none>,Peer,0,1,1,1,0"),
            ],
        ),
        (
            "Events",
            &[
                ("timer", "1,13,0,10"),
                ("watch", "1,48,0,0"),
                ("peer", "1,6,0,0"),
            ],
        ),
    ]);
    let mut m = Mission::new(&data);
    let b = battle(vec![]);
    let add = |m: &mut Mission, id| {
        let group = m.scripted.start_arrival("wave", SIDE_ENEMY);
        m.bind_arrival(group, id);
        m.bind_team_tags(&b);
    };
    let act = |m: &mut Mission, name: &str, kind, tick| {
        let mut params = std::array::from_fn(|_| String::new());
        params[1] = name.into();
        m.run_action(
            0,
            &crate::mission::TriggerAction { kind, params },
            tick,
            &mut Vec::new(),
        );
    };
    add(&mut m, 1);
    assert!(m.triggers[3].disabled);
    act(&mut m, "Watch", 53, 4);
    assert_eq!(m.triggers[3].timer_origin, 4);
    add(&mut m, 2);
    assert!([1, 3].iter().all(|&i| !m.triggers[i].disabled));
    assert!(m.triggers[5].disabled);
    act(&mut m, "Watch", 54, 5);
    add(&mut m, 3);
    assert!([1, 3, 5, 7].iter().all(|&i| m.triggers[i].disabled));
    act(&mut m, "Watch", 53, 6);
    assert!(
        [1, 3, 5, 7]
            .iter()
            .all(|&i| !m.triggers[i].disabled && m.triggers[i].timer_origin == 6)
    );
    act(&mut m, "Watch", 12, 7);
    add(&mut m, 4);
    act(&mut m, "Watch", 53, 8);
    assert!(
        [1, 3, 5, 7]
            .iter()
            .all(|&i| m.triggers[i].destroyed && m.triggers[i].disabled)
    );
    assert!(!m.triggers[9].destroyed && !m.triggers[9].disabled);
    assert!(
        [0, 2, 4, 6, 8, 10]
            .iter()
            .all(|&i| !m.triggers[i].disabled && !m.triggers[i].destroyed)
    );
    act(&mut m, "Peer", 54, 9);
    add(&mut m, 5);
    assert!([2, 4, 6, 8, 10].iter().all(|&i| m.triggers[i].disabled));
    assert!(!m.triggers[12].disabled);
}

#[test]
fn repeating_losses_belong_to_active_listeners_and_outlive_the_sale_step() {
    let mut mission = Mission::new(&sections(&[
        ("Tags", &[("obj", "2,Plant,sold")]),
        (
            "Triggers",
            &[
                ("sold", "Greece,removed,Sale,0,1,1,1,0"),
                ("removed", "Greece,late,Loss,0,1,1,1,0"),
                ("late", "Greece,paused,Timer first,0,1,1,1,0"),
                ("paused", "Greece,killed,Initially off,1,1,1,1,0"),
                ("killed", "Greece,<none>,Attacker required,0,1,1,1,0"),
            ],
        ),
        (
            "Events",
            &[
                ("sold", "1,48,0,0"),
                ("removed", "1,29,0,0"),
                ("late", "2,13,0,1,48,0,0"),
                ("paused", "1,48,0,0"),
                ("killed", "1,7,0,0"),
            ],
        ),
    ]));
    mission.configure_world(None, &BTreeMap::from([("5".into(), "obj".into())]));
    mission.observe_world(&battle(vec![unit(5, SIDE_PLAYER, KIND_BASE, 1, 1)]), |_| {
        None
    });
    mission.advance(0);
    let mut after = battle(vec![]);
    after.set_campaign(true);
    after.record_campaign_event(CampaignEvent::Sold { id: 5 });
    mission.observe_world(&after, |_| None);
    mission.advance(4);
    let paused = mission.by_id["PAUSED"];
    mission.triggers[paused].disabled = false;
    mission.observe_world(&battle(vec![]), |_| None);
    for tick in [4, 5, 14, 15, 16, 29, 30] {
        mission.advance(tick);
    }
    let runs = |name: &str| mission.triggers[mission.by_id[name]].execution_count;
    assert_eq!(runs("SOLD"), 7);
    assert_eq!(runs("REMOVED"), 7);
    assert_eq!(runs("LATE"), 2);
    assert_eq!(runs("PAUSED"), 0);
    assert_eq!(runs("KILLED"), 0);
}

#[test]
fn once_all_losses_keep_their_targets_until_the_other_conditions_hold() {
    let mut mission = Mission::new(&sections(&[
        ("Tags", &[("obj", "1,Group,gone")]),
        ("Triggers", &[("gone", "Greece,<none>,Lost all,0,1,1,1,0")]),
        ("Events", &[("gone", "2,48,0,0,13,0,1")]),
    ]));
    mission.configure_world(
        None,
        &BTreeMap::from([("5".into(), "obj".into()), ("6".into(), "obj".into())]),
    );
    mission.observe_world(
        &battle(vec![
            unit(5, SIDE_PLAYER, KIND_TANK, 1, 1),
            unit(6, SIDE_PLAYER, KIND_TANK, 2, 2),
        ]),
        |_| None,
    );
    mission.advance(0);
    let mut after = battle(vec![unit(6, SIDE_PLAYER, KIND_TANK, 2, 2)]);
    after.set_campaign(true);
    after.record_campaign_event(CampaignEvent::Consumed { id: 5 });
    mission.observe_world(&after, |_| None);
    mission.advance(4);
    mission.advance(15);
    let idx = mission.by_id["GONE"];
    assert_eq!(mission.triggers[idx].execution_count, 0);
    assert_eq!(mission.world.once_all[&idx].len(), 1);
    let mut after = battle(vec![]);
    after.set_campaign(true);
    after.record_campaign_event(CampaignEvent::Destroyed {
        id: 6,
        attacker: 12,
    });
    mission.observe_world(&after, |_| None);
    mission.advance(16);
    mission.advance(17);
    assert_eq!(mission.triggers[idx].execution_count, 1);
}

#[test]
fn a_sourced_loss_survives_pause_and_rearms_its_timer() {
    let mut mission = Mission::new(&sections(&[
        ("Tags", &[("obj", "2,Vehicle,killed")]),
        (
            "Triggers",
            &[("killed", "Greece,<none>,Destroyed,0,1,1,1,0")],
        ),
        ("Events", &[("killed", "2,7,0,0,13,0,1")]),
    ]));
    mission.configure_world(None, &BTreeMap::from([("5".into(), "obj".into())]));
    mission.observe_world(&battle(vec![unit(5, SIDE_PLAYER, KIND_TANK, 1, 1)]), |_| {
        None
    });
    mission.advance(0);
    let mut after = battle(vec![]);
    after.set_campaign(true);
    after.record_campaign_event(CampaignEvent::Destroyed {
        id: 5,
        attacker: 12,
    });
    mission.observe_world(&after, |_| None);
    mission.advance(18);
    let killed = mission.by_id["KILLED"];
    assert_eq!(mission.triggers[killed].execution_count, 1);
    mission.triggers[killed].disabled = true;
    mission.advance(33);
    assert_eq!(mission.triggers[killed].execution_count, 1);
    mission.triggers[killed].disabled = false;
    mission.advance(34);
    mission.advance(48);
    assert_eq!(mission.triggers[killed].execution_count, 2);
    mission.advance(49);
    assert_eq!(mission.triggers[killed].execution_count, 3);
}

/// A repeating tag on tank 10 and on cell (5,5). `both` waits for the loss and
/// for `event`, `loss` waits for the loss alone. No trigger has a clock.
struct LateNotice {
    mission: Mission,
    battle: Battle,
    tick: u32,
}

impl LateNotice {
    fn after_a_change_of_owner(event: &str) -> Self {
        let both = format!("2,48,0,0,{event}");
        let mut mission = Mission::new(&sections(&[
            ("Houses", &[("0", "Blue"), ("1", "Red")]),
            ("Blue", &[("Country", "Blue")]),
            ("Red", &[("Country", "Red")]),
            ("Waypoints", &[("7", "9009")]),
            ("Tags", &[("obj", "2,Lost,both")]),
            (
                "Triggers",
                &[
                    ("both", "Red,loss,Both,0,1,1,1,0"),
                    ("loss", "Red,<none>,Loss,0,1,1,1,0"),
                ],
            ),
            ("Events", &[("both", both.as_str()), ("loss", "1,48,0,0")]),
            ("CellTags", &[("5005", "obj")]),
        ]));
        mission.configure_world(None, &BTreeMap::from([("10".into(), "obj".into())]));
        mission.register_owner(10, "Red");
        mission.register_owner(11, "Red");
        let mut battle = battle(vec![
            unit(10, SIDE_ENEMY, KIND_TANK, 2, 2),
            unit(11, SIDE_ENEMY, KIND_TANK, 14, 14),
        ]);
        battle.set_campaign(true);
        let mut late = Self {
            mission,
            battle,
            tick: 0,
        };
        assert_eq!(late.step(|_| {}), [0, 0]);
        late.battle
            .record_campaign_event(CampaignEvent::OwnerChanged { id: 10 });
        assert_eq!(late.step(|_| {}), [0, 1]);
        assert_eq!(late.step(|_| {}), [0, 1], "nothing has arrived");
        late
    }

    /// One mission step. Returns how often `both` and `loss` have run.
    fn step(&mut self, notice: impl FnOnce(&mut WorldEvents)) -> [u32; 2] {
        self.mission.observe_world(&self.battle, |_| None);
        self.battle.clear_campaign_events();
        notice(&mut self.mission.world);
        self.mission.advance(self.tick);
        self.tick += 1;
        ["BOTH", "LOSS"].map(|name| self.mission.triggers[self.mission.by_id[name]].execution_count)
    }

    fn drive(&mut self, id: u32, x: i32, y: i32) -> [u32; 2] {
        let mut units = self.battle.units().to_vec();
        let tank = units.iter_mut().find(|u| u.id == id).expect("tank");
        (tank.x, tank.y) = (x, y);
        self.battle = battle(units);
        self.battle.set_campaign(true);
        self.step(|_| {})
    }
}

#[test]
fn a_new_selection_finds_a_loss_that_the_tag_remembers() {
    let mut late = LateNotice::after_a_change_of_owner("33,0,0");
    let select = |world: &mut WorldEvents| {
        world.selected.insert("OBJ".into(), vec![10]);
    };
    assert_eq!(late.step(select), [1, 2]);
    assert_eq!(late.step(select), [1, 2], "the tank is still selected");
    assert_eq!(late.step(|_| {}), [1, 2]);
    assert_eq!(late.step(select), [2, 3]);
}

#[test]
fn an_arrival_of_the_tagged_object_finds_a_loss_that_the_tag_remembers() {
    let mut late = LateNotice::after_a_change_of_owner("34,0,7");
    // A tank without the tag tells the tag nothing.
    assert_eq!(late.drive(11, 9, 8), [0, 1]);
    // Every arrival reaches the tag. Only the second one is near the waypoint.
    assert_eq!(late.drive(10, 3, 3), [0, 2]);
    assert_eq!(late.drive(10, 9, 9), [1, 3]);
    assert_eq!(late.step(|_| {}), [1, 3]);
}

#[test]
fn a_collapsed_bridge_finds_a_loss_that_the_tag_remembers() {
    let mut late = LateNotice::after_a_change_of_owner("31,0,0");
    let piece = |world: &mut WorldEvents| world.observe_bridges([(5, 5, 100)].into_iter());
    assert_eq!(late.step(piece), [0, 1]);
    // The next step no longer finds the piece.
    assert_eq!(late.step(|_| {}), [1, 2]);
    assert_eq!(late.step(|_| {}), [1, 2]);
}

/// Raise one notice for the tag OBJ in the way the battle reports it. The
/// waypoint is 7 and the house is 1. Returns false for kinds without a source.
fn raise(world: &mut WorldEvents, notice: conditions::Notice) -> bool {
    use conditions::Notice;
    let tag = || "OBJ".to_string();
    let house = Some(1);
    match notice {
        Notice::Entry => {
            let pulse = EnterPulse {
                target: TargetId::Unit(10),
                airborne: false,
                house,
            };
            world.enters.insert(tag(), vec![pulse]);
        }
        Notice::Discovery => {
            world.discovered.insert(tag(), vec![TargetId::Unit(10)]);
        }
        Notice::Attack => {
            let pulse = AttackPulse {
                unit: 10,
                attacker_house: house,
            };
            world.attacks.insert(tag(), vec![pulse]);
        }
        Notice::Loss => {
            world.losses.removed.insert(tag(), vec![10]);
            world.losses.destroy_sourced.insert(tag(), vec![10]);
        }
        Notice::Crossing => {
            let pulse = MovePulse { cell: 5007, house };
            world.move_by_x.insert(5, vec![pulse]);
            world.move_by_y.insert(5, vec![pulse]);
        }
        Notice::Collapse => {
            world.observe_bridges([(5, 5, 100)].into_iter());
            world.observe_bridges([].into_iter());
        }
        Notice::Selection => {
            world.selected.insert(tag(), vec![10]);
        }
        Notice::Arrival => {
            world.next_pos.insert(10, (2, 2));
            world.prev_pos.insert(10, (3, 3));
            world.tile_enters.push(TileEnter { x: 3, y: 3, house });
        }
        Notice::Health => {
            for bands in [&mut world.health_any, &mut world.health_combat] {
                for band in bands {
                    band.insert(tag(), vec![10]);
                }
            }
        }
        Notice::Crate => world.crate_pickers.push(10),
        Notice::Unreported => return false,
    }
    true
}

#[test]
fn every_event_that_a_tag_can_match_also_reaches_the_tag() {
    use conditions::{EVENT_KINDS, notice};
    let world = || {
        let secs = sections(&[
            ("Waypoints", &[("7", "3003")]),
            ("Tags", &[("obj", "2,Any,trig")]),
            ("Triggers", &[("trig", "Red,<none>,Any,0,1,1,1,0")]),
            ("CellTags", &[("5005", "obj")]),
        ]);
        let mut world = WorldEvents::new(&secs, &by_id(&[("trig", 0)]));
        world.configure(None, &BTreeMap::from([("10".into(), "obj".into())]));
        world
    };
    let mut full = world();
    for kind in EVENT_KINDS {
        let Some(notice) = notice(kind) else { continue };
        let mut single = world();
        assert!(!single.reached("OBJ"));
        if raise(&mut single, notice) {
            assert!(single.matches(0, kind, 7, Some(1)), "{kind}");
            assert!(single.reached("OBJ"), "{kind}");
            raise(&mut full, notice);
        }
    }
    // With every notice raised, no other kind may match.
    for kind in EVENT_KINDS.filter(|&kind| full.matches(0, kind, 7, Some(1))) {
        assert!(notice(kind).is_some(), "{kind}");
    }
}
