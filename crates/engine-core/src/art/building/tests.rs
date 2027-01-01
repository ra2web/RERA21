use super::*;
use crate::canvas::as_pixels;
use rera21_assets::pal::Palette;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

fn door_clock(tick: u32) -> DoorClock {
    DoorClock {
        tick,
        speed: 3,
        steps: None,
    }
}

fn building_cache_key(
    type_id: &str,
    side: u8,
    tick: u32,
    pose: &StructurePose<'_>,
    plan: &BuildingPlan,
) -> String {
    let clock = OverlayClock {
        tick,
        speed: 3,
        head: None,
        servicing: false,
        absorber: None,
        housing: None,
        tray: None,
        steps: None,
    };
    composite_key(type_id, side, clock, pose, plan)
}

#[test]
fn reverse_wall_plays_the_whole_sheet_interval_before_disappearing() {
    let ini = Ini::parse(b"[UP]\nStart=0\nLoopStart=9\nLoopEnd=10\n[DOWN]\nImage=UP\nReverse=yes\nStart=10\nLoopEnd=9\nRate=440\n").unwrap();
    let cfg = resolve_anim_art_config(&ini, "DOWN", false);
    let mut timing = resolve_anim_frame_range(&cfg, 20);
    timing.loop_count = 1;
    assert_eq!(production_frame(timing, 0), Some(19));
    assert_eq!(production_frame(timing, 12), Some(14));
    assert_eq!(production_frame(timing, 21), None);
}

#[test]
fn anim_frame_default_rate_one_per_tick_and_stays_in_range() {
    assert_eq!(anim_frame(timing(2, 4, DEFAULT_RATE, false, -1), 0), 2);
    assert_eq!(anim_frame(timing(2, 4, DEFAULT_RATE, false, -1), 1), 3);
    assert_eq!(anim_frame(timing(2, 4, DEFAULT_RATE, false, -1), 3), 5);
    assert_eq!(anim_frame(timing(2, 4, DEFAULT_RATE, false, -1), 4), 2);
    assert_eq!(anim_frame(timing(0, 1, DEFAULT_RATE, false, -1), 5), 0);
}

#[test]
fn anim_frame_rate_reverse_and_finite_loop() {
    // rate 450 → half speed
    assert_eq!(anim_frame(timing(0, 3, 450, false, -1), 0), 0);
    assert_eq!(anim_frame(timing(0, 3, 450, false, -1), 1), 0);
    assert_eq!(anim_frame(timing(0, 3, 450, false, -1), 2), 1);
    assert_eq!(anim_frame(timing(10, 4, DEFAULT_RATE, true, -1), 0), 13);
    assert_eq!(anim_frame(timing(10, 4, DEFAULT_RATE, true, -1), 1), 12);
    // LoopCount=1 plays once then holds last
    assert_eq!(anim_frame(timing(0, 3, DEFAULT_RATE, false, 1), 0), 0);
    assert_eq!(anim_frame(timing(0, 3, DEFAULT_RATE, false, 1), 2), 2);
    assert_eq!(anim_frame(timing(0, 3, DEFAULT_RATE, false, 1), 9), 2);
    // rate 0 freezes
    assert_eq!(anim_frame(timing(5, 8, 0, false, -1), 100), 5);
}

#[test]
fn buildup_frame_progress_clamps_to_last() {
    assert_eq!(buildup_frame(10, 0, 100), 0);
    assert_eq!(buildup_frame(10, 50, 100), 5);
    assert_eq!(buildup_frame(10, 100, 100), 9);
    assert_eq!(buildup_frame(10, 999, 100), 9);
    assert_eq!(buildup_frame(1, 0, 5), 0);
    assert_eq!(buildup_frame(32, 0, 64), 0);
    assert_eq!(buildup_frame(32, 63, 64), 31);
}

#[test]
fn buildup_frame_quantizes_the_interval_before_advancing() {
    // 58 SHP images include 29 shadow images. The 29 body frames
    // advance every tick even though the rules provide 54 ticks.
    for elapsed in [0, 1, 3, 6, 11, 16, 21, 26, 28, 29, 53] {
        assert_eq!(buildup_frame(29, elapsed, 54), elapsed.min(28) as usize);
    }
    assert_eq!(buildup_frame(20, 3, 54), 1);
    assert_eq!(buildup_frame(20, 4, 54), 2);
    assert_eq!(buildup_frame(20, 51, 54), 19);
    assert_eq!(buildup_frame(29, 0, 0), 28);
    assert_eq!(buildup_frame(0, 1, 4), 0);
}

#[test]
fn buildup_default_shadow_flag_in_config_without_section() {
    let art = Ini::parse(b"").unwrap();
    let cfg = resolve_anim_art_config(&art, "GACNSTMK", true);
    assert!(
        cfg.has_shadow,
        "buildup defaults Shadow=yes without subsection"
    );
    assert_eq!(cfg.image_stem, "GACNSTMK");
    assert_eq!(cfg.rate, DEFAULT_RATE);
}

#[test]
fn use_normal_light_reads_explicit_yes_no_and_redirect_override() {
    let art = Ini::parse(
        b"[GLOW]\nImage=GLOW\nUseNormalLight=yes\n\
[DIM]\nImage=DIM\nUseNormalLight=no\n\
[PLAIN]\nImage=PLAIN\n\
[VIA]\nImage=GLOW\nUseNormalLight=no\n",
    )
    .unwrap();
    assert!(
        resolve_anim_art_config(&art, "GLOW", false).use_normal_light,
        "yes opts the anim out of building ambient"
    );
    assert!(
        !resolve_anim_art_config(&art, "DIM", false).use_normal_light,
        "explicit no keeps building ambient"
    );
    assert!(
        !resolve_anim_art_config(&art, "PLAIN", false).use_normal_light,
        "unset stays lit"
    );
    // A redirect keeps the declared exception.
    assert!(
        !resolve_anim_art_config(&art, "VIA", false).use_normal_light,
        "the selected animation can share a bright image without inheriting its flag"
    );
    // An explicit yes also survives a redirect to a dim image.
    let chain =
        Ini::parse(b"[A]\nImage=B\nUseNormalLight=yes\n[B]\nImage=B\nUseNormalLight=no\n").unwrap();
    assert!(resolve_anim_art_config(&chain, "A", false).use_normal_light);
}

#[test]
fn composite_marks_unlit_body_pixels_and_later_lit_layer_restores() {
    use crate::canvas::Canvas;

    let body = Image::new(
        2,
        1,
        vec![
            40, 0, 0, 255, // left
            40, 0, 0, 255, // right
        ],
    );
    let unlit_overlay = Image::new(
        2,
        1,
        vec![
            0, 80, 0, 255, // covers left as unlit
            0, 0, 0, 0, // right untouched
        ],
    );
    let lit_cover = Image::new(
        2,
        1,
        vec![
            0, 0, 90, 255, // covers left again as lit → restore
            0, 0, 0, 0,
        ],
    );

    let marked = composite_layers(vec![
        LayerBlit {
            animation: None,
            image: body.clone(),
            ox: 0,
            oy: 0,
            normal_light: false,
        },
        LayerBlit {
            animation: None,
            image: unlit_overlay,
            ox: 0,
            oy: 0,
            normal_light: true,
        },
    ]);
    assert_eq!(&marked.image.pixels[..8], &[0, 80, 0, 255, 40, 0, 0, 255]);
    assert_eq!(
        marked.bytes,
        marked.image.storage_bytes(),
        "cache bytes include the material plane"
    );
    assert!(
        marked.bytes > marked.image.pixels.len(),
        "unlit marks allocate material storage"
    );

    // Half gain: lit pixels darken; unlit pixels keep authored RGB.
    let mut c = Canvas::new();
    c.clear([1, 2, 3, 255]);
    c.blit_gain(&marked.image, 0, 0, [2048u32; 3]);
    assert_eq!(&c.pixels[..4], &[0, 80, 0, 255], "unlit left stays green");
    assert_eq!(&c.pixels[4..8], &[20, 0, 0, 255], "lit right is halved");

    let restored = composite_layers(vec![
        LayerBlit {
            animation: None,
            image: body,
            ox: 0,
            oy: 0,
            normal_light: false,
        },
        LayerBlit {
            animation: None,
            image: Image::new(2, 1, vec![0, 80, 0, 255, 0, 0, 0, 0]),
            ox: 0,
            oy: 0,
            normal_light: true,
        },
        LayerBlit {
            animation: None,
            image: lit_cover,
            ox: 0,
            oy: 0,
            normal_light: false,
        },
    ]);
    let mut c2 = Canvas::new();
    c2.clear([1, 2, 3, 255]);
    c2.blit_gain(&restored.image, 0, 0, [2048u32; 3]);
    assert_eq!(
        &c2.pixels[..4],
        &[0, 0, 45, 255],
        "later lit cover restores ambient on the shared pixel"
    );
    assert_eq!(&c2.pixels[4..8], &[20, 0, 0, 255]);
}

#[test]
fn head_frames_hold_for_whole_visits_and_use_the_selected_sheet_range() {
    let rotation = timing(0, 8, 200, false, -1);
    let damaged = timing(9, 8, 200, false, -1);
    for age in 0..=90 {
        let frame = (age / 5 % 8) as usize;
        assert_eq!(head_frame(rotation, age), frame);
        assert_eq!(head_frame(damaged, age), frame + 9);
    }
    let charge = timing(10, 10, 300, false, 1);
    for age in 0..=26 {
        assert_eq!(head_frame(charge, age), 10 + age as usize / 3);
    }
}

#[test]
fn absorber_switches_active_sheet_and_keeps_idle_lights_on_their_own_clock() {
    let dots: Vec<_> = (0..7)
        .map(|i| {
            let mut frame = [0u8; 16];
            frame[i] = 1;
            frame
        })
        .collect();
    let (_root, lib) = bib_fixture_lib(&[
        ("plant.shp", &raw_shp(4, 4, &[&dots[6]])),
        ("empty.shp", &raw_shp(4, 4, &[&dots[0], &dots[1]])),
        ("full.shp", &raw_shp(4, 4, &[&dots[2], &dots[3]])),
        ("lamp.shp", &raw_shp(4, 4, &[&dots[4], &dots[5]])),
    ]);
    let art_ini = Ini::parse(
        b"[PLANT]\nShadow=no\nActiveAnim=EMPTY\nActiveAnimTwo=FULL\nIdleAnim=LAMP\n\
              [EMPTY]\nShadow=no\nLoopCount=-1\nRate=900\n\
              [FULL]\nShadow=no\nLoopCount=-1\nRate=900\n\
              [LAMP]\nShadow=no\nLoopCount=-1\nRate=900\n",
    )
    .unwrap();
    let mut art = test_art_with_palette(Ini::parse(b"[PLANT]\n").unwrap(), art_ini);
    let mut draw = |tick, loaded, elapsed| {
        let pose = FacilityPose::Absorber { loaded, elapsed };
        let (image, _, _) = art
            .building_sprite(
                &lib,
                "PLANT",
                0,
                tick,
                StructurePose {
                    facility: Some((pose, (0, 0))),
                    ..StructurePose::default()
                },
            )
            .unwrap();
        as_pixels(&image.pixels)
            .iter()
            .enumerate()
            .filter_map(|(i, p)| (p[3] != 0).then_some(i))
            .collect::<Vec<_>>()
    };
    assert_eq!(draw(20, false, None), [0, 4, 6]);
    assert_eq!(draw(21, true, Some(0)), [2, 5, 6]);
    assert_eq!(draw(22, true, Some(1)), [3, 4, 6]);
    assert_eq!(draw(25, false, Some(0)), [0, 5, 6]);
}

#[test]
fn tray_stage_follows_four_times_ore_over_storage() {
    assert_eq!(tray_stage(0, 200), "ActiveAnim");
    assert_eq!(tray_stage(49, 200), "ActiveAnim");
    assert_eq!(tray_stage(50, 200), "ActiveAnimTwo");
    assert_eq!(tray_stage(99, 200), "ActiveAnimTwo");
    assert_eq!(tray_stage(100, 200), "ActiveAnimThree");
    assert_eq!(tray_stage(149, 200), "ActiveAnimThree");
    assert_eq!(tray_stage(150, 200), "ActiveAnimFour");
    assert_eq!(tray_stage(200, 200), "ActiveAnimFour");
    assert_eq!(tray_stage(400, 200), "ActiveAnimFour");
    assert_eq!(tray_stage(1, 0), "ActiveAnim");
}

