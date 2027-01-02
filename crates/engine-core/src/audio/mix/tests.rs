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

#[test]
fn a_clear_cannot_finish_an_emblem_still_waiting_in_the_queue() {
    let mut mixer = Mixer::new(
        44100,
        Arc::default(),
        Bank::default(),
        Settings::default(),
        Arc::default(),
    );
    let count = Arc::default();
    mixer.emblem = Some(EmblemTicket::acquire(&count));
    let queued = Command::CampaignEmblem(0, EmblemTicket::acquire(&count));
    mixer.handle(Command::Clear);
    assert_eq!(count.load(Ordering::Acquire), 1);
    // The output may disconnect before it receives the replacement.
    drop(queued);
    assert_eq!(count.load(Ordering::Acquire), 0);
}

#[test]
fn movie_finish_drains_but_skip_and_replacement_discard_pending_pcm() {
    let mut mixer = Mixer::new(
        44100,
        Arc::default(),
        Bank::default(),
        Settings {
            effects: 100,
            ..Settings::default()
        },
        Arc::default(),
    );
    let mut buf = [[0.; 2]; 2];
    mixer.handle(Command::Movie(1));
    mixer.handle(Command::MovieData(1, vec![[99; 2]; 10]));
    mixer.handle(Command::Movie(2));
    mixer.handle(Command::MovieEnd(1));
    mixer.handle(Command::MovieFinish(1));
    mixer.handle(Command::MovieData(1, vec![[99; 2]]));
    mixer.mix(&mut buf);
    assert_eq!(buf, [[0.; 2]; 2]);
    assert!(mixer.movie.is_some());

    mixer.handle(Command::MovieData(2, vec![[16384, -16384]; 3]));
    mixer.handle(Command::MovieFinish(2));
    mixer.handle(Command::Clear);
    mixer.handle(Command::MovieData(2, vec![[99; 2]]));
    mixer.mix(&mut buf);
    assert_eq!(buf, [[0.5, -0.5]; 2]);
    assert!(mixer.movie.is_some());
    mixer.mix(&mut buf);
    assert_eq!(buf, [[0.5, -0.5], [0.; 2]]);
    assert!(mixer.movie.is_none());

    mixer.handle(Command::Movie(3));
    mixer.handle(Command::MovieData(3, vec![[99; 2]; 10]));
    mixer.handle(Command::MovieEnd(3));
    mixer.mix(&mut buf);
    assert_eq!(buf, [[0.; 2]; 2]);
    assert!(mixer.movie.is_none());
}

const SELECT: usize = 0;
const MOVE: usize = 1;
const ATTACK: usize = 2;

fn speakers(limit: &str, control: &str) -> Mixer {
    use crate::audio::source::Clip;
    let mut catalog = Catalog::default();
    let mut bank = Bank::default();
    for (id, name) in ["Select", "Move", "Attack"].into_iter().enumerate() {
        let entries = [
            ("Limit".into(), limit.into()),
            ("Control".into(), control.into()),
        ];
        catalog
            .specs
            .push(Spec::read(name, &entries, &[], Bus::Voice, vec![id]));
        bank.clips.push(Clip::silent(name));
    }
    Mixer::new(
        44100,
        Arc::new(catalog),
        bank,
        Settings::default(),
        Arc::default(),
    )
}

fn answer(unit: u32, id: usize) -> Play {
    Play {
        origin: Origin::Response(unit),
        ..Play::ui(id)
    }
}

fn talking(mixer: &Mixer) -> Vec<(Origin, usize)> {
    mixer
        .active
        .iter()
        .map(|v| (v.play.origin, v.play.id))
        .collect()
}

/// Long enough for every silent sample to release its voice.
fn finish(mixer: &mut Mixer) {
    mixer.mix(&mut vec![[0.; 2]; 22050]);
    assert!(mixer.active.is_empty());
}

#[test]
fn a_speaking_unit_keeps_only_its_latest_different_answer() {
    let mut m = speakers("5", "");
    m.handle(Command::Respond(answer(1, MOVE)));
    assert!(m.active.is_empty());
    m.handle(Command::ServiceEffects);
    assert_eq!(talking(&m), [(Origin::Response(1), MOVE)]);

    for id in [ATTACK, MOVE, SELECT, ATTACK] {
        m.handle(Command::Respond(answer(1, id)));
        m.handle(Command::ServiceEffects);
        assert_eq!(talking(&m), [(Origin::Response(1), MOVE)]);
    }
    finish(&mut m);
    m.handle(Command::ServiceEffects);
    assert_eq!(talking(&m), [(Origin::Response(1), ATTACK)]);
    finish(&mut m);
    m.handle(Command::ServiceEffects);
    assert!(m.active.is_empty() && m.responses.is_empty());
}

#[test]
fn repeating_the_current_answer_also_replaces_the_waiting_one() {
    let mut m = speakers("5", "");
    m.handle(Command::Respond(answer(1, MOVE)));
    m.handle(Command::ServiceEffects);
    m.handle(Command::Respond(answer(1, ATTACK)));
    m.handle(Command::ServiceEffects);
    m.handle(Command::Respond(answer(1, MOVE)));
    m.handle(Command::ServiceEffects);
    assert!(m.responses.is_empty());
    finish(&mut m);
    m.handle(Command::ServiceEffects);
    assert!(m.active.is_empty());
}

