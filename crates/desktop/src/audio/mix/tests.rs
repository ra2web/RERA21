use super::*;
#[test]
fn continuation_counts_the_block_prefix_only_in_the_onset_timestamp() {
    assert_eq!(BlockOffset::Pending(180).timing(7), (187, 187));
    assert_eq!(BlockOffset::Rendered(180).timing(7), (7, 187));
    assert_eq!(BlockOffset::Rendered(0).timing(7), (7, 7));
}

#[test]
fn combined_level_quantization_and_spatial_gains() {
    let s = Settings {
        effects: 70,
        voice: 70,
        music: 40,
        ..Settings::default()
    };
    for (value, target) in [
        (volume(s.music, 1.), 0.209411),
        (volume(s.effects, 0.6), 0.227510),
        (volume(s.voice, 0.85), 0.416390),
        (volume(s.voice, 1.), 0.540132),
        (volume(s.effects, 0.65), 0.265461),
    ] {
        assert!((value - target).abs() < 0.00001, "{value} vs {target}");
    }
    assert_eq!(gains(s, Bus::Effects, 0., 0), [0.; 2]);
    let [l, r] = gains(s, Bus::Effects, 1., 40);
    assert!(r > l && l > 0.);
    assert_eq!(gains(s, Bus::Effects, 1., -40), [r, l]);
}

#[test]
fn sample_banks_wrap_one_random_body_or_all_loop_samples() {
    let mut rng = Random(42);
    let defaults = [("Decay".into(), "2".into())];
    let spec = |control: &str, n| {
        Spec::read(
            "radio",
            &[
                ("Control".into(), control.into()),
                ("Attack".into(), "3".into()),
            ],
            &defaults,
            Bus::Voice,
            (0..n).collect(),
        )
    };
    let voice = spec("Random Attack Decay", 9);
    let looping = spec("loop random all attack decay", 9);
    let mut seen = [false; 9];
    let mut shuffled = false;
    for _ in 0..96 {
        let group = Mixer::order(&mut rng, &voice);
        assert_eq!(group.len(), 3);
        assert!(group[0] < 3 && (3..7).contains(&group[1]) && group[2] >= 7);
        for clip in group {
            seen[clip] = true;
        }
        let cycle = Mixer::order(&mut rng, &looping);
        assert_eq!(cycle.len(), 6);
        assert!(cycle[0] < 3 && cycle[5] >= 7);
        let mut body = cycle[1..5].to_vec();
        shuffled |= body != [3, 4, 5, 6];
        body.sort_unstable();
        assert_eq!(body, [3, 4, 5, 6]);
    }
    assert!(shuffled);
    assert!(seen.into_iter().all(|yes| yes));
    assert_eq!(Mixer::order(&mut rng, &spec("attack decay", 1)), [0]);
    assert_eq!(Mixer::order(&mut rng, &spec("all", 4)), [0, 1, 2, 3]);
    let basic = Spec::read(
        "s",
        &[("Control".into(), "attack decay".into())],
        &[],
        Bus::Voice,
        vec![4, 5, 6, 7],
    );
    assert_eq!(Mixer::order(&mut rng, &basic), [4, 5, 7]);
}