#[test]
fn refinery_tray_draws_only_the_storage_stage_and_keeps_damage() {
    let dots: Vec<_> = (0..9)
        .map(|i| {
            let mut frame = [0u8; 16];
            frame[i] = 1;
            frame
        })
        .collect();
    let (_root, lib) = bib_fixture_lib(&[
        ("garefn.shp", &raw_shp(4, 4, &[&dots[8]])),
        ("plant.shp", &raw_shp(4, 4, &[&dots[7]])),
        ("l1.shp", &raw_shp(4, 4, &[&dots[0]])),
        ("l2.shp", &raw_shp(4, 4, &[&dots[1]])),
        ("l3.shp", &raw_shp(4, 4, &[&dots[2]])),
        ("l4.shp", &raw_shp(4, 4, &[&dots[3]])),
        ("l1d.shp", &raw_shp(4, 4, &[&dots[4]])),
        ("l2d.shp", &raw_shp(4, 4, &[&dots[5]])),
        ("lamp.shp", &raw_shp(4, 4, &[&dots[6]])),
    ]);
    let art_ini = Ini::parse(
        b"[GAREFN]\nShadow=no\nIdleAnim=LAMP\n\
              ActiveAnim=L1\nActiveAnimDamaged=L1D\n\
              ActiveAnimTwo=L2\nActiveAnimTwoDamaged=L2D\n\
              ActiveAnimThree=L3\nActiveAnimFour=L4\n\
              [PLANT]\nShadow=no\nIdleAnim=LAMP\n\
              ActiveAnim=L1\nActiveAnimTwo=L2\nActiveAnimThree=L3\nActiveAnimFour=L4\n\
              [L1]\nShadow=no\nLoopCount=-1\nRate=900\n\
              [L2]\nShadow=no\nLoopCount=-1\nRate=900\n\
              [L3]\nShadow=no\nLoopCount=-1\nRate=900\n\
              [L4]\nShadow=no\nLoopCount=-1\nRate=900\n\
              [L1D]\nShadow=no\nLoopCount=-1\nRate=900\n\
              [L2D]\nShadow=no\nLoopCount=-1\nRate=900\n\
              [LAMP]\nShadow=no\nLoopCount=-1\nRate=900\n",
    )
    .unwrap();
    let rules = Ini::parse(
        b"[GAREFN]\nRefinery=yes\nStorage=200\n\
              [PLANT]\nStrength=100\n",
    )
    .unwrap();
    let mut art = test_art_with_palette(rules, art_ini);
    assert_eq!(
        art.building_plan(&lib, "GAREFN").unwrap().refinery,
        Some(200)
    );
    assert_eq!(art.building_plan(&lib, "PLANT").unwrap().refinery, None);

    let lit = |image: &crate::canvas::Image| {
        as_pixels(&image.pixels)
            .iter()
            .enumerate()
            .filter_map(|(i, p)| (p[3] != 0).then_some(i))
            .collect::<Vec<_>>()
    };
    let draw = |art: &mut Art, tid: &str, stored: Option<u32>, damaged: bool| {
        let (image, _, _) = art
            .building_sprite(
                &lib,
                tid,
                0,
                0,
                StructurePose {
                    stored,
                    damage: BuildingDamage {
                        layers: damaged,
                        body: damaged,
                        civilian: false,
                    },
                    ..StructurePose::default()
                },
            )
            .unwrap();
        lit(image)
    };

    // Empty tray (new refinery / ore converted at once): only ActiveAnim.
    assert_eq!(draw(&mut art, "GAREFN", None, false), [0, 6, 8]);
    assert_eq!(draw(&mut art, "GAREFN", Some(0), false), [0, 6, 8]);
    assert_eq!(draw(&mut art, "GAREFN", Some(49), false), [0, 6, 8]);
    assert_eq!(draw(&mut art, "GAREFN", Some(50), false), [1, 6, 8]);
    assert_eq!(draw(&mut art, "GAREFN", Some(100), false), [2, 6, 8]);
    assert_eq!(draw(&mut art, "GAREFN", Some(150), false), [3, 6, 8]);
    // Damaged replacement of the selected stage only.
    assert_eq!(draw(&mut art, "GAREFN", Some(0), true), [4, 6, 8]);
    assert_eq!(draw(&mut art, "GAREFN", Some(50), true), [5, 6, 8]);
    // Non-refinery keeps every ActiveAnim layer.
    assert_eq!(draw(&mut art, "PLANT", None, false), [0, 1, 2, 3, 6, 7]);
}

#[test]
fn normalized_slots_keep_separate_clocks_and_use_the_selected_variant() {
    let px = [1u8; 16];
    let sheet = raw_shp(4, 4, &[px.as_slice(); 16]);
    let (_root, lib) = bib_fixture_lib(&[
        ("plant.shp", &raw_shp(4, 4, &[&px])),
        ("empty.shp", &sheet),
        ("full.shp", &sheet),
        ("lamp.shp", &sheet),
    ]);
    let art_ini = Ini::parse(
        b"[PLANT]\nShadow=no\nIdleAnim=LAMP\nIdleAnimDamaged=DIM\n\
              ActiveAnim=EMPTY\nActiveAnimDamaged=EMPTYD\n\
              ActiveAnimTwo=FULL\nActiveAnimTwoDamaged=FULLD\nActiveAnimTwoGarrisoned=PAINT\n\
              [EMPTY]\nNormalized=yes\nRate=220\nStart=1\nLoopStart=1\nLoopEnd=8\n\
              [EMPTYD]\nImage=EMPTY\nNormalized=yes\nStart=9\nLoopStart=9\nLoopEnd=16\n\
              [FULL]\nNormalized=yes\nRate=220\nStart=1\nLoopStart=1\nLoopEnd=8\n\
              [FULLD]\nImage=FULL\nNormalized=yes\nStart=9\nLoopStart=9\nLoopEnd=16\n\
              [PAINT]\nImage=FULL\nNormalized=no\nStart=9\nLoopStart=9\nLoopEnd=16\n\
              [LAMP]\nNormalized=yes\nRate=175\nStart=0\nLoopStart=0\nLoopEnd=5\n\
              [DIM]\nImage=LAMP\nNormalized=yes\nStart=6\nLoopStart=6\nLoopEnd=10\n",
    )
    .unwrap();
    let mut art = test_art_with_palette(Ini::parse(b"[PLANT]\n").unwrap(), art_ini);
    let plan = art.building_plan(&lib, "PLANT").unwrap();
    let frames = |tick, loaded, elapsed, damaged| {
        let clock = OverlayClock {
            tick,
            speed: 4,
            head: None,
            servicing: false,
            absorber: Some((loaded, elapsed)),
            housing: None,
            tray: None,
            steps: None,
        };
        plan.overlays
            .iter()
            .filter_map(|layer| {
                let variant = overlay_variant(layer, damaged);
                clock.frame(layer, variant).map(|frame| (layer.key, frame))
            })
            .collect::<Vec<_>>()
    };
    // Seven fluid frames at five ticks each. The lamp advances every thirteen.
    assert_eq!(
        frames(4, false, None, false),
        [("IdleAnim", 0), ("ActiveAnim", 1)]
    );
    assert_eq!(
        frames(5, false, None, false),
        [("IdleAnim", 0), ("ActiveAnim", 2)]
    );
    assert_eq!(
        frames(75, false, None, false),
        [("IdleAnim", 0), ("ActiveAnim", 2)]
    );
    assert_eq!(
        frames(105, false, None, false),
        [("IdleAnim", 3), ("ActiveAnim", 1)]
    );
    assert_eq!(
        frames(140, true, Some(0), false),
        [("IdleAnim", 0), ("ActiveAnimTwo", 1)]
    );
    assert_eq!(
        frames(142, true, Some(4), false),
        [("IdleAnim", 0), ("ActiveAnimTwo", 1)]
    );
    assert_eq!(
        frames(143, true, Some(5), false),
        [("IdleAnim", 1), ("ActiveAnimTwo", 2)]
    );
    assert_eq!(
        frames(187, true, Some(47), false),
        [("IdleAnim", 4), ("ActiveAnimTwo", 3)]
    );
    // A damaged replacement has its own rate and cels. The independent
    // lamp keeps its original age.
    assert_eq!(
        frames(200, true, Some(60), true),
        [("IdleAnim", 9), ("ActiveAnimTwo", 14)]
    );
    assert_eq!(
        frames(309, false, Some(0), true),
        [("IdleAnim", 9), ("ActiveAnim", 9)]
    );
    // Only the selected animation decides whether its delay follows the speed.
    let full = plan
        .overlays
        .iter()
        .find(|layer| layer.key == "ActiveAnimTwo")
        .unwrap();
    assert_eq!(overlay_draw_variant(full, true, false).interval(4), 5);
    assert_eq!(overlay_draw_variant(full, false, true).interval(4), 4);
    assert_eq!(overlay_draw_variant(full, true, true).shp, "full.shp");
}

#[test]
fn independent_heads_share_cached_frames_and_replace_only_the_active_layer() {
    use PrismHead::{Charging, Rotating};
    let dots: Vec<_> = (0..7)
        .map(|i| {
            let mut frame = [0u8; 16];
            frame[i] = 1;
            frame
        })
        .collect();
    let (_root, lib) = bib_fixture_lib(&[
        ("tower.shp", &raw_shp(4, 4, &[&dots[6]])),
        ("spin.shp", &raw_shp(4, 4, &[&dots[0], &dots[1]])),
        ("charge.shp", &raw_shp(4, 4, &[&dots[2], &dots[3]])),
        ("lamp.shp", &raw_shp(4, 4, &[&dots[4], &dots[5]])),
    ]);
    let art_ini = Ini::parse(
        b"[TOWER]\nShadow=no\nActiveAnim=SPIN\nSpecialAnim=CHARGE\nActiveAnimTwo=LAMP\n\
              [SPIN]\nShadow=no\nLoopCount=-1\nRate=200\n\
              [CHARGE]\nShadow=no\nRate=300\n\
              [LAMP]\nShadow=no\nLoopCount=-1\nRate=900\n",
    )
    .unwrap();
    let mut art = test_art_with_palette(Ini::parse(b"[TOWER]\n").unwrap(), art_ini);
    let mut draw = |tick, phase| {
        let (image, _, _) = art
            .building_sprite(
                &lib,
                "TOWER",
                0,
                tick,
                StructurePose {
                    head: Some(phase),
                    ..StructurePose::default()
                },
            )
            .unwrap();
        let dots = as_pixels(&image.pixels)
            .iter()
            .enumerate()
            .filter_map(|(index, p)| (p[3] != 0).then_some(index))
            .collect::<Vec<_>>();
        (dots, art.cache.len())
    };
    let first = draw(94, Rotating(0));
    assert_eq!(first.0, [0, 4, 6]);
    assert_eq!(draw(94, Rotating(3)).0, [0, 4, 6]);
    assert_eq!(draw(94, Rotating(4)).0, [1, 4, 6]);
    assert_eq!(draw(94, Charging(0)).0, [2, 4, 6]);
    let charged = draw(94, Charging(3));
    assert_eq!(charged.0, [3, 4, 6]);
    assert_eq!(draw(96, Charging(4)), charged);
    assert_eq!(draw(96, Rotating(0)), (first.0, charged.1));
    assert_eq!(draw(95, Rotating(0)).0, [0, 5, 6]);
}

#[test]
fn turret_sheet_uses_bearing_offsets_and_construction_visibility() {
    let mut north = [0u8; 16];
    let mut west = north;
    north[1] = 1;
    west[4] = 1;
    let (_root, lib) = bib_fixture_lib(&[
        ("tower.shp", &raw_shp(4, 4, &[&[1; 16]])),
        ("mount.shp", &raw_shp(4, 4, &[&north, &west, &north, &west])),
    ]);
    let rules =
        Ini::parse(b"[TOWER]\nTurret=yes\nTurretAnim=HEAD\nTurretAnimX=5\nTurretAnimY=-3\n")
            .unwrap();
    let ini = Ini::parse(b"[TOWER]\nShadow=no\n[HEAD]\nImage=MOUNT\nShadow=no\n").unwrap();
    let mut art = test_art_with_palette(rules, ini);
    let mut draw = |yaw, buildup| {
        let (img, x, y) = art
            .building_sprite(
                &lib,
                "TOWER",
                0,
                8,
                StructurePose {
                    buildup,
                    mount: Some((1, yaw, 0)),
                    ..StructurePose::default()
                },
            )
            .unwrap();
        (img.clone(), x, y)
    };
    let (n, x, y) = draw(0, None);
    assert_eq!((n.w, n.h, x, y), (9, 7, -2, -5 - BUILDING_TOP_DY));
    assert_eq!(n.pixels[6 * 4 + 3], 255);
    let (w, _, _) = draw(90 * 32, None);
    assert_eq!(w.pixels[6 * 4 + 3], 0);
    assert_eq!(w.pixels[(w.w + 5) * 4 + 3], 255);
    assert_eq!(draw(360 * 32, None).0, n);
    let (building, _, _) = draw(0, Some((1, 4)));
    assert_eq!((building.w, building.h), (4, 4));
}

#[test]
fn turret_recoil_follows_each_part_and_recovers_without_a_residual_shift() {
    let rules = Ini::parse(
        b"[Tower]\nTurretTravel=0\nBarrelTravel=8\nBarrelCompressFrames=3\nBarrelHoldFrames=3\nBarrelRecoverFrames=40\n",
    ).unwrap();
    let barrel = Stroke::read(&rules, "Tower", "Barrel");
    let turret = Stroke::read(&rules, "Tower", "Turret");
    assert_eq!(barrel.duration(), 46);
    assert_eq!(turret.duration(), 0);
    assert_eq!(turret.shift(0), 0);
    assert_eq!(
        [0, 1, 2, 5, 25, 45, 46].map(|age| barrel.shift(age)),
        [3, 5, 8, 8, 4, 0, 0]
    );
    assert_eq!(
        Stroke {
            travel: 3,
            hold: 2,
            ..Default::default()
        }
        .shift(2),
        0
    );
}

#[test]
fn turret_normal_codes_survive_compositing_and_clear_under_a_sheet() {
    let mut image = Image::new(2, 1, vec![0; 8]);
    let model = Image::new(2, 1, vec![255; 8]).with_normals(vec![81, 109]);
    blit_image(&mut image, &model, 0, 0, false);
    assert_eq!(image, model);
    blit_image(&mut image, &Image::new(1, 1, vec![255; 4]), 1, 0, false);
    assert_eq!(
        image,
        Image::new(2, 1, vec![255; 8]).with_normals(vec![81, 0])
    );
}

