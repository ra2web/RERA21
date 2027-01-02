use super::*;
#[cfg(not(target_arch = "wasm32"))]
use crate::audio::{Settings, mix, output};
use rera21_match::battle::debris::BuildingBurst;
#[cfg(not(target_arch = "wasm32"))]
use std::{fs, path::PathBuf, sync::atomic::AtomicUsize};

fn actor(id: u32, name: &str) -> UnitDto {
    UnitDto {
        id,
        side: 0,
        kind: 1,
        x: 3,
        y: 3,
        hp: 100,
        type_id: Some(name.into()),
        max_hp: Some(100),
        sight: None,
        sortie: false,
        stride: 0,
        stride_age: 0,
        air_height: 0,
        shared_control: false,
        flash_until: 0,
    }
}

fn hit(u: &UnitDto, previous: i32, tick: u32) -> DamageCue {
    DamageCue {
        tick,
        target: u.id,
        x: u.x,
        y: u.y,
        previous,
        current: u.hp,
        strength: u.max_hp.unwrap(),
        side: u.side,
        kind: u.kind,
        sourced: true,
        single_cell: false,
    }
}

#[test]
fn tech_capture_uses_the_profile_voice_for_each_side() {
    let mut catalog = Catalog::default();
    let generic = [Some(1), Some(2), None];
    let specific = [Some(3), Some(4), Some(5)];
    catalog
        .eva
        .insert("eva_techbuildingcaptured".into(), generic);
    catalog.eva.insert("eva_custom".into(), specific);
    let rules = Ini::parse(
        b"[Tower]\nNeedsEngineer=yes\n[Well]\nNeedsEngineer=yes\nCaptureEvaEvent=EVA_Custom\n",
    )
    .unwrap();
    for classic in [true, false] {
        let mut cues = Cues {
            classic_tech_capture: classic,
            ..Default::default()
        };
        cues.bind(&catalog, &rules);
        assert_eq!(
            cues.units["well"].capture_eva,
            Some(if classic { generic } else { specific })
        );
        assert_eq!(cues.units["tower"].capture_eva, classic.then_some(generic));
    }
}

fn table() -> Cues {
    let mut catalog = Catalog::default();
    for (id, name) in ["gun", "upgraded", "hurt", "engine", "injured", "metal"]
        .into_iter()
        .enumerate()
    {
        catalog.names.insert(name.into(), id);
    }
    let rules = Ini::parse(
        b"[AudioVisual]
BuildingDamageSound=Hurt
BuildingSlam=Metal
ChuteSound=Engine
DiskLaserChargeUp=Upgraded
ConditionRed=20%
[Basic]
Report=Gun
[Elite]
Report=Upgraded
[Vehicle]
Primary=Basic
ElitePrimary=Elite
Secondary=Basic
MoveSound=Engine
tUrretRotateSound=Metal
MindClearedSound=Hurt
WorkingSound=Engine
NotWorkingSound=Hurt
VoiceFeedback=Injured
Explosion=Silent,Blast
[Drone]
PoweredUnit=yes
VoiceSelect=Gun
VoiceSelectDeactivated=Metal
ActivateSound=Engine
DeactivateSound=Hurt
AuxSound1=Upgraded
AuxSound2=Injured
[GunnerUnit]
Gunner=yes
WeaponCount=3
Weapon1=Basic
Weapon2=SilentWeapon
Weapon3=Elite
EliteWeapon3=Basic
[Mixed]
Report=Gun,Missing,Upgraded
[MixedGun]
Primary=Mixed
Gunner=yes
WeaponCount=1
Weapon1=Mixed
[Occupant]
Occupier=yes
Primary=Basic
OccupyWeapon=Mixed
EliteOccupyWeapon=SilentWeapon
[Other]
Weapon1=Basic
EliteWeapon1=SilentWeapon
DamageSound=Metal
",
    )
    .unwrap();
    let mut cues = Cues::default();
    cues.art.insert("blast".into(), 7);
    cues.bind(&catalog, &rules);
    cues
}

#[test]
fn binding_keeps_silent_slots_and_explicit_elite_weapons() {
    let cues = table();
    let a = cues.actor(&actor(1, "Vehicle"));
    let b = cues.actor(&actor(2, "VEHICLE"));
    assert!(Arc::ptr_eq(&a.sounds, &b.sounds));
    assert_eq!((a.turret_rotate, b.mind_cleared), (Some(5), Some(2)));
    for slot in [0, 1] {
        assert_eq!(a.report(slot, false, None, 0), Some(0));
        assert_eq!(a.report(slot, true, None, 0), Some(usize::from(slot == 0)));
    }
    assert_eq!(cues.units["other"].report(0, false, None, 0), Some(0));
    assert_eq!(cues.units["other"].report(0, true, None, 0), None);
    let gunner = &cues.units["gunnerunit"];
    assert_eq!(gunner.report(0, false, Some(0), 0), Some(0));
    assert_eq!(gunner.report(0, false, Some(1), 0), None);
    assert_eq!(gunner.report(0, false, Some(2), 0), Some(1));
    assert_eq!(gunner.report(0, true, Some(2), 0), Some(0));
    assert_eq!(gunner.report(0, true, Some(3), 0), None);
    assert_eq!(&*cues.explosions["vehicle"], &[None, Some(7)]);
}

#[test]
fn occupied_reports_use_the_firing_crew_and_preserve_silent_slots() {
    let cues = table();
    assert_eq!(cues.general["buildingslam"], 5);
    assert_eq!(cues.general["chutesound"], 3);
    assert_eq!(cues.general["disklaserchargeup"], 1);
    let crew = &cues.units["occupant"];
    assert_eq!(crew.occupied_report(false, 2), Some(1));
    assert_eq!(crew.occupied_report(false, 1), None);
    assert_eq!(crew.occupied_report(true, 0), None);
    assert_eq!(crew.report(0, false, None, 1), Some(0));
}