#[test]
fn units_of_one_type_answer_together_up_to_the_limit() {
    for command in [Command::Play, Command::Respond] {
        for (control, heard) in [("", [1, 2, 3]), ("interrupt", [3, 4, 5])] {
            let mut m = speakers("3", control);
            for unit in 1..=5 {
                m.handle(command(answer(unit, SELECT)));
            }
            m.handle(Command::ServiceEffects);
            assert_eq!(
                talking(&m),
                heard.map(|unit| (Origin::Response(unit), SELECT))
            );
            assert!(m.responses.is_empty());
        }
    }
}

#[test]
fn immediate_answers_of_one_unit_overlap() {
    let mut m = speakers("2", "");
    for id in [MOVE, ATTACK, MOVE, MOVE] {
        m.handle(Command::Play(answer(1, id)));
    }
    assert_eq!(
        talking(&m),
        [MOVE, ATTACK, MOVE].map(|id| (Origin::Response(1), id))
    );
    // Any other source still leaves a playing voice alone.
    let mut m = speakers("5", "");
    for _ in 0..3 {
        m.handle(Command::Play(Play::ui(MOVE)));
    }
    assert_eq!(talking(&m), [(Origin::Ui, MOVE)]);
}

#[test]
fn a_waiting_answer_ends_with_its_unit_or_the_battle() {
    for (stop, silent) in [
        (Command::DropResponse(1), false),
        (Command::StopAt(Origin::Response(1)), true),
        (Command::Clear, true),
    ] {
        let mut m = speakers("5", "");
        m.handle(Command::Respond(answer(1, MOVE)));
        m.handle(Command::ServiceEffects);
        m.handle(Command::Respond(answer(1, ATTACK)));
        m.handle(stop);
        assert_eq!(m.active.is_empty(), silent);
        finish(&mut m);
        m.handle(Command::ServiceEffects);
        assert!(m.active.is_empty());
    }
    let mut m = speakers("5", "");
    for unit in [1, 2] {
        m.handle(Command::Respond(answer(unit, MOVE)));
    }
    m.handle(Command::DropResponse(1));
    m.handle(Command::ServiceEffects);
    assert_eq!(talking(&m), [(Origin::Response(2), MOVE)]);
}

#[test]
fn stopped_device_cannot_accumulate_an_entire_soundtrack() {
    let mut mixer = Mixer::new(
        44100,
        Arc::default(),
        Bank::default(),
        Settings::default(),
        Arc::default(),
    );
    mixer.handle(Command::Movie(1));
    for n in 0..90 {
        mixer.handle(Command::MovieData(1, vec![[n; 2]; 2940]));
    }
    let movie = mixer.movie.as_ref().unwrap();
    assert_eq!(movie.frames.len(), 44100 + 2940);
    assert_eq!(movie.frames.back(), Some(&[89; 2]));
    mixer.handle(Command::Clear);
    assert!(mixer.movie.is_none());
}

#[test]
fn movie_volume_changes_do_not_pause_or_replay_queued_audio() {
    use crate::audio::{MoviePort, clock::SampleClock};
    let (tx, rx) = std::sync::mpsc::channel();
    let port = MoviePort { rate: 44100, tx };
    let mut mixer = Mixer::new(
        port.rate,
        Arc::default(),
        Bank::default(),
        Settings::default(),
        Arc::default(),
    );
    let mut clock = SampleClock::default();
    // Four display polls per movie picture. Alternate the signal each second
    // to detect stale samples crossing the mute boundary.
    let mut buf = [[0.; 2]; 256];
    let mut played = 0;
    port.begin(1);
    for poll in 0..60 * 60 {
        let muted = poll / 60 % 2 == 0;
        if poll % 60 == 0 {
            mixer.handle(Command::Adjust(Settings {
                effects: if muted { 0 } else { 100 },
                ..Settings::default()
            }));
        }
        if poll % 4 == 0 {
            let sample = if muted { -16384 } else { 16384 };
            port.send(1, vec![[sample; 2]; port.rate as usize / 15]);
        }
        for cmd in rx.try_iter() {
            mixer.handle(cmd);
        }
        let dt = (poll + 1) * 1000 / 60 - poll * 1000 / 60;
        let mut remaining = clock.frames(f64::from(dt), port.rate);
        while remaining > 0 {
            let n = remaining.min(buf.len());
            mixer.mix(&mut buf[..n]);
            let expected = if muted { 0. } else { 0.5 };
            assert!(buf[..n].iter().all(|s| *s == [expected; 2]));
            remaining -= n;
            played += n;
        }
    }
    assert_eq!(played, 60 * port.rate as usize);
    port.finish(1);
    mixer.handle(rx.try_recv().unwrap());
    mixer.mix(&mut buf);
    assert!(mixer.movie.is_none());
    assert_eq!(buf, [[0.; 2]; 256]);
}