/// A single off-axis point in an otherwise empty model.
fn point_model(x: f32) -> Vec<u8> {
    let body = [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1];
    let mut data = vec![0; 16];
    for field in [1, 1, 1, body.len() as u32] {
        push_u32(&mut data, field);
    }
    data.resize(data.len() + 2 + 768 + 28, 0);
    data.extend_from_slice(&body);
    for field in [0, 4, 8] {
        push_u32(&mut data, field);
    }
    for component in [
        1.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        x,
        0.0,
        12.0,
        x + 1.0,
        1.0,
        13.0,
    ] {
        data.extend_from_slice(&component.to_le_bytes());
    }
    data.extend_from_slice(&[1, 1, 1, 2]);
    data
}

#[test]
fn turret_and_barrel_rotate_together_without_extra_shadow_or_geometry_loads() {
    let (_root, lib) = bib_fixture_lib(&[
        ("tower.shp", &raw_shp(4, 4, &[&[1; 16]])),
        ("top1Tur.vxl", &point_model(6.0)),
        ("top1Barl.vxl", &point_model(21.0)),
    ]);
    let rules = Ini::parse(
        b"[TOWER]\nTurret=yes\nTurretAnim=TOP1TUR\nTurretAnimIsVoxel=yes\nTurretAnimX=-4\nTurretAnimY=3\n",
    ).unwrap();
    let mut art = test_art_with_palette(rules, Ini::parse(b"[TOWER]\nShadow=no\n").unwrap());
    let plan = art.building_plan(&lib, "TOWER").unwrap();
    let turret = plan.turret.as_ref().unwrap();
    let paint = art.paint(0);
    let north = turret
        .blit(&mut art, &lib, paint, turret.pose(0, 0, [0; 2]))
        .unwrap();
    let bytes = art.resident_vxl_kit_bytes();
    assert!(bytes > 0);
    let kit = plan.turret_kit().unwrap();
    assert_eq!(kit.borrow().as_ref().unwrap().parts.len(), 2);
    assert!(
        as_pixels(&north.image.pixels)
            .iter()
            .all(|p| p[3] == 0 || p[3] == 255)
    );
    let south = turret
        .blit(&mut art, &lib, paint, turret.pose(180 * 32, 0, [0; 2]))
        .unwrap();
    assert_eq!(art.resident_vxl_kit_bytes(), bytes);
    assert!(north.ox > south.ox && north.oy < south.oy);
    assert!(north.oy < -BUILDING_TOP_DY);
    let (image, _, _) = art
        .building_sprite(
            &lib,
            "TOWER",
            0,
            0,
            StructurePose {
                mount: Some((1, 0, 0)),
                ..StructurePose::default()
            },
        )
        .unwrap();
    assert!(image.storage_bytes() > image.pixels.len());
    assert!(image.w > 4 && image.h > 4);
}

#[test]
#[ignore = "requires a local game data directory in RERA21_ASSETS"]
fn mounted_defense_turrets_change_the_composite_at_distinct_bearings() {
    let path = PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
    let lib = Library::open(&[path], "yuri").unwrap();
    let rules = super::super::load_ini_chain(&lib, lib.rules_ini_names());
    let mut art = Art::new(&lib, "yuri", "temperate", rules);
    for id in ["NASAM", "GTGCAN", "NAFLAK", "YAGGUN"] {
        let plan = art
            .building_plan(&lib, id)
            .unwrap_or_else(|| panic!("{id} body"));
        let kit = plan.turret_kit().unwrap_or_else(|| panic!("{id} mount"));
        let mut draw = |yaw| {
            let (image, x, y) = art
                .building_sprite(
                    &lib,
                    id,
                    0,
                    0,
                    StructurePose {
                        mount: Some((1, yaw, 0)),
                        ..StructurePose::default()
                    },
                )
                .unwrap();
            (image.clone(), x, y)
        };
        let first = draw(0);
        let second = draw(90 * 32);
        assert!(first != second, "{id} did not turn");
        assert!(
            first.0.storage_bytes() > first.0.pixels.len(),
            "{id} material"
        );
        if id == "GTGCAN" {
            art.note_recoil(&lib, 1, id, 10);
            let mut draw_at = |unit, tick| {
                let (img, x, y) = art
                    .building_sprite(
                        &lib,
                        id,
                        0,
                        tick,
                        StructurePose {
                            mount: Some((unit, 0, tick)),
                            ..StructurePose::default()
                        },
                    )
                    .unwrap();
                (img.clone(), x, y)
            };
            assert_ne!(draw_at(1, 12), first);
            assert_eq!(draw_at(2, 12), first, "other emplacement");
            assert_eq!(draw_at(1, 56), first, "recovered");
            art.expire_recoil(56);
            assert!(art.recoil.0.is_empty());
        }
        let loaded = kit.borrow();
        let parts = &loaded.as_ref().unwrap().parts;
        assert!(!parts.is_empty(), "{id} geometry");
        eprintln!(
            "{id} parts {} HVA {}",
            parts.len(),
            parts.iter().filter(|p| p.hva.is_some()).count()
        );
    }
}

#[test]
fn building_plan_propagates_use_normal_light_into_composite() {
    use crate::canvas::Canvas;

    let body = [1u8; 16];
    let mut glow = [0u8; 16];
    glow[0] = 1;
    glow[1] = 1;
    glow[2] = 1;
    glow[3] = 1;
    let (_root, lib) = bib_fixture_lib(&[
        ("hut.shp", &raw_shp(4, 4, &[&body])),
        ("glow.shp", &raw_shp(4, 4, &[&glow])),
    ]);
    let rules = Ini::parse(b"[HUT]\nImage=HUT\n").unwrap();
    let art_ini = Ini::parse(
        b"[HUT]\nImage=HUT\nFoundation=1x1\nShadow=no\n\
ActiveAnim=GLOW\n\
[GLOW]\nImage=GLOW\nLoopEnd=1\nRate=900\nShadow=no\nUseNormalLight=yes\n",
    )
    .unwrap();
    let mut art = test_art_with_palette(rules, art_ini);
    let plan = art.building_plan(&lib, "HUT").expect("plan");
    assert_eq!(plan.overlays.len(), 1);
    assert!(
        plan.overlays[0].normal.normal_light,
        "ActiveAnim art yes must reach the overlay variant"
    );

    let (img, _, _) = art
        .building_sprite(&lib, "HUT", 0, 0, StructurePose::default())
        .expect("sprite");
    assert!(
        img.storage_bytes() > img.pixels.len(),
        "composited glow pixels must allocate an unlit material plane"
    );

    // Body+glow share opaque cells; after composite the glow RGB is the visible top.
    let authored = as_pixels(&img.pixels)
        .iter()
        .find(|p| p[3] == 255)
        .map(|p| [p[0], p[1], p[2], p[3]])
        .expect("opaque composite pixel");
    let mut c = Canvas::new();
    c.clear([0, 0, 0, 255]);
    // Darken so unlit pixels keep authored RGB while lit body would shift.
    c.blit_gain(img, 0, 0, [2048u32; 3]);
    let kept = as_pixels(&c.pixels)
        .iter()
        .find(|p| p[0] == authored[0] && p[1] == authored[1] && p[2] == authored[2])
        .expect("unlit glow keeps authored palette RGB under gain");
    assert_eq!(kept, &authored);
}

#[test]
fn ground_attachments_keep_insertion_order_when_retained_keys_tie() {
    let part = |marker, inserted, retained| LayerBlit {
        image: Image::new(1, 1, vec![255; 4]),
        ox: marker,
        oy: 0,
        animation: Some(Attachment {
            z_adjust: 0,
            ground: Some(GroundOrder { inserted, retained }),
        }),
        normal_light: false,
    };
    let mut layers = [
        part(1, 0, 40),
        part(2, 0, 40),
        part(3, 40, 40),
        part(4, 40, -1),
        part(5, 0, 80),
    ];
    order_attachments(&mut layers);
    assert_eq!(layers.map(|p| p.ox), [4, 2, 1, 3, 5]);
}

#[test]
fn layer_specs_preset_idle_and_active_stack_with_offsets() {
    let art = Ini::parse(
        b"[DOCK]\nIdleAnim=mockidle\nActiveAnimThree=mockcrane\n\
              ActiveAnimThreeX=4\nActiveAnimThreeY=-8\nActiveAnimThreeZAdjust=-19\nActiveAnimThreeYSort=17\nActiveAnimFour=none\n\
              ActiveAnimThreeDamaged=mockcrane_d\n\
              ActiveAnimThreeGarrisoned=mockcrane_g\n\
              ActiveAnimThreePowered=yes\nActiveAnimThreePoweredLight=yes\n\
              IdleAnimPowered=no\n",
    )
    .unwrap();
    let specs = layer_specs(art.section("DOCK"));
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[0].key, "IdleAnim");
    assert_eq!(specs[0].name, "mockidle");
    assert_eq!(specs[0].outage, Outage::Ignore);
    assert_eq!(specs[1].key, "ActiveAnimThree");
    assert_eq!(specs[1].name, "mockcrane");
    assert_eq!(specs[1].damaged, "mockcrane_d");
    assert_eq!(specs[1].garrisoned, "mockcrane_g");
    assert_eq!(specs[1].x, 4);
    assert_eq!(specs[1].y, -8);
    assert_eq!(specs[0].z_adjust, 0);
    assert_eq!(specs[1].z_adjust, -19);
    assert_eq!(specs[0].y_sort, 0);
    assert_eq!(specs[1].y_sort, 17);
    // Both flags are set. The first one decides.
    assert_eq!(specs[1].outage, Outage::Hold);
}

#[test]
fn shared_sheet_keeps_the_selected_damage_sequence() {
    let art = Ini::parse(
        b"[PLANT_D]\nImage=PLANT_A\nStart=19\nLoopStart=19\nLoopEnd=37\nRate=300\n\
              [PLANT_A]\nImage=PLANT_A\nStart=0\nLoopStart=0\nLoopEnd=18\nRate=150\nShadow=yes\n",
    )
    .unwrap();
    let damaged = resolve_anim_art_config(&art, "PLANT_D", false);
    let normal = resolve_anim_art_config(&art, "PLANT_A", false);
    assert_eq!(damaged.image_stem, normal.image_stem);
    assert!(damaged.has_shadow);
    assert_eq!((damaged.start, damaged.rate), (Some(19), 300));
    let healthy = resolve_anim_frame_range(&normal, 38);
    let hit = resolve_anim_frame_range(&damaged, 38);
    for tick in 0..120 {
        assert!((0..18).contains(&anim_frame(healthy, tick)));
        assert!((19..37).contains(&anim_frame(hit, tick)));
    }
}

#[test]
fn oil_well_style_rates_from_anim_sections() {
    let art = Ini::parse(
        b"[CAOILD_A]\nLoopCount=-1\nRate=220\nShadow=yes\n\
              [CAOILD_F]\nLoopCount=-1\nRate=300\n",
    )
    .unwrap();
    let a = resolve_anim_art_config(&art, "CAOILD_A", false);
    let f = resolve_anim_art_config(&art, "CAOILD_F", false);
    assert_eq!(a.rate, 220);
    assert!(a.has_shadow);
    assert_eq!(a.loop_count, -1);
    assert_eq!(f.rate, 300);
    assert!(!f.has_shadow);
    // 32-frame / 16-frame loops stay in range under those rates
    assert_eq!(anim_frame(timing(0, 32, a.rate, false, -1), 0), 0);
    assert!(anim_frame(timing(0, 32, a.rate, false, -1), 900) < 32);
    assert!(anim_frame(timing(0, 16, f.rate, false, -1), 900) < 16);
}

#[test]
fn loop_end_is_a_frame_and_end_counts_from_the_start() {
    let mut cfg = AnimArtConfig {
        image_stem: "x".into(),
        use_theater: false,
        has_shadow: false,
        start: Some(0),
        end: Some(9),
        loop_start: Some(0),
        loop_end: Some(58),
        rate: DEFAULT_RATE,
        reverse: false,
        loop_count: -1,
        use_normal_light: false,
    };
    let r = resolve_anim_frame_range(&cfg, 58);
    assert_eq!(r.start, 0);
    assert_eq!(r.count, 58); // LoopEnd 58 exclusive → last index 57 → 58 frames
    cfg.loop_start = None;
    cfg.loop_end = None;
    for (start, end, frames, count) in [
        (0, 10, 84, 10),
        (2, 4, 10, 4),
        (50, 22, 100, 22),
        (15, 29, 30, 15),
    ] {
        cfg.start = Some(start);
        cfg.end = Some(end);
        let once = resolve_anim_frame_range(&cfg, frames);
        assert_eq!(
            (once.start, once.count),
            (start as usize, count),
            "{start} {end}"
        );
    }
}

#[test]
fn light_grey_hsv_not_purple_or_red() {
    let rules = Ini::parse(b"[Colors]\nLightGrey=0,0,240\n").unwrap();
    assert_eq!(light_grey_rgb(&rules), [240, 240, 240]);
    assert_eq!(hsv_to_rgb("0,0,240"), Some([240, 240, 240]));
    let missing = Ini::parse(b"").unwrap();
    assert_eq!(light_grey_rgb(&missing), DEFAULT_NEUTRAL);
    // Must not be the old purple / enemy red defaults
    assert_ne!(light_grey_rgb(&rules), [164, 68, 212]);
    assert_ne!(light_grey_rgb(&rules), [252, 0, 0]);
}

#[test]
fn building_anchor_matches_shared_offset() {
    let (ox, oy) = super::super::building_sprite_offset(40, 48);
    assert_eq!(ox, -20);
    assert_eq!(oy, -24 - BUILDING_TOP_DY);
}