#[test]
fn report_variant_belongs_to_the_shooter_and_keeps_silent_slots() {
    let cues = table();
    let gun = &cues.units["mixedgun"];
    for variant in [0u16, 1, 2, 3, 4, 5, 65535] {
        let expected = [Some(0), None, Some(1)][usize::from(variant) % 3];
        for mode in [None, Some(0)] {
            assert_eq!(gun.report(0, false, mode, variant), expected);
            assert_eq!(gun.report(0, true, mode, variant), expected);
        }
    }
}

#[test]
fn state_edges_skip_first_sighting_and_repeated_snapshots() {
    let mut drone = table().actor(&actor(3, "drone"));
    assert!(drone.powered_unit);
    assert_eq!(drone.power_edge(true), None);
    assert_eq!(drone.selection(), Some(5));
    assert_eq!(drone.power_edge(false), Some(false));
    assert_eq!(drone.selection(), Some(0));
    assert_eq!(drone.power_edge(false), None);
    assert_eq!(drone.power_edge(true), Some(true));
    assert_eq!(drone.activate, Some(3));
    assert_eq!(drone.deactivate, Some(2));
    assert_eq!(drone.flight_edge(true), None);
    assert_eq!(drone.flight_edge(false), Some(4));
    assert_eq!(drone.flight_edge(false), None);
    assert_eq!(drone.flight_edge(true), Some(1));
    assert_eq!(drone.flight_edge(true), None);
}

#[test]
fn movement_keeps_its_handle_across_a_short_gap_then_releases_once() {
    let mut a = table().actor(&actor(1, "Vehicle"));
    assert_eq!(a.motion_edge(true, 1), Some(Activity::Start(3)));
    for tick in 1..=4 {
        assert_eq!(a.motion_edge(false, tick), None);
    }
    assert_eq!(a.motion_edge(true, 5), None);
    assert_eq!(a.motion_edge(false, 9), Some(Activity::Stop));
    assert_eq!(a.motion_edge(false, 10), None);
    assert_eq!(a.motion_edge(true, 11), Some(Activity::Start(3)));
}

#[test]
fn working_changes_once_and_a_missing_off_cue_releases_the_loop() {
    let mut a = table().actor(&actor(1, "Vehicle"));
    assert_eq!(a.working_edge(false), None);
    assert_eq!(a.working_edge(true), Some(Activity::Start(3)));
    assert_eq!(a.working_edge(true), None);
    assert_eq!(a.working_edge(false), Some(Activity::Start(2)));
    let mut silent = table().actor(&actor(2, "Other"));
    silent.operational = true;
    assert_eq!(silent.working_edge(false), Some(Activity::Stop));
    assert_eq!(silent.working_edge(false), None);
}

#[test]
fn damage_crossings_respect_the_type_and_the_rules_threshold() {
    let mut cues = table();
    let mut u = actor(1, "Building");
    u.kind = 2;
    cues.actors.insert(1, cues.actor(&u));
    for (old, new, expected) in [
        (100, 51, None),
        (51, 50, None),
        (50, 49, Some(2)),
        (49, 21, None),
        (21, 20, None),
        (20, 19, None),
        (21, 19, Some(2)),
        (100, 10, Some(2)),
        (100, 0, None),
        (20, 51, None),
    ] {
        u.hp = new;
        assert_eq!(cues.damage_cues(hit(&u, old, 1)), [None, expected]);
    }
    u.type_id = Some("Other".into());
    cues.actors.insert(1, cues.actor(&u));
    u.hp = 90;
    assert_eq!(cues.damage_cues(hit(&u, 100, 1)), [Some(5); 2]);
    u.hp = 40;
    assert_eq!(cues.damage_cues(hit(&u, 100, 1)), [None; 2]);
    let mut u = actor(2, "Vehicle");
    cues.actors.insert(2, cues.actor(&u));
    u.hp = 40;
    let tick = (0..1000)
        .find(|&t| cues.damage_cues(hit(&u, 100, t))[0] == Some(4))
        .unwrap();
    assert_eq!(cues.damage_cues(hit(&u, 100, tick)), [Some(4), None]);
    u.side = 1;
    assert_eq!(cues.damage_cues(hit(&u, 100, tick)), [None; 2]);
    u.side = 0;
    u.hp = 10;
    assert_eq!(cues.damage_cues(hit(&u, 100, tick)), [None; 2]);
}

#[test]
fn sounds_fade_along_the_farther_axis_past_the_view() {
    let view = Listener::default();
    assert_eq!(view.outside_view(556, -464), 0.);
    assert_eq!(view.outside_view(-856, 0), 5.);
    assert_eq!(view.outside_view(0, 614), 5.);
    // The nearer axis adds nothing.
    assert_eq!(view.outside_view(856, 614), 5.);
    assert_eq!(view.outside_view(856, -764), 10.);
}