fn sample_plan(rate: u32, count: usize) -> BuildingPlan {
    BuildingPlan {
        turret: None,
        depth: depth::Profile::default(),
        palette: BodyPalette::Unit,
        body_shp: "body.shp".into(),
        body_shadow: 0,
        body_frames: 2,
        gate_stages: 9,
        bib: None,
        buildup: Some(AnimVariant {
            ground_sort: None,
            shp: "mk.shp".into(),
            shadow_start: 0,
            lead: 0,
            start: 0,
            count: 10,
            rate: DEFAULT_RATE,
            reverse: false,
            loop_count: 1,
            normalized: false,
            normal_light: false,
        }),
        production: None,
        special: None,
        working: None,
        retract: None,
        retract_rear: None,
        door: None,
        roof: None,
        overlays: vec![OverlayLayer {
            z_adjust: 0,
            y_sort: 0,
            key: "IdleAnim",
            x: 0,
            y: 0,
            normal: AnimVariant {
                ground_sort: None,
                shp: "idle.shp".into(),
                shadow_start: 0,
                lead: 0,
                start: 0,
                count,
                rate,
                reverse: false,
                loop_count: -1,
                normalized: false,
                normal_light: false,
            },
            damaged: None,
            garrisoned: None,
            outage: Outage::Hold,
            blackout: false,
        }],
        supply: Supply::Constant,
        blackout: false,
        absorbs: false,
        refinery: None,
    }
}

fn sample_door_layers(rate: u32, count: usize) -> FactoryDoorLayers {
    FactoryDoorLayers {
        under: OverlayLayer {
            z_adjust: 0,
            y_sort: 0,
            key: "UnderDoorAnim",
            x: -2,
            y: 1,
            normal: AnimVariant {
                ground_sort: None,
                shp: "under.shp".into(),
                shadow_start: 0,
                lead: 0,
                start: 0,
                count,
                rate,
                reverse: false,
                loop_count: -1,
                normalized: false,
                normal_light: false,
            },
            damaged: Some(AnimVariant {
                ground_sort: None,
                shp: "under_d.shp".into(),
                shadow_start: 0,
                lead: 0,
                start: 0,
                count,
                rate,
                reverse: false,
                loop_count: -1,
                normalized: false,
                normal_light: false,
            }),
            garrisoned: None,
            outage: Outage::Hold,
            blackout: false,
        },
        deploying: OverlayLayer {
            z_adjust: 0,
            y_sort: 0,
            key: "DeployingAnim",
            x: 3,
            y: -4,
            normal: AnimVariant {
                ground_sort: None,
                shp: "deploy.shp".into(),
                shadow_start: 0,
                lead: 0,
                start: 0,
                count,
                rate,
                reverse: false,
                loop_count: -1,
                normalized: false,
                normal_light: false,
            },
            damaged: Some(AnimVariant {
                ground_sort: None,
                shp: "deploy_d.shp".into(),
                shadow_start: 0,
                lead: 0,
                start: 0,
                count,
                rate,
                reverse: false,
                loop_count: -1,
                normalized: false,
                normal_light: false,
            }),
            garrisoned: None,
            outage: Outage::Hold,
            blackout: false,
        },
    }
}

fn sample_plan_with_production(rate: u32, count: usize, loop_count: i32) -> BuildingPlan {
    let mut plan = sample_plan(DEFAULT_RATE, 4);
    plan.production = Some(OverlayLayer {
        z_adjust: 0,
        y_sort: 0,
        key: "ProductionAnim",
        x: 0,
        y: 0,
        normal: AnimVariant {
            ground_sort: None,
            shp: "prod.shp".into(),
            shadow_start: 0,
            lead: 0,
            start: 0,
            count,
            rate,
            reverse: false,
            loop_count,
            normalized: false,
            normal_light: false,
        },
        damaged: None,
        garrisoned: None,
        outage: Outage::Hold,
        blackout: false,
    });
    // Active stays while production replaces Idle.
    plan.overlays.push(OverlayLayer {
        z_adjust: 0,
        y_sort: 0,
        key: "ActiveAnim",
        x: 1,
        y: -2,
        normal: AnimVariant {
            ground_sort: None,
            shp: "active.shp".into(),
            shadow_start: 0,
            lead: 0,
            start: 0,
            count: 2,
            rate: DEFAULT_RATE,
            reverse: false,
            loop_count: -1,
            normalized: false,
            normal_light: false,
        },
        damaged: None,
        garrisoned: None,
        outage: Outage::Hold,
        blackout: false,
    });
    plan
}

#[test]
fn building_cache_key_reuses_when_tick_keeps_same_frame() {
    // rate 450 → half speed: ticks 0 and 1 share visible frame 0.
    let plan = sample_plan(450, 4);
    let a = building_cache_key("GAPOWR", 0, 0, &StructurePose::default(), &plan);
    let b = building_cache_key("GAPOWR", 0, 1, &StructurePose::default(), &plan);
    assert_eq!(a, b);
    assert!(a.contains("IdleAnim:0"));
    // Tick 2 advances the idle frame → new key.
    let c = building_cache_key("GAPOWR", 0, 2, &StructurePose::default(), &plan);
    assert_ne!(a, c);
    assert!(c.contains("IdleAnim:1"));
    // rate 0 freezes: distant ticks must still share one key (raw tick not keyed).
    let frozen = sample_plan(0, 4);
    let t0 = building_cache_key("GAPOWR", 0, 0, &StructurePose::default(), &frozen);
    let t_far = building_cache_key("GAPOWR", 0, 99_999, &StructurePose::default(), &frozen);
    assert_eq!(t0, t_far);
    assert!(!t0.contains("99999"));
    assert!(!t0.contains("99_999"));
}

#[test]
fn scenario_construction_caches_only_visible_looping_layers() {
    let mut plan = sample_plan(DEFAULT_RATE, 4);
    for key in ["ActiveAnim", "ActiveAnimFour", "SuperAnim"] {
        let mut layer = plan.overlays[0].clone();
        layer.key = key;
        plan.overlays.push(layer);
    }
    let key = |tick, initial_layers| {
        building_cache_key(
            "SITE",
            0,
            tick,
            &StructurePose {
                buildup: Some((0, 100)),
                initial_layers,
                ..Default::default()
            },
            &plan,
        )
    };
    assert_eq!(key(0, false), key(1, false));
    let start = key(0, true);
    assert_ne!(key(0, false), start);
    assert!(start.contains("|IdleAnim:0|ActiveAnim:0|ActiveAnimFour:0"));
    assert!(!start.contains("SuperAnim"));
    assert_ne!(start, key(1, true));
    assert_eq!(start, key(4, true));
}

#[test]
fn building_cache_key_updates_for_damage_side_and_buildup() {
    let plan = sample_plan(DEFAULT_RATE, 4);
    let ready = building_cache_key("GACNST", 0, 5, &StructurePose::default(), &plan);
    let dmg = building_cache_key(
        "GACNST",
        0,
        5,
        &StructurePose {
            damage: BuildingDamage::resolve(1, 5, (0.5, 0.25), || None),
            ..StructurePose::default()
        },
        &plan,
    );
    let other_side = building_cache_key("GACNST", 1, 5, &StructurePose::default(), &plan);
    assert_ne!(ready, dmg);
    assert_ne!(ready, other_side);
    assert!(dmg.contains("|body:1"));
    assert!(ready.contains("|body:0"));

    let u0 = building_cache_key(
        "GACNST",
        0,
        0,
        &StructurePose {
            buildup: Some((0, 100)),
            ..StructurePose::default()
        },
        &plan,
    );
    let u0_again = building_cache_key(
        "GACNST",
        0,
        99,
        &StructurePose {
            buildup: Some((5, 100)),
            ..StructurePose::default()
        },
        &plan,
    );
    // elapsed 0 and 5 with 10 frames / total 100 → both frame 0; tick ignored in buildup.
    assert_eq!(u0, u0_again);
    assert!(u0.contains("|u0"));
    let u5 = building_cache_key(
        "GACNST",
        0,
        0,
        &StructurePose {
            buildup: Some((50, 100)),
            ..StructurePose::default()
        },
        &plan,
    );
    assert_ne!(u0, u5);
    assert!(u5.contains("|u5"));
}

#[test]
fn normalized_production_releases_idle_at_the_end_of_the_authored_clip() {
    let mut plan = sample_plan_with_production(200, 41, 1);
    plan.production.as_mut().unwrap().normal.normalized = true;
    let frame = |age, speed| playing_production_frame(&plan, false, Some(age), speed);
    assert_eq!(frame(0, 3), Some(0));
    assert_eq!(frame(15, 3), Some(3));
    assert_eq!(frame(165, 3), Some(40));
    assert_eq!(frame(166, 3), None);
    assert_eq!(frame(166, 4), Some(32));
    assert_eq!(frame(207, 4), None);
}

#[test]
fn production_frame_starts_at_zero_and_advances_by_rate() {
    // Rate 200 → steps = elapsed*200/900; frame 0 until elapsed >= 5.
    let t = timing(0, 20, 200, false, 1);
    assert_eq!(production_frame(t, 0), Some(0));
    assert_eq!(production_frame(t, 4), Some(0));
    assert_eq!(production_frame(t, 5), Some(1));
    // LoopEnd-exclusive counts: 20 / 21 / 18 frames with LoopCount=1 Rate=200.
    assert_eq!(
        resolve_anim_frame_range(
            &AnimArtConfig {
                image_stem: "p".into(),
                use_theater: false,
                has_shadow: true,
                start: None,
                end: None,
                loop_start: Some(0),
                loop_end: Some(20),
                rate: 200,
                reverse: false,
                loop_count: 1,
                use_normal_light: false,
            },
            40
        )
        .count,
        20
    );
    assert_eq!(
        resolve_anim_frame_range(
            &AnimArtConfig {
                image_stem: "p".into(),
                use_theater: false,
                has_shadow: true,
                start: None,
                end: None,
                loop_start: Some(0),
                loop_end: Some(21),
                rate: 200,
                reverse: false,
                loop_count: 1,
                use_normal_light: false,
            },
            42
        )
        .count,
        21
    );
    assert_eq!(
        resolve_anim_frame_range(
            &AnimArtConfig {
                image_stem: "p".into(),
                use_theater: false,
                has_shadow: true,
                start: None,
                end: None,
                loop_start: Some(0),
                loop_end: Some(18),
                rate: 200,
                reverse: false,
                loop_count: 1,
                use_normal_light: false,
            },
            36
        )
        .count,
        18
    );
}

#[test]
fn production_frame_hides_after_finite_loop_not_last_frame() {
    // 20 frames × LoopCount=1 × Rate=200 → done when steps >= 20 (elapsed >= 90).
    let t = timing(0, 20, 200, false, 1);
    assert_eq!(production_frame(t, 89), Some(19));
    assert_eq!(production_frame(t, 90), None);
    assert_eq!(production_frame(t, 200), None);
    // Holding last frame would be wrong — Idle must resume.
    assert_ne!(production_frame(t, 90), Some(19));
}

#[test]
fn building_cache_key_reuses_production_frame_and_restores_idle() {
    let plan = sample_plan_with_production(200, 20, 1);
    // elapsed 0 and 4 share production frame 0; raw elapsed not in key.
    let a = building_cache_key(
        "YARD",
        0,
        10,
        &StructurePose {
            delivery: Some(0),
            ..StructurePose::default()
        },
        &plan,
    );
    let b = building_cache_key(
        "YARD",
        0,
        10,
        &StructurePose {
            delivery: Some(4),
            ..StructurePose::default()
        },
        &plan,
    );
    assert_eq!(a, b);
    assert!(a.contains("ProductionAnim:0"));
    assert!(!a.contains("IdleAnim:"));
    assert!(a.contains("ActiveAnim:"));
    // Frame advance changes key once.
    let c = building_cache_key(
        "YARD",
        0,
        10,
        &StructurePose {
            delivery: Some(5),
            ..StructurePose::default()
        },
        &plan,
    );
    assert_ne!(a, c);
    assert!(c.contains("ProductionAnim:1"));
    // Finished delivery → Idle path (no ProductionAnim segment).
    let done = building_cache_key(
        "YARD",
        0,
        10,
        &StructurePose {
            delivery: Some(90),
            ..StructurePose::default()
        },
        &plan,
    );
    let idle = building_cache_key("YARD", 0, 10, &StructurePose::default(), &plan);
    assert_eq!(done, idle);
    assert!(done.contains("IdleAnim:"));
    assert!(!done.contains("ProductionAnim:"));
}

#[test]
fn building_cache_key_no_delivery_falls_back_to_idle() {
    let plan = sample_plan_with_production(200, 20, 1);
    let none = building_cache_key("YARD", 0, 3, &StructurePose::default(), &plan);
    assert!(none.contains("IdleAnim:"));
    assert!(!none.contains("ProductionAnim:"));
    assert!(none.contains("ActiveAnim:"));
    // Missing production art also ignores delivery elapsed.
    let bare = sample_plan(DEFAULT_RATE, 4);
    let ignored = building_cache_key(
        "YARD",
        0,
        3,
        &StructurePose {
            delivery: Some(0),
            ..StructurePose::default()
        },
        &bare,
    );
    let ready = building_cache_key("YARD", 0, 3, &StructurePose::default(), &bare);
    assert_eq!(ignored, ready);
    assert!(ignored.contains("IdleAnim:"));
}

#[test]
fn occupied_body_frame_separates_empty_occupied_and_civilian_damage() {
    let intact = BuildingDamage::default();
    let hurt = |level| BuildingDamage::resolve(1, 4, (0.5, 0.25), || Some(level));
    assert_eq!(intact.frame(4, false), 0);
    assert_eq!(intact.frame(4, true), 2);
    assert_eq!(intact.frame(2, true), 0);
    assert_eq!(hurt(-1).frame(4, true), 1);
    assert_eq!(hurt(0).frame(4, true), 3);
    assert_eq!(hurt(1).frame(3, true), 0);
    assert_eq!(hurt(1).frame(4, false), 1);
    assert_eq!(hurt(1).frame(1, false), 0);
}

#[test]
fn damaged_overlay_wins_over_garrisoned_in_variant_pick() {
    let layer = OverlayLayer {
        z_adjust: 0,
        y_sort: 0,
        key: "ActiveAnim",
        x: 0,
        y: 0,
        normal: AnimVariant {
            ground_sort: None,
            shp: "n.shp".into(),
            shadow_start: 0,
            lead: 0,
            start: 0,
            count: 2,
            rate: DEFAULT_RATE,
            reverse: false,
            loop_count: -1,
            normalized: false,
            normal_light: false,
        },
        damaged: Some(AnimVariant {
            ground_sort: None,
            shp: "d.shp".into(),
            shadow_start: 0,
            lead: 0,
            start: 0,
            count: 2,
            rate: DEFAULT_RATE,
            reverse: false,
            loop_count: -1,
            normalized: false,
            normal_light: false,
        }),
        garrisoned: Some(AnimVariant {
            ground_sort: None,
            shp: "g.shp".into(),
            shadow_start: 0,
            lead: 0,
            start: 0,
            count: 2,
            rate: DEFAULT_RATE,
            reverse: false,
            loop_count: -1,
            normalized: false,
            normal_light: false,
        }),
        outage: Outage::Hold,
        blackout: false,
    };
    assert_eq!(overlay_draw_variant(&layer, true, true).shp, "d.shp");
    assert_eq!(overlay_draw_variant(&layer, false, true).shp, "g.shp");
    assert_eq!(overlay_draw_variant(&layer, true, false).shp, "d.shp");
    assert_eq!(overlay_draw_variant(&layer, false, false).shp, "n.shp");
    // Missing garrisoned art keeps the normal sheet.
    let mut bare = layer.clone();
    bare.garrisoned = None;
    assert_eq!(overlay_draw_variant(&bare, false, true).shp, "n.shp");
}

#[test]
fn building_cache_key_tracks_occupied_and_garrisoned_frames() {
    let mut plan = sample_plan(DEFAULT_RATE, 4);
    plan.body_frames = 4;
    plan.overlays[0].garrisoned = Some(AnimVariant {
        ground_sort: None,
        shp: "idle_g.shp".into(),
        shadow_start: 0,
        lead: 0,
        start: 0,
        count: 4,
        rate: DEFAULT_RATE,
        reverse: false,
        loop_count: -1,
        normalized: false,
        normal_light: false,
    });
    let empty = building_cache_key("HUT", 0, 3, &StructurePose::default(), &plan);
    let occ = building_cache_key(
        "HUT",
        0,
        3,
        &StructurePose {
            occupied: true,
            ..StructurePose::default()
        },
        &plan,
    );
    assert_ne!(empty, occ);
    assert!(empty.contains("|body:0"));
    assert!(occ.contains("|body:2"));
    assert!(empty.contains("|0|0|")); // damaged|occupied flags
    assert!(occ.contains("|0|1|"));
}

#[test]
fn unpowered_owner_does_not_stop_a_layer_without_a_supply() {
    let plan = sample_plan(DEFAULT_RATE, 8);
    for side in [0, 1, 3] {
        let key = building_cache_key("POLE", side, 5, &StructurePose::default(), &plan);
        assert!(key.contains("IdleAnim:5"), "side {side}");
    }
}

#[test]
fn cel_delay_drops_its_remainder_and_zero_rate_never_advances() {
    let mut variant = sample_plan(250, 15).overlays.remove(0).normal;
    // 900 / 250 holds each cel for three whole ticks.
    let cels: Vec<_> = (0..=46)
        .step_by(3)
        .map(|age| variant.cel(variant.step_at(age, 3)))
        .collect();
    assert_eq!(cels, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 0]);
    assert_eq!(variant.cel(variant.step_at(2, 3)), 0);
    variant.rate = 0;
    assert_eq!(variant.cel(variant.step_at(9_999, 3)), 0);
}

#[test]
fn a_sequence_plays_the_cels_before_its_loop_once() {
    let ini = Ini::parse(
        b"[RISE]\nStart=0\nLoopStart=3\nLoopEnd=5\nLoopCount=-1\n\
              [LATE]\nLoopStart=2\nLoopEnd=4\nLoopCount=-1\n\
              [PLAIN]\nStart=2\nLoopStart=2\nLoopEnd=4\nLoopCount=-1\n",
    )
    .unwrap();
    let px = [1u8; 16];
    let (_root, lib) = bib_fixture_lib(&[
        ("rise.shp", &raw_shp(4, 4, &[px.as_slice(); 6])),
        ("late.shp", &raw_shp(4, 4, &[px.as_slice(); 6])),
        ("plain.shp", &raw_shp(4, 4, &[px.as_slice(); 6])),
    ]);
    let theater = super::super::theater_info("temperate");
    let cels = |name: &str| {
        let v = load_anim_variant(&lib, &ini, &theater, name, false).unwrap();
        (0..7).map(|step| v.cel(v.settle(step))).collect::<Vec<_>>()
    };
    assert_eq!(cels("RISE"), [0, 1, 2, 3, 4, 3, 4]);
    assert_eq!(cels("LATE"), [0, 1, 2, 3, 2, 3, 2]);
    assert_eq!(cels("PLAIN"), [2, 3, 2, 3, 2, 3, 2]);
}

#[test]
fn occupied_and_damaged_layers_survive_buildup_path_in_cache() {
    let plan = sample_plan(DEFAULT_RATE, 4);
    // Buildup keys ignore occupied / overlay pause — progress frame only.
    let u = building_cache_key(
        "HUT",
        3,
        9,
        &StructurePose {
            buildup: Some((20, 100)),
            damage: BuildingDamage::resolve(1, 5, (0.5, 0.25), || Some(-1)),
            occupied: true,
            ..StructurePose::default()
        },
        &plan,
    );
    assert!(
        u.contains("|u2"),
        "10 frames × elapsed 20 / total 100 → frame 2"
    );
    assert!(!u.contains("IdleAnim:"));
    assert!(!u.contains("|body:"));
}

#[test]
fn building_sprite_occupied_and_neutral_draw_and_cache() {
    let body = [1u8; 4 * 4];
    let idle = [2u8; 4 * 4];
    let crane = [3u8; 4 * 4];
    let flag = [4u8; 4 * 4];
    let gar = [5u8; 4 * 4];
    // 4 body + 4 shadow so occupied body frame 2 is in range.
    let (_root, lib) = bib_fixture_lib(&[
        (
            "mockhut.shp",
            &raw_shp(
                4,
                4,
                &[&body, &body, &body, &body, &body, &body, &body, &body],
            ),
        ),
        (
            "mockidle.shp",
            &raw_shp(4, 4, &[&idle, &idle, &idle, &idle]),
        ),
        (
            "mockcrane.shp",
            &raw_shp(4, 4, &[&crane, &crane, &crane, &crane]),
        ),
        (
            "mockflag.shp",
            &raw_shp(4, 4, &[&flag, &flag, &flag, &flag]),
        ),
        ("mockgar.shp", &raw_shp(4, 4, &[&gar, &gar, &gar, &gar])),
    ]);
    let rules = Ini::parse(b"[MOCKHUT]\nImage=MOCKHUT\n").unwrap();
    let art_ini = Ini::parse(
        b"[MOCKHUT]\nFoundation=1x1\nShadow=yes\n\
              IdleAnim=MOCKIDLE\nIdleAnimPowered=no\n\
              IdleAnimGarrisoned=MOCKGAR\n\
              ActiveAnim=MOCKCRANE\n\
              ActiveAnimTwo=MOCKFLAG\nActiveAnimTwoPowered=no\n\
              [MOCKIDLE]\nLoopCount=-1\nRate=900\n\
              [MOCKGAR]\nLoopCount=-1\nRate=900\n\
              [MOCKCRANE]\nLoopCount=-1\nRate=900\nShadow=yes\n\
              [MOCKFLAG]\nLoopCount=-1\nRate=900\n",
    )
    .unwrap();
    let mut art = test_art_with_palette(rules, art_ini);

    let (empty, _, _) = art
        .building_sprite(&lib, "MOCKHUT", 0, 0, StructurePose::default())
        .expect("empty hut");
    assert_eq!(empty.w, 4);
    let before = art.cache.len();
    let _ = art
        .building_sprite(&lib, "MOCKHUT", 0, 0, StructurePose::default())
        .expect("cache hit");
    assert_eq!(art.cache.len(), before);

    let (occ, _, _) = art
        .building_sprite(
            &lib,
            "MOCKHUT",
            0,
            0,
            StructurePose {
                occupied: true,
                ..StructurePose::default()
            },
        )
        .expect("occupied hut");
    assert_eq!(occ.w, 4);
    assert!(
        art.cache.len() > before,
        "occupied composite is a distinct cache entry"
    );

    // Ownership alone changes neither the clock nor the visible layers.
    let plan = art.building_plan(&lib, "MOCKHUT").unwrap();
    let neutral = building_cache_key("MOCKHUT", 3, 3, &StructurePose::default(), &plan);
    assert!(neutral.contains("ActiveAnimTwo:3"));
    assert!(neutral.contains("IdleAnim:3"));
    // Four frames with Shadow=yes contain two body frames and two shadows.
    assert!(neutral.contains("ActiveAnim:1"));
    let owned = building_cache_key("MOCKHUT", 0, 3, &StructurePose::default(), &plan);
    assert_eq!(neutral.replacen("|3|", "|0|", 1), owned);
}

#[test]
fn custom_building_palette_follows_image_theater_and_layer_cache() {
    let body = [1u8; 16];
    let damage = [2u8; 16];
    let shadow = [0u8; 16];
    let shp = raw_shp(4, 4, &[&body, &damage, &shadow, &shadow]);
    let mut palette = [0u8; 768];
    palette[4] = 63;
    palette[8] = 63;
    let (_root, lib) = bib_fixture_lib(&[
        ("shared.shp", &shp),
        ("create.shp", &shp),
        ("bronzeurb.pal", &palette),
        ("silverurb.pal", &[0u8; 768]),
    ]);
    let rules =
        Ini::parse(b"[BuildingTypes]\n0=MISS\n1=TOWER\n2=HALL\n3=SECOND\n[TOWER]\nImage=HOUSE\n")
            .unwrap();
    let ini = Ini::parse(
        b"[HOUSE]\nImage=shared\nPalette=Bronze\nBuildup=create\nFoundation=1x1\n\
              [MISS]\nImage=shared\nPalette=invalid\n[HALL]\nImage=shared\n\
              [SECOND]\nImage=shared\nPalette=Silver\n",
    )
    .unwrap();
    let mut art = test_art_with_palette(rules, ini);
    let scheme = |name| {
        Scheme::load(
            &lib,
            &art.rules,
            &art.art_ini,
            &super::super::theater_info(name),
        )
    };
    assert!(scheme("snow").is_none());
    art.building_scheme = scheme("urban");
    let pixel = |art: &mut Art, id, damaged, buildup| {
        let (image, _, _) = art
            .building_sprite(
                &lib,
                id,
                0,
                0,
                StructurePose {
                    buildup,
                    damage: BuildingDamage {
                        layers: damaged,
                        body: damaged,
                        civilian: false,
                    },
                    ..StructurePose::default()
                },
            )
            .unwrap();
        let p = as_pixels(&image.pixels).iter().find(|p| p[3] != 0).unwrap();
        [p[0], p[1], p[2]]
    };
    let ordinary = pixel(&mut art, "HALL", false, None);
    assert_eq!(pixel(&mut art, "TOWER", false, None), [0, 252, 0]);
    assert_eq!(pixel(&mut art, "TOWER", true, None), [0, 0, 252]);
    assert_eq!(pixel(&mut art, "TOWER", false, Some((0, 10))), [0, 252, 0]);
    assert_eq!(pixel(&mut art, "SECOND", false, None), ordinary);
    assert_eq!(pixel(&mut art, "MISS", false, None), ordinary);
    assert_eq!(pixel(&mut art, "HALL", false, None), ordinary);
}