#[test]
fn unit_and_animation_share_pan_and_falloff_at_each_zoom() {
    let cam = (900, 750);
    for (width, height) in [(1112, 928), (2400, 1856), (278, 232)] {
        let view = Listener { width, height };
        let world = (cam.0 + width / 2, cam.1 - 16 + height / 2);
        let (dx, dy) = Listener::world_offset(world, cam);
        assert_eq!(view.raster_offset((width, height)), (dx, dy));
        assert_eq!(view.pan(dx), 50);
        assert_eq!(view.outside_view(dx, dy), 0.);
        assert_eq!(view.outside_view(dx + 60, dy), 1.);
        assert_eq!(view.outside_view(dx, dy + 30), 1.);
    }
    assert_eq!(
        Listener {
            width: 2400,
            height: 1856
        }
        .pan(60),
        2
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "requires standard Yuri audio archives in RERA21_ASSETS"]
fn mounted_promotion_bursts_and_transfers_reach_the_silent_mixer() {
    let root = PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
    let lib = Library::open(&[root], "yuri").unwrap();
    let dir = std::env::temp_dir().join(format!("rera21-events-mix-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let settings = Settings::default();
    let (catalog, bank) = Catalog::load(&lib, "yuri");
    let current = Arc::new(AtomicUsize::new(usize::MAX));
    let mixer = mix::Mixer::new(44100, catalog.clone(), bank, settings, current.clone());
    let mut cues = Cues::new(&catalog, &lib);
    cues.bind(&catalog, &ini(&lib, lib.rules_ini_names()));
    let drone = &cues.units["robo"];
    assert!(drone.powered_unit);
    for (slot, name) in [
        (cues.general.get("buildingslam").copied(), "PlaceBuilding"),
        (
            cues.general.get("buildingrepairedsound").copied(),
            "BuildingRepaired",
        ),
        (cues.general.get("chutesound").copied(), "ParachuteDrop"),
        (
            cues.units["e1"].occupied_report(false, 0),
            "AlliedOccupiedAttack",
        ),
        (
            cues.units["e2"].occupied_report(true, 0),
            "SovietOccupiedAttack",
        ),
        (
            cues.units["init"].occupied_report(true, 0),
            "InitiateAttack",
        ),
        (drone.offline_select, "RobotTankSelectDeactivated"),
        (drone.activate, "RobotTankOnline"),
        (drone.deactivate, "RobotTankOffline"),
        (cues.units["orca"].takeoff, "IntruderTakeOff"),
        (cues.units["orca"].landing, "IntruderLanding"),
        (
            cues.general.get("spysatactivationsound").copied(),
            "SpyUplinkOn",
        ),
        (
            cues.general.get("spysatdeactivationsound").copied(),
            "SpyUplinkOff",
        ),
    ] {
        assert_eq!(slot, Some(catalog.sound(name).unwrap()), "{name}");
    }
    for key in ["eva_robottanksoffline", "eva_robottanksbackonline"] {
        assert!(catalog.eva[key].iter().all(Option::is_some), "{key}");
    }
    let gunner = &cues.units["fv"];
    assert_eq!(gunner.gunner.len(), 17);
    for (mode, name) in [
        (1, "IFVRepair"),
        (2, "IFVAttackGround"),
        (5, "SniperAttack"),
        (16, "GuardianGIDeployedAttack"),
    ] {
        let report = catalog.sound(name).unwrap();
        for elite in [false, true] {
            assert_eq!(gunner.report(0, elite, Some(mode), 0), Some(report));
        }
    }
    let mut audio = Audio {
        settings,
        current,
        speaking: Default::default(),
        emblem: None,
        cues,
        catalog,
        path: None,
        music_enabled: false,
        out: output::Output::new(mixer, None, Some(&dir)),
    };
    let land = crate::terrain::test_terrain_with_map(4, 4, [0, 0, 4, 4], vec![(3, 3, 0, 0)]);
    let cam = (0, 0);
    let mut hud = Hud::default();
    let mut event = CombatVisual {
        tick: 1,
        target: 1,
        x: 3,
        y: 3,
        deck: 0,
        side: 0,
        footprint: (1, 1),
        kind: CombatVisualKind::Promoted { elite: false },
    };
    for (side, elite) in [(0, false), (0, true), (1, true)] {
        event.side = side;
        event.kind = CombatVisualKind::Promoted { elite };
        audio.loss(&mut hud, event, None, None, &land, cam);
        audio.advance(2000.);
    }
    let position = [3 * 256, 3 * 256, 0];
    let plan = Loss {
        bursts: vec![
            BuildingBurst {
                position,
                index: 0,
                delay: 2,
                animation_id: 5,
            },
            BuildingBurst {
                position,
                index: 1,
                delay: 2,
                animation_id: 6,
            },
        ],
        ..Loss::default()
    };
    event.kind = CombatVisualKind::BuildingDeath;
    audio.loss(&mut hud, event, Some("GAPOWR"), Some(&plan), &land, cam);
    assert_eq!(audio.cues.pending.len(), 2);
    audio.sync_impact_sounds(|id| (id == 5).then_some(1), &land, cam);
    assert_eq!(audio.cues.pending.len(), 1);
    audio.advance(2000.);
    audio.sync_impact_sounds(|_| Some(2), &land, cam);
    audio.sync_impact_sounds(|_| Some(3), &land, cam);
    assert!(audio.cues.pending.is_empty());
    audio.advance(2000.);
    let mut name = [0u8; 16];
    name[..8].copy_from_slice(b"S_BANG48");
    audio.fragment_effect(
        &FragmentEffect {
            target: 1,
            tick: 3,
            position,
            animation_id: 7,
            name,
            on_ground: true,
        },
        &land,
        cam,
    );
    audio.advance(2000.);
    let before = [actor(1, "BFRT"), actor(2, "E1")];
    let cargo = [CargoDto {
        carrier: 1,
        passengers: vec![2],
        used: 1,
    }];
    let carrier = audio.cues.actor(&before[0]);
    audio.cues.actors.insert(1, carrier);
    audio.transport_sounds(&[], &cargo, &before, &before[..1], &land, cam);
    audio.transport_sounds(&cargo, &cargo, &before[..1], &before[..1], &land, cam);
    audio.advance(2000.);
    audio.transport_sounds(&cargo, &[], &before[..1], &before, &land, cam);
    audio.advance(2000.);
    event.kind = CombatVisualKind::Crushed;
    audio.loss(&mut hud, event, Some("E1"), None, &land, cam);
    audio.advance(2000.);
    let mut base = actor(10, "GAPOWR");
    base.hp -= 1;
    base.kind = 2;
    let mut miner = actor(11, "CMIN");
    miner.hp -= 1;
    for u in [&base, &miner] {
        audio.cues.actors.insert(u.id, audio.cues.actor(u));
    }
    let base_hit = hit(&base, 100, 10);
    let miner_hit = DamageCue {
        sourced: false,
        ..hit(&miner, 100, 11)
    };
    for cue in [base_hit, miner_hit] {
        audio.damage(cue, &mut hud, true, &land, cam);
        audio.damage(DamageCue { side: 1, ..cue }, &mut hud, false, &land, cam);
    }
    audio.damage(
        DamageCue {
            sourced: false,
            ..base_hit
        },
        &mut hud,
        false,
        &land,
        cam,
    );
    audio.advance(2000.);
    for cue in [base_hit, miner_hit] {
        for _ in 0..2 {
            audio.damage(cue, &mut hud, false, &land, cam);
        }
        audio.advance(2000.);
    }
    event.side = 1;
    for (ty, kind) in [
        ("DEST", CombatVisualKind::ShipSinking),
        ("SUB", CombatVisualKind::VehicleDeath),
        ("HORNET", CombatVisualKind::CrashStarted),
        ("HORNET", CombatVisualKind::CrashImpact),
        ("ZEP", CombatVisualKind::AirLoss { type_key: 7 }),
        ("ZEP", CombatVisualKind::WreckImpact { type_key: 7 }),
    ] {
        event.kind = kind;
        audio.loss(&mut hud, event, Some(ty), None, &land, cam);
        audio.advance(2000.);
    }
    use rera21_match::battle::{DeploymentChange, DeploymentCue};
    for (source, change) in [
        ("AMCV", DeploymentChange::Unfold),
        ("SMIN", DeploymentChange::Unfold),
        ("YAREFN", DeploymentChange::Pack),
        ("E1", DeploymentChange::Stance(true)),
        ("E1", DeploymentChange::Stance(false)),
    ] {
        audio.deployment(
            DeploymentCue {
                tick: 12,
                id: 1,
                side: 0,
                x: 3,
                y: 3,
                source: 1,
                change,
            },
            source,
            &land,
            cam,
        );
        audio.advance(2000.);
    }
    use rera21_match::battle::PowerupKind::*;
    let pickups = [
        (Armor, "CrateArmor"),
        (Firepower, "CrateFirePower"),
        (HealBase, "HealCrate"),
        (Money, "CrateMoney"),
        (Reveal, "CrateReveal"),
        (Speed, "CrateSpeed"),
        (Veteran, "CratePromoted"),
        (Unit, "CrateFreeUnit"),
    ];
    for (kind, _) in pickups {
        event.kind = CombatVisualKind::CratePickup(kind);
        event.side = 0;
        audio.loss(&mut hud, event, None, None, &land, cam);
        audio.advance(2000.);
        event.side = 1;
        audio.loss(&mut hud, event, None, None, &land, cam);
        audio.advance(2000.);
    }
    event.kind = CombatVisualKind::ChargeAttached;
    for side in [0, 1] {
        event.side = side;
        audio.loss(&mut hud, event, None, None, &land, cam);
        audio.advance(2000.);
    }
    drop(audio);

    let log = fs::read_to_string(dir.join("events.tsv")).unwrap();
    let pcm = fs::read(dir.join("mix.s16le")).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let times = |sound: &str| -> Vec<usize> {
        log.lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let when = fields.next()?.parse().ok()?;
                fields.next()?.eq_ignore_ascii_case(sound).then_some(when)
            })
            .collect()
    };
    let span = 2 * 44100;
    assert_eq!(times("UpgradeVeteran"), [17640]);
    assert_eq!(times("UpgradeElite"), [span + 17640]);
    assert_eq!(times("EVA_UnitPromoted"), [0, span]);
    assert!(times("EVA_UnitLost").is_empty());
    assert_eq!(times("PowerPlantDie"), [3 * span]);
    assert_eq!(times("Explosion09"), [4 * span]);
    assert_eq!(times("Explosion11"), [5 * span]);
    assert_eq!(times("EnterTransport").len(), 1);
    assert_eq!(times("ExitTransport").len(), 1);
    assert_eq!(times("InfantrySquish"), [8 * span]);
    assert_eq!(times("BaseUnderAttackSiren"), [10 * span]);
    assert_eq!(times("EVA_OurBaseIsUnderAttack"), [10 * span]);
    assert_eq!(times("EVA_OreMinerUnderAttack"), [11 * span]);
    for (name, block) in [
        ("GenLargeWaterDie", 12),
        ("GenSmallWaterDie", 13),
        ("HornetDie", 14),
        ("GenAircraftCrash", 15),
        ("KirovDie", 16),
        ("PlaceBuilding", 18),
        ("SlaveMinerDeploy", 19),
        ("SlaveMinerUndeploy", 20),
        ("GIDeploy", 21),
        ("GIUndeploy", 22),
    ] {
        let starts = times(name);
        assert_eq!(starts.len(), 1, "{name}: {log}");
        assert_eq!(starts[0] / span, block, "{name}: {log}");
    }
    assert!(times("KirovVoiceDie").is_empty());
    assert!(times("KirovCrash").is_empty());
    for (slot, (kind, name)) in pickups.iter().enumerate() {
        let first = 23 + 2 * slot;
        let blocks = times(name)
            .into_iter()
            .map(|t| t / span)
            .collect::<Vec<_>>();
        if *kind == Reveal {
            assert_eq!(blocks, [first, first + 1], "{name}");
        } else {
            assert_eq!(blocks, [first], "{name}");
        }
    }
    let armed = 23 + 2 * pickups.len();
    assert_eq!(
        times("CrazyIvanAttack")
            .into_iter()
            .map(|t| t / span)
            .collect::<Vec<_>>(),
        [armed]
    );
    assert_eq!(pcm.len(), (armed + 2) * span * 4);
    for (i, block) in pcm.chunks_exact(span * 4).enumerate() {
        assert_eq!(
            block.iter().any(|&b| b != 0),
            !matches!(i, 2 | 9 | 17)
                && (i < 23
                    || i % 2 == 1
                    || pickups.get((i - 23) / 2).is_some_and(|p| p.0 == Reveal)),
            "capture interval {i}"
        );
    }
}

#[test]
fn explicit_map_audio_overrides_replace_or_silence_the_base_cue() {
    let mut catalog = Catalog::default();
    catalog.names.insert("alert".into(), 1);
    catalog.names.insert("local".into(), 2);
    let mut cues = Cues::default();
    let base = Ini::parse(b"[AudioVisual]\nDigSound=Alert\nGUIOpenSound=Alert\nScoldSound=Alert\n")
        .unwrap();
    let map = Ini::parse(b"[AudioVisual]\ndigSound=Local\nGUIOpenSound=\nScoldSound=Unknown\n[Depot]\nCreateSound=Alert\nCreateUnitSound=Local\n").unwrap();
    cues.general(&catalog, &base);
    cues.bind(&catalog, &map);
    assert_eq!(cues.general.get("digsound"), Some(&2));
    assert!(!cues.general.contains_key("guiopensound"));
    assert!(!cues.general.contains_key("scoldsound"));
    assert_eq!(cues.units["depot"].create, Some(1));
    assert_eq!(cues.units["depot"].create_unit, Some(2));
}

#[test]
fn overload_warning_accepts_a_map_replacement_or_explicit_silence() {
    let mut catalog = Catalog::default();
    catalog.names.insert("alert".into(), 1);
    catalog.names.insert("local".into(), 2);
    let mut cues = Cues::default();
    let key = "mastermindoverloaddeathsound";
    for (sound, expected) in [("Alert", Some(1)), ("Local", Some(2)), ("<none>", None)] {
        let text = format!("[AudioVisual]\nMasterMindOverloadDeathSound= {sound}\n");
        cues.bind(&catalog, &Ini::parse(text.as_bytes()).unwrap());
        assert_eq!(cues.general.get(key).copied(), expected);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "requires both profiles in RERA21_ASSETS"]
fn mounted_contact_production_and_interface_sounds_reach_the_silent_mixer() {
    use rera21_match::battle::support::PowerCue;
    let root = PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
    for profile in ["ra2", "yuri"] {
        let lib = Library::open(std::slice::from_ref(&root), profile).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings::default();
        let (catalog, bank) = Catalog::load(&lib, profile);
        let current = Arc::new(AtomicUsize::new(usize::MAX));
        let mixer = mix::Mixer::new(44100, catalog.clone(), bank, settings, current.clone());
        let mut cues = Cues::new(&catalog, &lib);
        let mut rules = ini(&lib, lib.rules_ini_names());
        rules.merge(&Ini::parse(b"[TestFactory]\nCreateUnitSound=CloningVatsCreate\n").unwrap());
        cues.bind(&catalog, &rules);
        assert_eq!(
            cues.general.get("placebeaconsound"),
            Some(&catalog.sound("BeaconPlaced").unwrap())
        );
        assert_eq!(
            cues.units["naclon"].create_unit,
            Some(catalog.sound("CloningVatsCreate").unwrap())
        );
        let mut audio = Audio {
            settings,
            current,
            speaking: Default::default(),
            emblem: None,
            cues,
            catalog,
            path: None,
            music_enabled: false,
            out: output::Output::new(mixer, None, Some(dir.path())),
        };
        // Isolate the ready-building click in the first half-second of PCM.
        audio.target_prompt(TargetPrompt::Placement);
        audio.advance(500.);
        let land = crate::terrain::test_terrain_with_map(4, 4, [0, 0, 4, 4], vec![(3, 3, 0, 0)]);
        let mut hud = Hud::default();
        let mut event = CombatVisual {
            tick: 1,
            target: 1,
            x: 3,
            y: 3,
            deck: 0,
            side: 0,
            footprint: (1, 1),
            kind: CombatVisualKind::WallCrushed { overlay: 0 },
        };
        for material in ["CAFNCB", "CAFNCW", "GASAND", "Missing"] {
            audio.loss(&mut hud, event, Some(material), None, &land, (0, 0));
            audio.advance(1500.);
        }
        if profile == "yuri" {
            event.kind = CombatVisualKind::VehicleCrushed;
            audio.loss(&mut hud, event, Some("MTNK"), None, &land, (0, 0));
            audio.advance(1500.);
        }
        event.kind = CombatVisualKind::ControlOverload;
        audio.loss(&mut hud, event, None, None, &land, (0, 0));
        audio.advance(2000.);
        event.kind = CombatVisualKind::WorkersFreed;
        audio.loss(&mut hud, event, None, None, &land, (0, 0));
        audio.advance(2000.);
        event.kind = CombatVisualKind::UnitCreated;
        audio.loss(&mut hud, event, Some("TestFactory"), None, &land, (0, 0));
        audio.advance(1500.);
        audio.power_notice(
            PowerCue::MissileWarning { x: 3, y: 3 },
            false,
            &land,
            (8000, 8000),
        );
        audio.advance(3500.);
        for (before, after) in [
            (None, Some(1)),
            (Some(1), Some(1)),
            (Some(1), None),
            (None, None),
        ] {
            audio.dropdown_change(before, after);
            audio.advance(500.);
        }
        for key in ["guiopensound", "guiclosesound", "scoldsound"] {
            audio.general(key);
            audio.advance(500.);
        }
        drop(audio);
        let log = fs::read_to_string(dir.path().join("events.tsv")).unwrap();
        let count = |name: &str| {
            log.lines()
                .filter(|line| {
                    line.split_whitespace()
                        .nth(1)
                        .is_some_and(|key| key.eq_ignore_ascii_case(name))
                })
                .count()
        };
        for cue in [
            "WallCrushBlack",
            "WallCrushWhite",
            "WallCrushSandbag",
            "CloningVatsCreate",
            "NukeSiren",
            "MenuScold",
            "MenuClick",
        ] {
            assert_eq!(count(cue), 1, "{profile} {cue} {log}");
        }
        assert_eq!(count("MenuACBOpen"), 2, "{log}");
        assert_eq!(count("MenuACBClose"), 2, "{log}");
        assert_eq!(count("TankCrush"), usize::from(profile == "yuri"), "{log}");
        assert_eq!(
            count("MasterMindOverloadVoice"),
            usize::from(profile == "yuri"),
            "{log}"
        );
        assert_eq!(
            count("SlaveWorkerLiberated"),
            usize::from(profile == "yuri"),
            "{log}"
        );
        assert_eq!(count("BeaconPlaced"), 0);
        assert_eq!(count("EVA_UnitLost"), 0);
        let pcm = fs::read(dir.path().join("mix.s16le")).unwrap();
        let (click, rest) = pcm.split_at(44100 / 2 * 4);
        assert!(click.iter().any(|&v| v != 0), "{profile} placement click");
        assert!(rest.iter().any(|&v| v != 0));
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "requires the player's RA2 archives in RERA21_ASSETS"]
fn mounted_ra2_skirmish_defeat() {
    use crate::art::{Art, LossArt};
    use crate::canvas::Canvas;
    use crate::scene::View;
    use rera21_match::battle::BattleSession;
    use serde_json::json;
    let root = PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
    let mut lib = Library::open(&[root], "ra2").unwrap();
    lib.select_theater("temperate").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (catalog, bank) = Catalog::load(&lib, "ra2");
    let current = Arc::new(AtomicUsize::new(usize::MAX));
    let settings = Settings::default();
    let mixer = mix::Mixer::new(44100, catalog.clone(), bank, settings, current.clone());
    let mut cues = Cues::new(&catalog, &lib);
    let rules = ini(&lib, lib.rules_ini_names());
    let art_ini = ini(&lib, lib.art_ini_names());
    cues.bind(&catalog, &rules);
    let mut audio = Audio {
        settings,
        current,
        speaking: Default::default(),
        emblem: None,
        cues,
        catalog,
        path: None,
        music_enabled: false,
        out: output::Output::new(mixer, None, Some(dir.path())),
    };
    let mut hud = Hud::default();
    let mut art = Art::new(&lib, "ra2", "temperate", rules.clone());
    art.enable_effect_report();
    let land = crate::terrain::test_terrain_with_map(32, 32, [0, 0, 32, 32], vec![(3, 3, 0, 0)]);
    let mut canvas = Canvas::new();
    let mut session = BattleSession::new();
    let req = json!({
        "op":"start","profileId":"ra2","width":32,"height":32,"blocked":[],"shortGame":true,
        "skirmishAi":true,"startingCredits":0,"skirmishSeats":[
            {"side":0,"team":0,"cpu":0},{"side":1,"team":0,"cpu":2},{"side":4,"team":0,"cpu":2}
        ],
        "rules":{
            "CombatDamage":[["C4Warhead","Super"]],
            "Warheads":[["0","Super"]],"Super":[["InfDeath","2"]],
            "BuildingTypes":[["0","GACNST"],["1","GAPOWR"]],
            "InfantryTypes":[["0","E1"]],"VehicleTypes":[["0","MTNK"]],
            "GACNST":[["Strength","1000"],["ConstructionYard","yes"],["Factory","BuildingType"]],
            "GAPOWR":[["Strength","750"],["Power","200"],["Cost","800"]],
            "MTNK":[["Strength","300"]],"E1":[["Strength","125"]]
        },
        "types":{"1":"GACNST","10":"GAPOWR","11":"MTNK","12":"E1","20":"GACNST"},
        "units":[
            {"id":1,"side":0,"kind":2,"x":28,"y":28,"hp":800},
            {"id":10,"side":1,"kind":2,"x":2,"y":2,"hp":750},
            {"id":11,"side":1,"kind":1,"x":6,"y":2,"hp":300},
            {"id":12,"side":1,"kind":0,"x":7,"y":2,"hp":100},
            {"id":20,"side":4,"kind":2,"x":18,"y":22,"hp":800}
        ]
    });
    let resp = session.handle(&serde_json::to_vec(&req).unwrap());
    assert!(matches!(resp, BattleResponse::State { .. }), "{resp:?}");
    session.configure_combat_losses(|name, _| {
        Art::combat_loss_profile(&rules, &art_ini, name, None, &LossArt::default(), |_| 1)
    });
    let mut seen = std::collections::BTreeSet::new();
    for tick in 1..=24 {
        session.handle(br#"{"op":"step","ticks":1}"#);
        for event in session.drain_life_events() {
            audio.life_event(&mut hud, event);
        }
        for (event, ty, plan) in session.drain_combat_effects() {
            audio.loss(&mut hud, event, ty.as_deref(), plan.as_ref(), &land, (0, 0));
            art.note_combat_effect(&lib, event, ty.as_deref(), plan.as_ref(), Some(&land));
        }
        audio.advance(66.);
        art.reset_effect_report();
        let view = View::unlit(&land, (0, 0), tick);
        for (i, _, world) in art.infantry_bodies().collect::<Vec<_>>() {
            let at = crate::scene::world_to_screen((0, 0), world);
            art.paint_infantry_body(&mut canvas, i, at, &view);
        }
        art.paint_combat(&mut canvas, &view);
        art.paint_top_effects(&mut canvas, &view);
        for (id, name, ..) in art.effect_report() {
            if id == 12 {
                assert!(name.starts_with("E1:Die2:"), "{name}");
            }
            seen.insert(id);
        }
    }
    audio.advance(3500.);
    drop(audio);
    let log = fs::read_to_string(dir.path().join("events.tsv")).unwrap();
    assert!(
        fs::read(dir.path().join("mix.s16le"))
            .unwrap()
            .iter()
            .any(|&v| v != 0)
    );
    assert_eq!(log.matches("EVA_PlayerDefeated").count(), 1);
    assert!(!log.contains("PowerPlantDie"), "a sale is not a death");
    for name in ["GenVehicleDie", "GIDie"] {
        assert!(log.contains(name), "missing {name} in {log}");
    }
    assert_eq!(seen, [11, 12].into());
}

/// A client with silent samples. It writes the name of every sound it starts.
#[cfg(not(target_arch = "wasm32"))]
struct Ear {
    audio: Audio,
    dir: tempfile::TempDir,
}

#[cfg(not(target_arch = "wasm32"))]
impl Ear {
    fn new(rules: &str, sounds: &[&str]) -> Self {
        use crate::audio::{catalog::Bank, catalog::Bus, catalog::Spec, source::Clip};
        let mut catalog = Catalog::default();
        let mut bank = Bank::default();
        for (id, name) in sounds.iter().enumerate() {
            catalog.names.insert(name.to_ascii_lowercase(), id);
            let wide = [("Range".into(), "1000".into())];
            let spec = Spec::read(name, &wide, &[], Bus::Effects, vec![id]);
            catalog.specs.push(spec);
            bank.clips.push(Clip::silent(name));
        }
        let mut cues = Cues::default();
        cues.bind(&catalog, &Ini::parse(rules.as_bytes()).unwrap());
        let (catalog, settings) = (Arc::new(catalog), Settings::default());
        let current = Arc::new(AtomicUsize::new(usize::MAX));
        let mixer = mix::Mixer::new(44100, catalog.clone(), bank, settings, current.clone());
        let dir = tempfile::tempdir().unwrap();
        let audio = Audio {
            settings,
            current,
            speaking: Default::default(),
            emblem: None,
            cues,
            catalog,
            path: None,
            music_enabled: false,
            out: output::Output::new(mixer, None, Some(dir.path())),
        };
        Self { audio, dir }
    }

    fn heard(mut self) -> Vec<String> {
        self.audio.advance(500.);
        drop(self.audio);
        let log = fs::read_to_string(self.dir.path().join("events.tsv")).unwrap();
        log.lines()
            .map(|line| line.split_whitespace().nth(1).unwrap().to_owned())
            .collect()
    }
}

/// Rules of a battle and of its sounds from the same text.
#[cfg(not(target_arch = "wasm32"))]
fn battle_with(rules: &str, extra: serde_json::Value) -> rera21_match::battle::BattleSession {
    let ini = Ini::parse(rules.as_bytes()).unwrap();
    let sections: serde_json::Map<_, _> = ini
        .sections()
        .map(|(name, entries)| (name.to_owned(), serde_json::json!(entries)))
        .collect();
    let mut start = serde_json::json!({
        "op": "start", "profileId": "yuri", "width": 16, "height": 16, "blocked": [],
        "faction": 0, "rules": sections
    });
    start
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let mut session = rera21_match::battle::BattleSession::new();
    let state = session.handle(&serde_json::to_vec(&start).unwrap());
    assert!(matches!(state, BattleResponse::State { .. }), "{state:?}");
    session
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_creation_sound_belongs_to_the_factory_and_not_to_the_first_sight() {
    const RULES: &str = "[BuildingTypes]\n0=YARD\n1=HALL\n[InfantryTypes]\n0=HERO\n\
        [YARD]\nStrength=1000\nFactory=BuildingType\nOwner=Americans\nFoundation=4x4\n\
        [HALL]\nStrength=500\nFactory=InfantryType\nOwner=Americans\nFoundation=3x2\n\
        TechLevel=1\nCreateUnitSound=Gate\n\
        [HERO]\nStrength=100\nCost=1\nSpeed=4\nSight=5\nOwner=Americans\nTechLevel=1\n\
        Prerequisite=HALL\nCreateSound=Hello\n";
    let mut session = battle_with(
        RULES,
        serde_json::json!({
            "types": {"1": "YARD", "2": "HALL", "3": "HERO"},
            "units": [
                {"id": 1, "side": 0, "kind": 2, "x": 1, "y": 1, "hp": 1000},
                {"id": 2, "side": 0, "kind": 2, "x": 7, "y": 5, "hp": 500},
                {"id": 3, "side": 1, "kind": 0, "x": 14, "y": 14, "hp": 100}
            ]
        }),
    );
    let land = crate::terrain::test_terrain_with_map(16, 16, [0, 0, 16, 16], vec![]);
    let mut ear = Ear::new(RULES, &["Hello", "Gate"]);
    let mut hud = Hud::default();
    let mut old = session.handle(br#"{"op":"build","typeId":"HERO"}"#);
    let BattleResponse::State { units, .. } = &mut old else {
        panic!("{old:?}")
    };
    // The enemy soldier comes into view in the first step.
    units.retain(|u| u.id != 3);
    let heroes = |state: &BattleResponse| match state {
        BattleResponse::State { units, .. } => units.iter().filter(|u| u.kind == 0).count(),
        other => panic!("{other:?}"),
    };
    for _ in 0..200 {
        let state = session.handle(br#"{"op":"step","ticks":1}"#);
        for (event, ty, loss) in session.drain_combat_effects() {
            let (ty, loss) = (ty.as_deref(), loss.as_ref());
            ear.audio.loss(&mut hud, event, ty, loss, &land, (0, 0));
        }
        ear.audio
            .updates(&state, Some(&old), &session, &land, (0, 0));
        old = state;
    }
    assert_eq!(heroes(&old), 2);
    assert_eq!(ear.heard(), ["Gate", "Hello"]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn only_planes_have_a_sound_for_the_impact() {
    const RULES: &str = "[AudioVisual]\nImpactWaterSound=Splash\n\
        [JET]\nLocomotor={4a582746-9839-11d1-b709-00a024ddafd1}\nImpactLandSound=Crash\n\
        [GLIDER]\nLocomotor={4A582746-9839-11D1-B709-00A024DDAFD1}\n\
        [BLIMP]\nLocomotor={92612C46-F71F-11d1-AC9F-006008055BB5}\nImpactLandSound=Crash\n";
    let cells = vec![(2, 2, 0, 0), (5, 5, 0, crate::terrain::TERRAIN_WATER)];
    let land = crate::terrain::test_terrain_with_map(8, 8, [0, 0, 8, 8], cells);
    let mut ear = Ear::new(RULES, &["Crash", "Splash"]);
    let mut hud = Hud::default();
    for name in ["BLIMP", "GLIDER", "JET"] {
        for cell in [2, 5] {
            let event = CombatVisual {
                tick: 1,
                target: 1,
                x: cell,
                y: cell,
                deck: 0,
                side: 1,
                footprint: (1, 1),
                kind: CombatVisualKind::CrashImpact,
            };
            ear.audio
                .loss(&mut hud, event, Some(name), None, &land, (0, 0));
        }
    }
    assert_eq!(ear.heard(), ["Splash", "Crash", "Splash"]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn guard_orders_and_build_icons_answer_like_other_commands() {
    const RULES: &str = "[AudioVisual]\nGuardSound=Bar\nGUIBuildSound=Click\n\
        [InfantryTypes]\n0=HERO\n[HERO]\nStrength=100\nSpeed=4\nVoiceMove=Moving\n";
    let mut session = battle_with(
        RULES,
        serde_json::json!({
            "campaign": true,
            "types": {"1": "HERO"},
            "units": [{"id": 1, "side": 0, "kind": 0, "x": 2, "y": 2, "hp": 100}]
        }),
    );
    let state = session.handle(br#"{"op":"state"}"#);
    let ear = Ear::new(RULES, &["Bar", "Click", "Moving"]);
    let type_id = "HERO".to_owned();
    for request in [
        Request::Guard { ids: vec![1] },
        Request::PauseBuild {
            type_id: type_id.clone(),
        },
        Request::CancelBuild {
            type_id: Some(type_id),
        },
    ] {
        let receipt = ear.audio.receipt(&request, Some(&state), &session);
        ear.audio.accepted(receipt, &[]);
    }
    assert_eq!(ear.heard(), ["Bar", "Moving", "Click", "Click"]);
}

/// Unit 2 has no voice. Units 1 and 3 have their own types.
#[cfg(not(target_arch = "wasm32"))]
fn squad(responses_wait: bool) -> Ear {
    const RULES: &str = "[LEAD]\nVoiceSelect=Lead\nVoiceMove=Go\nVoiceAttack=Fire\n\
        [TAIL]\nVoiceSelect=Tail\nVoiceAttack=Shoot\n";
    let mut ear = Ear::new(RULES, &["Lead", "Go", "Fire", "Tail", "Shoot"]);
    let cues = &mut ear.audio.cues;
    cues.responses_wait = responses_wait;
    for (id, name) in [(1, "LEAD"), (2, "MUTE"), (3, "TAIL")] {
        let member = cues.actor(&actor(id, name));
        cues.actors.insert(id, member);
    }
    ear
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_first_joined_unit_speaks_for_a_band_and_every_unit_for_select_all() {
    type Case = (
        &'static [u32],
        &'static [&'static str],
        &'static [&'static str],
    );
    const CASES: [Case; 4] = [
        (&[1, 2, 3], &["Lead"], &["Lead", "Tail"]),
        (&[3, 2, 1], &["Tail"], &["Tail", "Lead"]),
        (&[2, 1, 3], &[], &["Lead", "Tail"]),
        (&[], &[], &[]),
    ];
    for wait in [false, true] {
        for (joined, band, all) in CASES {
            let ear = squad(wait);
            ear.audio.selection(joined);
            assert_eq!(ear.heard(), band, "{joined:?} {wait}");
            let ear = squad(wait);
            ear.audio.selection_each(joined);
            assert_eq!(ear.heard(), all, "{joined:?} {wait}");
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn rapid_orders_overlap_or_leave_only_the_latest_answer() {
    for (wait, expected) in [(false, &["Lead", "Go", "Fire"][..]), (true, &["Fire"][..])] {
        let ear = squad(wait);
        ear.audio.selection(&[1]);
        for voice in ["go", "fire"] {
            let receipt = Receipt {
                actor: 1,
                voice: ear.audio.catalog.sound(voice),
                ..Default::default()
            };
            ear.audio.accepted(receipt, &[]);
        }
        assert_eq!(ear.heard(), expected);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_answer_belongs_to_the_unit_whose_voice_is_used() {
    let ear = squad(true);
    let order = Receipt {
        actor: 1,
        voice: ear.audio.catalog.sound("go"),
        ..Default::default()
    };
    let pulse = |unit| rera21_match::battle::FeedbackPulse {
        kind: OrderFeedback::Attack,
        tick: 1,
        unit,
        x: 3,
        y: 3,
        target: 9,
    };
    // Unit 3 answers the first order. It does not take the turn of unit 1,
    // and a mute unit leaves the answer with the receipt.
    ear.audio.accepted(order, &[pulse(3)]);
    ear.audio.accepted(order, &[pulse(2)]);
    assert_eq!(ear.heard(), ["Shoot", "Go"]);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_unit_that_left_the_field_does_not_answer_later() {
    let mut ear = squad(true);
    ear.audio.selection_each(&[1, 3]);
    ear.audio.retire_actor(1);
    assert_eq!(ear.heard(), ["Tail"]);
}