#[test]
fn custom_palette_uses_the_owner_ramp_only_when_requested_and_keeps_cached_layers_separate() {
    // Fixed and remappable buildings deliberately share the same sheet.
    let mut body = [16u8; 16];
    body[1] = 32;
    let shadow = [0u8; 16];
    let shp = raw_shp(4, 4, &[&body, &shadow]);
    let mut palette = [0u8; 768];
    palette[16 * 3..16 * 3 + 3].copy_from_slice(&[45, 34, 23]);
    palette[32 * 3..32 * 3 + 3].copy_from_slice(&[12, 21, 32]);
    let (_root, lib) = bib_fixture_lib(&[
        ("shared.shp", &shp),
        ("yard.shp", &shp),
        ("bronzetem.pal", &palette),
    ]);
    let rules = Ini::parse(b"[BuildingTypes]\n0=HALL\n1=MONUMENT\n[HALL]\nImage=LOBBY\n").unwrap();
    let ini = Ini::parse(
        b"[LOBBY]\nImage=shared\nPalette=Bronze\nRemapable=yes\nBibShape=yard\nFoundation=1x1\n\
          [MONUMENT]\nImage=shared\nPalette=Bronze\nBibShape=yard\nFoundation=1x1\n",
    )
    .unwrap();
    let mut art = test_art_with_palette(rules, ini);
    art.building_scheme = Scheme::load(&lib, &art.rules, &art.art_ini, &art.theater);
    let rgb = |image: &Image| {
        let pixels = as_pixels(&image.pixels);
        assert_eq!(&pixels[1][..3], &[48, 84, 128]);
        [pixels[0][0], pixels[0][1], pixels[0][2]]
    };
    let fixed = [180, 136, 92];
    let allied = art.house_palettes[0].colors[16];
    let enemy = art.house_palettes[1].colors[16];
    assert_ne!(allied, enemy);
    for (name, side, expected) in [
        ("MONUMENT", 0u8, fixed),
        ("HALL", 0, allied),
        ("HALL", 1, enemy),
        ("MONUMENT", 1, fixed),
        ("HALL", 0, allied),
    ] {
        let (image, _, _) = art
            .building_sprite(&lib, name, side, 0, StructurePose::default())
            .unwrap();
        assert_eq!(rgb(image), expected);
        let (bib, _, _) = art.building_bib(&lib, name, side, false).unwrap();
        assert_eq!(rgb(bib), expected);
    }
}

#[test]
fn shared_side_uses_distinct_campaign_palettes_in_layer_and_composite_caches() {
    let body = [16u8; 16];
    let shadow = [0u8; 16];
    let (_root, lib) = bib_fixture_lib(&[("mockhut.shp", &raw_shp(4, 4, &[&body, &shadow]))]);
    let rules = Ini::parse(
        b"[MOCKHUT]\nImage=MOCKHUT\n[Countries]\n0=First\n[First]\nColor=Green\n\
              [Colors]\nLightGrey=0,0,240\nGreen=104,241,195\nCoral=0,230,255\n",
    )
    .unwrap();
    let art_ini = Ini::parse(b"[MOCKHUT]\nFoundation=1x1\nShadow=yes\n").unwrap();
    let map = Ini::parse(
        b"[Houses]\n0=Neutral\n1=Special\n2=Player\n[Special]\nColor=Coral\n[Player]\nColor=Coral\n",
    ).unwrap();
    let mut art = test_art_with_palette(rules, art_ini);
    let pixels = |art: &mut Art, owner: super::super::Owner| {
        let (image, _, _) = art
            .building_sprite(&lib, "MOCKHUT", owner, 0, StructurePose::default())
            .unwrap();
        let p = as_pixels(&image.pixels).iter().find(|p| p[3] != 0).unwrap();
        [p[0], p[1], p[2]]
    };
    let grey = pixels(&mut art, 3.into());
    assert_eq!(grey[0], grey[1]);
    art.bind_house_palettes(&map, |name| match name {
        "Neutral" => Some(4),
        "Special" => Some(6),
        "Player" => Some(8),
        _ => None,
    });
    let neutral = art.owner_for_slot(3, Some(4));
    let special = art.owner_for_slot(3, Some(6));
    let captured = art.owner_for_slot(0, Some(8));
    assert_ne!(neutral.sprite_key(), special.sprite_key());
    let green = pixels(&mut art, neutral);
    let red = pixels(&mut art, special);
    assert!(green[1] > green[0] && red[0] > red[1]);
    assert_eq!(pixels(&mut art, neutral), green);
    assert_eq!(pixels(&mut art, captured), red);
    assert_eq!(pixels(&mut art, 3.into()), grey);
}

#[test]
fn layer_raster_key_ignores_overlay_offset_for_body_reuse() {
    let a = layer_raster_key("gapowr.shp", 0, 4, 0);
    let b = layer_raster_key("gapowr.shp", 0, 4, 0);
    let c = layer_raster_key("gapowr.shp", 1, 4, 0);
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert!(a.starts_with("L|"));
}

#[test]
fn building_plan_cache_shares_rc_without_deep_copy() {
    let mut plans: BuildingPlanCache = HashMap::new();
    let plan = Rc::new(sample_plan(DEFAULT_RATE, 2));
    plans.insert("GAPOWR".into(), Some(Rc::clone(&plan)));
    let hit = plans.get("GAPOWR").cloned().unwrap().unwrap();
    assert!(Rc::ptr_eq(&plan, &hit));
    // Local plan + map entry + hit clone share one allocation.
    assert_eq!(Rc::strong_count(&plan), 3);
    drop(hit);
    assert_eq!(Rc::strong_count(&plan), 2);
    assert!(Rc::ptr_eq(
        &plan,
        plans.get("GAPOWR").unwrap().as_ref().unwrap(),
    ));
}

#[test]
fn occupied_damage_uses_red_except_for_the_body_of_buildable_shelters() {
    let at = |hp, level| BuildingDamage::resolve(hp, 800, (0.5, 0.25), || level);
    assert_eq!(at(401, None), BuildingDamage::default());
    assert!(at(400, None).layers);
    assert_eq!(at(400, None).frame(4, false), 1);
    for tech in [-1, 0, 1] {
        assert!(!at(400, Some(tech)).layers);
        assert_eq!(at(400, Some(tech)).frame(4, false), usize::from(tech > 0));
        assert!(!at(201, Some(tech)).layers);
        assert!(at(200, Some(tech)).layers);
        assert_eq!(at(200, Some(tech)).frame(4, false), 1);
        assert_eq!(at(0, Some(tech)), BuildingDamage::default());
    }
    let custom = |hp| BuildingDamage::resolve(hp, 100, (0.6, 0.4), || Some(-1));
    assert_eq!(custom(41).frame(4, false), 0);
    assert_eq!(custom(40).frame(4, false), 1);
}

#[test]
fn bib_frame_static_not_anim_loop() {
    assert_eq!(bib_frame(false, 4), 0);
    assert_eq!(bib_frame(true, 4), 1);
    assert_eq!(bib_frame(true, 1), 0);
    assert_eq!(bib_frame(true, 0), 0);
    // Damaged never walks past frame 1 even with many body frames.
    assert_eq!(bib_frame(true, 8), 1);
}

#[test]
fn bib_cache_key_splits_side_damage_asset_frame() {
    let a = bib_cache_key("apron.shp", 0, false, 0, 2);
    let b = bib_cache_key("apron.shp", 0, true, 1, 2);
    let c = bib_cache_key("apron.shp", 1, false, 0, 2);
    let d = bib_cache_key("other.shp", 0, false, 0, 2);
    assert_ne!(a, b);
    assert_ne!(a, c);
    assert_ne!(a, d);
    assert!(a.starts_with("bib|"));
    assert!(a.contains("|0|0|0|2"));
    assert!(b.contains("|0|1|1|2"));
    // Distinct from body layer / composite prefixes.
    assert!(!a.starts_with("L|"));
    assert!(!a.starts_with("b|"));
}

#[test]
fn strip_shape_ext_multibyte_and_last_ext_only() {
    // Pure multibyte name without extension must not panic or mutate.
    assert_eq!(strip_shape_ext("建筑底座"), "建筑底座");
    // Only the last .shp/.vxl is stripped; prior segments stay (mixed case ok).
    assert_eq!(strip_shape_ext("底座.多段.SHp"), "底座.多段");
    assert_eq!(strip_shape_ext("底座.多段.VxL"), "底座.多段");
    // Non-shape last extension is left intact.
    assert_eq!(strip_shape_ext("底座.多段.ini"), "底座.多段.ini");
    // Existing ASCII / mixed-case shape ext behavior preserved.
    assert_eq!(strip_shape_ext("MOCKBIB.SHP"), "MOCKBIB");
    assert_eq!(strip_shape_ext("mockbib.sHp"), "mockbib");
    assert_eq!(strip_shape_ext("  mock.vxl  "), "mock");
}

#[test]
fn bib_image_stem_with_and_without_subsection() {
    // No art subsection → authored stem kept.
    let bare = Ini::parse(b"").unwrap();
    assert_eq!(resolve_bib_image_stem(&bare, "MOCKBIB"), "MOCKBIB");

    // Subsection with Image redirect → follow stem (even if target has no section).
    let redirected = Ini::parse(b"[MOCKBIB]\nImage=REDIRBIB\n").unwrap();
    assert_eq!(resolve_bib_image_stem(&redirected, "MOCKBIB"), "REDIRBIB");

    // Chain stops at leaf without further Image.
    let chain =
        Ini::parse(b"[MOCKBIB]\nImage=MIDBIB\n[MIDBIB]\nImage=LEAFBIB\n[LEAFBIB]\nShadow=no\n")
            .unwrap();
    assert_eq!(resolve_bib_image_stem(&chain, "MOCKBIB"), "LEAFBIB");

    // Extension stripped from authored / Image values.
    let ext = Ini::parse(b"[MOCKBIB]\nImage=REDIRBIB.shp\n").unwrap();
    assert_eq!(resolve_bib_image_stem(&ext, "MOCKBIB.SHP"), "REDIRBIB");

    // Mixed-case extension on entry / Image still normalizes.
    let mixed = Ini::parse(b"[MOCKBIB]\nImage=REDIRBIB.sHp\n").unwrap();
    assert_eq!(resolve_bib_image_stem(&mixed, "MOCKBIB.sHp"), "REDIRBIB");

    // Empty / none / null Image keeps the authored stem (missing redirect).
    let empty = Ini::parse(b"[MOCKBIB]\nImage=\n").unwrap();
    assert_eq!(resolve_bib_image_stem(&empty, "MOCKBIB"), "MOCKBIB");
    let none_img = Ini::parse(b"[MOCKBIB]\nImage=none\n").unwrap();
    assert_eq!(resolve_bib_image_stem(&none_img, "MOCKBIB"), "MOCKBIB");
    let null_img = Ini::parse(b"[MOCKBIB]\nImage=null\n").unwrap();
    assert_eq!(resolve_bib_image_stem(&null_img, "MOCKBIB"), "MOCKBIB");

    // Cyclic Image redirects stop via visited; result is the cycle entry stem.
    let cycle = Ini::parse(b"[MOCKBIB]\nImage=MIDBIB\n[MIDBIB]\nImage=MOCKBIB\n").unwrap();
    assert_eq!(resolve_bib_image_stem(&cycle, "MOCKBIB"), "MOCKBIB");
}

#[test]
fn construction_metadata_and_raster_share_theater_body_and_gate_stages() {
    let px: &[u8] = &[1; 16];
    let generic = raw_shp(4, 4, &[px; 6]);
    let urban = raw_shp(4, 4, &[px; 12]);
    let (_root, lib) = bib_fixture_lib(&[
        ("ggup.shp", &generic),
        ("guup.shp", &urban),
        ("broken.shp", &[0; 7]),
    ]);
    let art = Ini::parse(b"[YARD]\nBuildup=GAUP\nGateStages=3\n[BAD]\nBuildup=BROKEN\n").unwrap();
    assert_eq!(
        Art::construction_frames(&lib, &art, "urban", "YARD", false),
        Some(6)
    );
    assert_eq!(
        Art::construction_frames(&lib, &art, "snow", "YARD", false),
        Some(3)
    );
    assert_eq!(
        Art::construction_frames(&lib, &art, "urban", "YARD", true),
        Some(4)
    );
    assert_eq!(
        Art::construction_frames(&lib, &art, "urban", "BAD", false),
        None
    );
    let theater = super::super::theater_info("urban");
    let layer = resolve_buildup_variant(&lib, &art, &theater, art.section("YARD"), true).unwrap();
    assert_eq!((layer.count, layer.shadow_start), (4, 6));
}

#[test]
fn bib_layer_missing_shape_or_file_is_none() {
    let (_root, lib) = bib_fixture_lib(&[("mockbody.shp", &raw_shp(4, 4, &[&[1u8; 16]]))]);
    let art = Ini::parse(b"[MOCKBLD]\nFoundation=1x1\n").unwrap();
    let theater = super::super::theater_info("temperate");
    assert!(
        resolve_bib_layer(&lib, &art, &theater, art.section("MOCKBLD"), false, true).is_none(),
        "no BibShape key"
    );
    let art_missing = Ini::parse(b"[MOCKBLD]\nBibShape=MISSINGBIB\n").unwrap();
    assert!(
        resolve_bib_layer(
            &lib,
            &art_missing,
            &theater,
            art_missing.section("MOCKBLD"),
            false,
            true
        )
        .is_none(),
        "missing SHP stays None"
    );
    let art_none = Ini::parse(b"[MOCKBLD]\nBibShape=none\n").unwrap();
    assert!(
        resolve_bib_layer(
            &lib,
            &art_none,
            &theater,
            art_none.section("MOCKBLD"),
            false,
            true
        )
        .is_none()
    );
}

#[test]
fn bib_layer_single_frame_and_damage_shadow_split() {
    let px = [1u8; 16];
    // 1 body frame, no shadow half → damaged stays 0.
    let single = raw_shp(4, 4, &[&px]);
    // 2 body + 2 shadow with parent Shadow.
    let split = raw_shp(4, 4, &[&px, &px, &px, &px]);
    let (_root, lib) = bib_fixture_lib(&[
        ("mockbody.shp", &raw_shp(4, 4, &[&px, &px])),
        ("singlebib.shp", &single),
        ("splitbib.shp", &split),
    ]);
    let theater = super::super::theater_info("temperate");

    let art_single = Ini::parse(b"[MOCKBLD]\nBibShape=SINGLEBIB\nShadow=yes\n").unwrap();
    let one = resolve_bib_layer(
        &lib,
        &art_single,
        &theater,
        art_single.section("MOCKBLD"),
        false,
        true,
    )
    .expect("single bib");
    assert_eq!(one.shadow_start, 0);
    assert_eq!(one.body_frames, 1);
    assert_eq!(bib_frame(true, one.body_frames), 0);

    let art_split = Ini::parse(b"[MOCKBLD]\nBibShape=SPLITBIB\nShadow=yes\n").unwrap();
    let two = resolve_bib_layer(
        &lib,
        &art_split,
        &theater,
        art_split.section("MOCKBLD"),
        false,
        true,
    )
    .expect("split bib");
    assert_eq!(two.shadow_start, 2);
    assert_eq!(two.body_frames, 2);
    assert_eq!(bib_frame(false, two.body_frames), 0);
    assert_eq!(bib_frame(true, two.body_frames), 1);

    // Parent Shadow=no → no half-page even with even frame count.
    let art_noshadow = Ini::parse(b"[MOCKBLD]\nBibShape=SPLITBIB\nShadow=no\n").unwrap();
    let flat = resolve_bib_layer(
        &lib,
        &art_noshadow,
        &theater,
        art_noshadow.section("MOCKBLD"),
        false,
        false,
    )
    .expect("no parent shadow");
    assert_eq!(flat.shadow_start, 0);
    assert_eq!(flat.body_frames, 4);
}

#[test]
fn bib_layer_theater_ext_and_image_redirect() {
    let px = [2u8; 16];
    let (_root, lib) = bib_fixture_lib(&[
        ("mockbody.shp", &raw_shp(4, 4, &[&px])),
        ("apronbib.tem", &raw_shp(6, 6, &[&[3u8; 36]])),
        ("leafbib.shp", &raw_shp(5, 5, &[&[4u8; 25]])),
    ]);
    let theater = super::super::theater_info("temperate");

    let art_tem = Ini::parse(b"[MOCKBLD]\nTheater=yes\nBibShape=APRONBIB\n").unwrap();
    let tem = resolve_bib_layer(
        &lib,
        &art_tem,
        &theater,
        art_tem.section("MOCKBLD"),
        true,
        true,
    )
    .expect("theater bib");
    assert_eq!(tem.shp, "apronbib.tem");

    let art_redir =
        Ini::parse(b"[MOCKBLD]\nBibShape=APRONBIB\n[APRONBIB]\nImage=LEAFBIB\n").unwrap();
    let redir = resolve_bib_layer(
        &lib,
        &art_redir,
        &theater,
        art_redir.section("MOCKBLD"),
        false,
        true,
    )
    .expect("redirect bib");
    assert_eq!(redir.shp, "leafbib.shp");
}

#[test]
fn building_bib_independent_canvas_and_cache_hit() {
    let body_px = [1u8; 4 * 4];
    let bib_px = [5u8; 8 * 8];
    let (_root, lib) = bib_fixture_lib(&[
        ("mockbld.shp", &raw_shp(4, 4, &[&body_px, &body_px])),
        (
            "mockbib.shp",
            &raw_shp(8, 8, &[&bib_px, &bib_px, &bib_px, &bib_px]),
        ),
    ]);
    let rules = Ini::parse(b"[MOCKBLD]\nImage=MOCKBLD\n").unwrap();
    let art_ini = Ini::parse(b"[MOCKBLD]\nFoundation=1x1\nBibShape=MOCKBIB\nShadow=yes\n").unwrap();
    let mut art = test_art_with_palette(rules, art_ini);

    let (bib_img, ox, oy) = art
        .building_bib(&lib, "MOCKBLD", 0, false)
        .expect("bib draw");
    assert_eq!(bib_img.w, 8);
    assert_eq!(bib_img.h, 8);
    let (expect_ox, expect_oy) = super::super::building_sprite_offset(8, 8);
    assert_eq!((ox, oy), (expect_ox, expect_oy));

    // Cache hit returns borrowed same dimensions; no second key for same inputs.
    let before = art.cache.len();
    let (again, _, _) = art
        .building_bib(&lib, "MOCKBLD", 0, false)
        .expect("bib cache hit");
    assert_eq!(again.w, 8);
    assert_eq!(art.cache.len(), before);

    // Damaged selects frame 1 — distinct cache entry.
    let _ = art
        .building_bib(&lib, "MOCKBLD", 0, true)
        .expect("damaged bib");
    assert!(art.cache.len() > before);

    // Body composite stays independent (no bib pixels / size).
    let (body, _, _) = art
        .building_sprite(&lib, "MOCKBLD", 0, 0, StructurePose::default())
        .expect("body");
    assert_eq!(body.w, 4);
    assert_eq!(body.h, 4);

    // No BibShape → None; body still draws.
    let rules2 = Ini::parse(b"[NOBIB]\nImage=NOBIB\n").unwrap();
    let art2 = Ini::parse(b"[NOBIB]\nFoundation=1x1\nShadow=yes\n").unwrap();
    let (_root2, lib2) = bib_fixture_lib(&[("nobib.shp", &raw_shp(4, 4, &[&body_px]))]);
    let mut art_nobib = test_art_with_palette(rules2, art2);
    assert!(art_nobib.building_bib(&lib2, "NOBIB", 0, false).is_none());
    assert!(
        art_nobib
            .building_sprite(&lib2, "NOBIB", 0, 0, StructurePose::default())
            .is_some()
    );
}

#[test]
fn factory_door_cache_key_uses_frames_not_raw_time() {
    let mut plan = sample_plan(450, 4);
    plan.door = Some(sample_door_layers(450, 4));
    plan.overlays.push(OverlayLayer {
        z_adjust: 0,
        y_sort: 0,
        key: "ActiveAnim",
        x: 0,
        y: 0,
        normal: AnimVariant {
            ground_sort: None,
            shp: "active.shp".into(),
            shadow_start: 0,
            lead: 0,
            start: 0,
            count: 4,
            rate: 450,
            reverse: false,
            loop_count: -1,
            normalized: false,
            normal_light: false,
        },
        damaged: None,
        garrisoned: None,
        outage: Outage::Hold,
        blackout: false,
    });

    // rate 450 → ticks/elapsed 0 and 1 share visible frame 0.
    let under_a = factory_door_cache_key(
        "GAWEAP",
        0,
        DoorPose::default(),
        false,
        door_clock(0),
        &plan,
    )
    .expect("under");
    let under_b = factory_door_cache_key(
        "GAWEAP",
        0,
        DoorPose {
            elapsed: 1,
            ..DoorPose::default()
        },
        false,
        door_clock(99),
        &plan,
    )
    .expect("under");
    assert_eq!(under_a, under_b);
    assert!(under_a.contains("UnderDoorAnim:0"));
    assert!(!under_a.contains("|99"));
    assert!(!under_a.contains("ActiveAnim:"));

    let front_a =
        factory_door_cache_key("GAWEAP", 0, DoorPose::default(), true, door_clock(0), &plan)
            .expect("front");
    let front_b = factory_door_cache_key(
        "GAWEAP",
        0,
        DoorPose {
            elapsed: 1,
            ..DoorPose::default()
        },
        true,
        door_clock(1),
        &plan,
    )
    .expect("front");
    assert_eq!(front_a, front_b);
    assert!(front_a.contains("DeployingAnim:0"));
    assert!(front_a.contains("ActiveAnim:0"));
    assert!(!front_a.contains("IdleAnim:"));

    // Frame advance on door elapsed changes under key; tick alone does not.
    let under_next = factory_door_cache_key(
        "GAWEAP",
        0,
        DoorPose {
            elapsed: 2,
            ..DoorPose::default()
        },
        false,
        door_clock(0),
        &plan,
    )
    .expect("under");
    assert_ne!(under_a, under_next);
    assert!(under_next.contains("UnderDoorAnim:1"));

    // Damaged selects damaged door sheets in the key identity via damaged flag.
    let dmg = factory_door_cache_key(
        "GAWEAP",
        0,
        DoorPose {
            damaged: true,
            ..DoorPose::default()
        },
        false,
        door_clock(0),
        &plan,
    )
    .expect("dmg");
    assert_ne!(under_a, dmg);
    assert!(dmg.contains("|1|0|"));

    // A factory reuses the body attachment's clock while drawing the
    // front sheet. Door elapsed and animation speed are independent.
    let active = &mut plan.overlays.last_mut().unwrap().normal;
    active.normalized = true;
    active.rate = 220;
    for (speed, expected) in [(3, "ActiveAnim:1"), (4, "ActiveAnim:0")] {
        let time = DoorClock {
            tick: 4,
            speed,
            steps: None,
        };
        let door = DoorPose {
            elapsed: 2,
            ..DoorPose::default()
        };
        let key = factory_door_cache_key("GAWEAP", 0, door, true, time, &plan).unwrap();
        assert!(key.contains(expected));
        assert!(key.contains("DeployingAnim:1"));
        let clock = OverlayClock {
            tick: time.tick,
            speed,
            head: None,
            servicing: false,
            absorber: None,
            housing: None,
            tray: None,
            steps: None,
        };
        let body = composite_key("GAWEAP", 0, clock, &StructurePose::default(), &plan);
        assert!(body.contains(expected));
    }
}

#[test]
fn factory_door_plan_requires_both_layers() {
    let px = [1u8; 16];
    let (_root, lib) = bib_fixture_lib(&[
        ("mockweap.shp", &raw_shp(4, 4, &[&px, &px])),
        ("underdoor.shp", &raw_shp(4, 4, &[&px, &px, &px, &px])),
        ("deploydoor.shp", &raw_shp(4, 4, &[&px, &px, &px, &px])),
    ]);
    let theater = super::super::theater_info("temperate");

    let both = Ini::parse(
        b"[MOCKWEAP]\nFoundation=1x1\nUnderDoorAnim=UNDERDOOR\nDeployingAnim=DEPLOYDOOR\n\
              [UNDERDOOR]\nLoopCount=-1\nRate=900\n\
              [DEPLOYDOOR]\nLoopCount=-1\nRate=900\n",
    )
    .unwrap();
    let doors = load_factory_door_layers(&lib, &both, &theater, both.section("MOCKWEAP"))
        .expect("both doors");
    assert_eq!(doors.under.key, "UnderDoorAnim");
    assert_eq!(doors.deploying.key, "DeployingAnim");
    let roof = Ini::parse(
        b"[MOCKWEAP]\nUnderRoofDoorAnim=UNDERDOOR\nRoofDeployingAnim=DEPLOYDOOR\n[UNDERDOOR]\nRate=900\n[DEPLOYDOOR]\nRate=900\n",
    ).unwrap();
    let mut plan = sample_plan(450, 4);
    plan.door = Some(doors);
    plan.roof = load_factory_layers(
        &lib,
        &roof,
        &theater,
        roof.section("MOCKWEAP"),
        "UnderRoofDoorAnim",
        "RoofDeployingAnim",
    );
    for front in [false, true] {
        let key = |roof| {
            factory_door_cache_key(
                "MOCKWEAP",
                0,
                DoorPose {
                    roof,
                    ..DoorPose::default()
                },
                front,
                door_clock(0),
                &plan,
            )
            .unwrap()
        };
        assert_ne!(key(false), key(true));
    }

    let only_under = Ini::parse(
        b"[MOCKWEAP]\nFoundation=1x1\nUnderDoorAnim=UNDERDOOR\n\
              [UNDERDOOR]\nLoopCount=-1\nRate=900\n",
    )
    .unwrap();
    assert!(
        load_factory_door_layers(&lib, &only_under, &theater, only_under.section("MOCKWEAP"))
            .is_none()
    );

    let only_deploy = Ini::parse(
        b"[MOCKWEAP]\nFoundation=1x1\nDeployingAnim=DEPLOYDOOR\n\
              [DEPLOYDOOR]\nLoopCount=-1\nRate=900\n",
    )
    .unwrap();
    assert!(
        load_factory_door_layers(
            &lib,
            &only_deploy,
            &theater,
            only_deploy.section("MOCKWEAP")
        )
        .is_none()
    );

    let missing_shp = Ini::parse(
        b"[MOCKWEAP]\nFoundation=1x1\nUnderDoorAnim=UNDERDOOR\nDeployingAnim=NOSUCH\n\
              [UNDERDOOR]\nLoopCount=-1\nRate=900\n\
              [NOSUCH]\nLoopCount=-1\nRate=900\n",
    )
    .unwrap();
    assert!(
        load_factory_door_layers(
            &lib,
            &missing_shp,
            &theater,
            missing_shp.section("MOCKWEAP")
        )
        .is_none()
    );
}

#[test]
fn factory_door_layers_damaged_anim_offsets_and_fallback() {
    let body = [1u8; 4 * 4];
    let under = [2u8; 6 * 6];
    let deploy = [3u8; 8 * 8];
    let under_d = [4u8; 6 * 6];
    let deploy_d = [5u8; 8 * 8];
    let active = [6u8; 5 * 5];
    let (_root, lib) = bib_fixture_lib(&[
        ("mockweap.shp", &raw_shp(4, 4, &[&body, &body])),
        (
            "underdoor.shp",
            &raw_shp(6, 6, &[&under, &under, &under, &under]),
        ),
        (
            "deploydoor.shp",
            &raw_shp(8, 8, &[&deploy, &deploy, &deploy, &deploy]),
        ),
        (
            "underdoord.shp",
            &raw_shp(6, 6, &[&under_d, &under_d, &under_d, &under_d]),
        ),
        (
            "deploydoord.shp",
            &raw_shp(8, 8, &[&deploy_d, &deploy_d, &deploy_d, &deploy_d]),
        ),
        (
            "mockactive.shp",
            &raw_shp(5, 5, &[&active, &active, &active, &active]),
        ),
    ]);
    let rules = Ini::parse(b"[MOCKWEAP]\nImage=MOCKWEAP\n").unwrap();
    let art_ini = Ini::parse(
        b"[MOCKWEAP]\nFoundation=1x1\nShadow=yes\n\
              UnderDoorAnim=UNDERDOOR\nUnderDoorAnimX=-2\nUnderDoorAnimY=1\n\
              UnderDoorAnimDamaged=UNDERDOORD\n\
              DeployingAnim=DEPLOYDOOR\nDeployingAnimX=3\nDeployingAnimY=-4\n\
              DeployingAnimDamaged=DEPLOYDOORD\n\
              ActiveAnim=MOCKACTIVE\nActiveAnimX=1\nActiveAnimY=-1\n\
              IdleAnim=MOCKACTIVE\n\
              [UNDERDOOR]\nLoopCount=-1\nRate=900\n\
              [UNDERDOORD]\nLoopCount=-1\nRate=900\n\
              [DEPLOYDOOR]\nLoopCount=-1\nRate=450\n\
              [DEPLOYDOORD]\nLoopCount=-1\nRate=450\n\
              [MOCKACTIVE]\nLoopCount=-1\nRate=900\n",
    )
    .unwrap();
    let mut art = test_art_with_palette(rules, art_ini);

    let (back, box_, boy) = art
        .factory_door(&lib, "MOCKWEAP", 0, 0, DoorPose::default(), false)
        .expect("under door");
    assert_eq!(back.w, 6);
    assert_eq!(back.h, 6);
    let (expect_ox, expect_oy) = super::super::building_sprite_offset(6, 6);
    assert_eq!(
        (box_, boy),
        (expect_ox.saturating_add(-2), expect_oy.saturating_add(1))
    );

    let (face, fox, foy) = art
        .factory_door(&lib, "MOCKWEAP", 0, 0, DoorPose::default(), true)
        .expect("front door");
    // Deploying 8x8 at (3,-4) plus Active 5x5 at (1,-1) → composite spans both.
    assert!(face.w >= 8);
    assert!(face.h >= 8);
    let (deploy_ox, deploy_oy) = super::super::building_sprite_offset(8, 8);
    let (active_ox, active_oy) = super::super::building_sprite_offset(5, 5);
    let expect_fox = deploy_ox.saturating_add(3).min(active_ox.saturating_add(1));
    let expect_foy = deploy_oy
        .saturating_add(-4)
        .min(active_oy.saturating_add(-1));
    assert_eq!((fox, foy), (expect_fox, expect_foy));

    // Damaged substitutes door sheets; still returns both layers.
    let before = art.cache.len();
    let (back_d, _, _) = art
        .factory_door(
            &lib,
            "MOCKWEAP",
            0,
            0,
            DoorPose {
                damaged: true,
                ..DoorPose::default()
            },
            false,
        )
        .expect("damaged under");
    assert_eq!(back_d.w, 6);
    let (face_d, _, _) = art
        .factory_door(
            &lib,
            "MOCKWEAP",
            0,
            0,
            DoorPose {
                damaged: true,
                ..DoorPose::default()
            },
            true,
        )
        .expect("damaged front");
    assert!(face_d.w >= 8);
    assert!(art.cache.len() > before);

    // Door frame advances with delivery elapsed (rate 900 → 1 frame/tick).
    let plan = art.building_plan(&lib, "MOCKWEAP").unwrap();
    let key0 = factory_door_cache_key(
        "MOCKWEAP",
        0,
        DoorPose::default(),
        false,
        door_clock(10),
        &plan,
    )
    .unwrap();
    let key1 = factory_door_cache_key(
        "MOCKWEAP",
        0,
        DoorPose {
            elapsed: 1,
            ..DoorPose::default()
        },
        false,
        door_clock(10),
        &plan,
    )
    .unwrap();
    assert_ne!(key0, key1);
    assert!(key0.contains("UnderDoorAnim:0"));
    assert!(key1.contains("UnderDoorAnim:1"));

    // Front Active advances with tick; Deploying stays on elapsed frame 0 (rate 450).
    let f0 = factory_door_cache_key(
        "MOCKWEAP",
        0,
        DoorPose::default(),
        true,
        door_clock(0),
        &plan,
    )
    .unwrap();
    let f1 = factory_door_cache_key(
        "MOCKWEAP",
        0,
        DoorPose::default(),
        true,
        door_clock(1),
        &plan,
    )
    .unwrap();
    assert_ne!(f0, f1);
    assert!(f0.contains("ActiveAnim:0"));
    assert!(f1.contains("ActiveAnim:1"));
    assert!(f0.contains("DeployingAnim:0"));
    assert!(f1.contains("DeployingAnim:0"));

    // Missing door art → None both sides; regular body still available.
    let rules2 = Ini::parse(b"[NODOOR]\nImage=NODOOR\n").unwrap();
    let art2 = Ini::parse(b"[NODOOR]\nFoundation=1x1\nShadow=yes\n").unwrap();
    let (_root2, lib2) = bib_fixture_lib(&[("nodoor.shp", &raw_shp(4, 4, &[&body]))]);
    let mut art_nodoor = test_art_with_palette(rules2, art2);
    assert!(
        art_nodoor
            .factory_door(&lib2, "NODOOR", 0, 0, DoorPose::default(), false)
            .is_none()
    );
    assert!(
        art_nodoor
            .factory_door(&lib2, "NODOOR", 0, 0, DoorPose::default(), true)
            .is_none()
    );
    assert!(
        art_nodoor
            .building_sprite(&lib2, "NODOOR", 0, 0, StructurePose::default())
            .is_some()
    );

    // Cache hit: same door inputs do not grow the cache.
    let cached_before = art.cache.len();
    let _ = art
        .factory_door(&lib, "MOCKWEAP", 0, 0, DoorPose::default(), false)
        .expect("under cache hit");
    let _ = art
        .factory_door(&lib, "MOCKWEAP", 0, 0, DoorPose::default(), true)
        .expect("front cache hit");
    assert_eq!(art.cache.len(), cached_before);
}

pub(super) fn test_art_with_palette(rules: Ini, art_ini: Ini) -> Art {
    let mut pal = [0u8; 768];
    pal[3] = 63;
    pal[4] = 56;
    pal[5] = 20;
    let neutral_rgb = light_grey_rgb(&rules);
    let palette = Some(Palette::parse(&pal).expect("pal"));
    Art {
        effects: Default::default(),
        infantry_fire: Default::default(),
        vehicle_fire: Default::default(),
        recoil: Default::default(),
        attachments: Default::default(),
        vehicle_layers: Default::default(),
        deployments: Default::default(),
        campaign_paints: Vec::new(),
        local_house: None,
        building_scheme: None,
        house_palettes: super::super::house_ramp::palettes(palette.as_ref(), &rules, neutral_rgb),
        voxel_pages: None,
        beams: Default::default(),
        theater: super::super::theater_info("temperate"),
        rules,
        art_ini,
        palette,
        player_color: 0,
        seat_colors: [None; rera21_profiles::seats::SIDE_SLOTS],
        pips: crate::pips::Pips::default(),
        neutral_rgb,
        types: HashMap::new(),
        shapes: std::cell::RefCell::new(HashMap::new()),
        building_plans: std::cell::RefCell::new(HashMap::new()),
        animation_speed: 3,
        building_relief: None,
        cache: HashMap::new(),
        mobile_raster: Default::default(),
        order: std::collections::VecDeque::new(),
        cache_bytes: 0,
        key_buf: String::new(),
        idle_action_ticks: 0,
        shovel: Default::default(),
    }
}

#[test]
fn shared_relief_prefers_the_profile_and_skips_missing_or_corrupt_sheets() {
    use crate::library::ProfileId;
    let base = raw_shp(1, 1, &[&[64]]);
    let expansion = raw_shp(1, 1, &[&[66]]);
    let (_root, lib) = bib_fixture_lib(&[("buildngz.shp", &base), ("buildngz.sha", &expansion)]);
    assert_eq!(depth::load_relief(&lib).unwrap().pixels, [64]);
    let yuri = depth::read_relief(&lib, ProfileId::Yuri).unwrap();
    assert_eq!(yuri.pixels, [66]);
    let (_root, lib) = bib_fixture_lib(&[("buildngz.shp", &base), ("buildngz.sha", b"bad")]);
    assert_eq!(
        depth::read_relief(&lib, ProfileId::Yuri).unwrap().pixels,
        [64]
    );
    let (_root, lib) = bib_fixture_lib(&[("buildngz.shp", b"bad"), ("buildngz.sha", &expansion)]);
    assert_eq!(depth::load_relief(&lib).unwrap().pixels, [66]);
    let (_root, lib) = bib_fixture_lib(&[("buildngz.shp", &base)]);
    assert_eq!(
        depth::read_relief(&lib, ProfileId::Yuri).unwrap().pixels,
        [64]
    );
    let (_root, lib) = bib_fixture_lib(&[("buildngz.shp", b"bad")]);
    assert!(depth::load_relief(&lib).is_none());
    let (_root, lib) = bib_fixture_lib(&[]);
    assert!(depth::load_relief(&lib).is_none());
}

pub(super) fn raw_shp(w: i16, h: i16, frames: &[&[u8]]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0i16.to_le_bytes());
    bytes.extend_from_slice(&w.to_le_bytes());
    bytes.extend_from_slice(&h.to_le_bytes());
    bytes.extend_from_slice(&(frames.len() as i16).to_le_bytes());
    let header_end = 8 + frames.len() * 24;
    let mut payloads = Vec::new();
    for pixels in frames {
        let offset = (header_end + payloads.len()) as i32;
        bytes.extend_from_slice(&0i16.to_le_bytes());
        bytes.extend_from_slice(&0i16.to_le_bytes());
        bytes.extend_from_slice(&w.to_le_bytes());
        bytes.extend_from_slice(&h.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&[0, 0, 0]);
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(&offset.to_le_bytes());
        payloads.extend_from_slice(pixels);
    }
    bytes.extend_from_slice(&payloads);
    bytes
}

fn push_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn push_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn td_mix(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u16(&mut bytes, files.len() as u16);
    let data_size: u32 = files.iter().map(|(_, p)| p.len() as u32).sum();
    push_u32(&mut bytes, data_size);
    let mut rel = 0u32;
    for (name, payload) in files {
        push_u32(&mut bytes, rera21_assets::mix::hash_filename(name));
        push_u32(&mut bytes, rel);
        push_u32(&mut bytes, payload.len() as u32);
        rel = rel.saturating_add(payload.len() as u32);
    }
    for (_, payload) in files {
        bytes.extend_from_slice(payload);
    }
    bytes
}

fn write_bytes(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut f = File::create(path).unwrap();
    f.write_all(bytes).unwrap();
}

/// Owns one exclusively created fixture directory; Drop removes only that path.
pub(in crate::art) struct BibFixtureRoot {
    path: PathBuf,
}

impl Drop for BibFixtureRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub(in crate::art) fn bib_fixture_lib(extra: &[(&str, &[u8])]) -> (BibFixtureRoot, Library) {
    use std::io::ErrorKind;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEQ: AtomicUsize = AtomicUsize::new(0);

    let root = loop {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let mut candidate = std::env::temp_dir();
        candidate.push(format!("rera21-bib-{}-{}", std::process::id(), n));
        match fs::create_dir(&candidate) {
            Ok(()) => break candidate,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("create bib fixture dir: {err}"),
        }
    };

    let nested = td_mix(&[("c.ini", b"1")]);
    write_bytes(
        &root.join("language.mix"),
        &td_mix(&[("cache.mix", nested.as_slice())]),
    );
    write_bytes(
        &root.join("ra2.mix"),
        &td_mix(&[
            ("cache.mix", nested.as_slice()),
            ("load.mix", nested.as_slice()),
            ("local.mix", nested.as_slice()),
            ("neutral.mix", nested.as_slice()),
            ("conquer.mix", nested.as_slice()),
            ("generic.mix", nested.as_slice()),
            ("isogen.mix", nested.as_slice()),
            ("cameo.mix", nested.as_slice()),
        ]),
    );
    write_bytes(&root.join("multi.mix"), &td_mix(&[("m.ini", b"1")]));

    for (name, bytes) in extra {
        write_bytes(&root.join(name), bytes);
    }

    let lib = Library::open(std::slice::from_ref(&root), "ra2").expect("open bib fixture");
    (BibFixtureRoot { path: root }, lib)
}

#[test]
fn gate_body_and_cache_use_the_live_stage_and_matching_damage_bank() {
    let mut plan = sample_plan(1, 1);
    plan.body_frames = 20;
    let mut pose = StructurePose {
        gate: Some((0, 39)),
        ..Default::default()
    };
    let key = |pose: &StructurePose<'_>| building_cache_key("ARM", 0, 1, pose, &plan);
    let closed = key(&pose);
    for (t, frame) in [(0, 0), (4, 0), (5, 1), (20, 4), (39, 8)] {
        pose.gate = Some((t, 39));
        assert_eq!(plan.body_frame(&pose), frame);
        assert_eq!(key(&pose) == closed, frame == 0);
    }
    pose.damage = BuildingDamage::resolve(2, 5, (0.5, 0.25), || None);
    assert_eq!(plan.body_frame(&pose), 18);
    plan.gate_stages = 6;
    assert_eq!(plan.body_frame(&pose), 12);
    plan.body_frames = 6;
    assert_eq!(plan.body_frame(&pose), 5);
}
