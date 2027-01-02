//! Local presentation only. Sound variation never advances the match RNG.
mod catalog;
mod clock;
mod events;
mod mix;
#[cfg_attr(target_arch = "wasm32", path = "audio/web_output.rs")]
mod output;
mod source;

use crate::library::Library;
use catalog::{Catalog, Id, yes};
use rera21_assets::ini::Ini;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::Sender,
};
#[cfg(not(target_arch = "wasm32"))]
use std::{io::Write, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Settings {
    pub music: u8,
    pub effects: u8,
    pub voice: u8,
    pub shuffle: bool,
    pub repeat: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            music: 40,
            effects: 70,
            voice: 70,
            shuffle: false,
            repeat: false,
        }
    }
}
impl Settings {
    fn overlay(&mut self, ini: &Ini) {
        let get = |k| ini.get("Audio", k);
        let percent = |k, d| {
            get(k)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .map_or(d, |v| (v.clamp(0., 1.) * 100.).round() as u8)
        };
        self.music = percent("ScoreVolume", self.music);
        self.effects = percent("SoundVolume", self.effects);
        self.voice = percent("VoiceVolume", self.voice);
        if let Some(v) = get("IsScoreShuffle") {
            self.shuffle = yes(v);
        }
        if let Some(v) = get("IsScoreRepeat") {
            self.repeat = yes(v);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn save(self, path: &std::path::Path) -> Result<(), String> {
        let dir = path.parent().ok_or("Audio settings folder unavailable")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut f = std::fs::File::create_new(&temp).map_err(|e| e.to_string())?;
        let flag = |v| if v { "yes" } else { "no" };
        let result=writeln!(f,"[Audio]\nSoundVolume={:.2}\nVoiceVolume={:.2}\nScoreVolume={:.2}\nIsScoreShuffle={}\nIsScoreRepeat={}",
            self.effects as f32/100.,self.voice as f32/100.,self.music as f32/100.,flag(self.shuffle),flag(self.repeat))
            .and_then(|_|f.sync_all()).and_then(|_|std::fs::rename(&temp,path));
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result.map_err(|e| e.to_string())
    }
}

/// Identity follows the visual instance. Overlapping animations may share
/// both an authored sound and a location without owning each other's voices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum AnimationKey {
    Mission(u32),
    Placement(u32),
    Attachment(u32, u8),
    Fire(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Origin {
    Animation(AnimationKey),
    Ui,
    CampaignEmblem,
    Actor(u32),
    /// Spoken answer of one unit to its player. Separate from the effects of
    /// the same unit, which may sound at the same time.
    Response(u32),
    Cell(i32, i32),
    Ambient(u32),
    Activity(u32),
    Turret(u32),
    Falling(u32),
    Rotary(u32),
    Charge(u32),
}
#[derive(Clone, Copy)]
struct Play {
    id: Id,
    origin: Origin,
    gain: f32,
    pan: i32,
}
impl Play {
    fn ui(id: Id) -> Self {
        Self {
            id,
            origin: Origin::Ui,
            gain: 1.,
            pan: 0,
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum TrackMode {
    Stop,
    Screen(usize),
    List(usize),
}
/// Held from submission through the final mixer block. A replacement can
/// already be in the queue when the previous emblem finishes playing.
struct EmblemTicket(Arc<AtomicUsize>);

impl EmblemTicket {
    fn acquire(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::AcqRel);
        Self(count.clone())
    }
}

impl Drop for EmblemTicket {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

enum Command {
    ServiceEffects,
    Play(Play),
    /// Speak once the origin is silent. A later answer replaces a waiting one.
    Respond(Play),
    /// The unit is gone. Its waiting answer must not be heard any more.
    DropResponse(u32),
    SkirmishResult {
        verdict: Id,
        defeat: Option<Id>,
    },
    CampaignEmblem(Id, EmblemTicket),
    Position(Play),
    StopAt(Origin),
    Music(TrackMode),
    Adjust(Settings),
    Movie(u64),
    MovieData(u64, Vec<[i16; 2]>),
    MovieFinish(u64),
    MovieEnd(u64),
    Clear,
    #[cfg(any(target_os = "android", target_os = "ios"))]
    WakeOutput,
    #[cfg(not(target_arch = "wasm32"))]
    Quit,
}
#[derive(Clone, Debug)]
pub(crate) struct MoviePort {
    pub rate: u32,
    tx: Sender<Command>,
}
impl MoviePort {
    pub fn begin(&self, id: u64) {
        let _ = self.tx.send(Command::Movie(id));
    }
    pub fn send(&self, id: u64, data: Vec<[i16; 2]>) {
        let _ = self.tx.send(Command::MovieData(id, data));
    }
    /// Normal EOF releases the music bus once the last samples have played.
    pub fn finish(&self, id: u64) {
        let _ = self.tx.send(Command::MovieFinish(id));
    }
    /// Skips and errors discard any remaining samples immediately.
    pub fn end(&self, id: u64) {
        let _ = self.tx.send(Command::MovieEnd(id));
    }
}

// A browser mount is read-only. Keep volume and playlist choices for each
// profile in this page, including when a save load recreates the mixer.
#[cfg(target_arch = "wasm32")]
thread_local! {
    static SESSION_AUDIO: std::cell::Cell<[Option<Settings>; 2]> =
        const { std::cell::Cell::new([None; 2]) };
}

pub(crate) struct Audio {
    settings: Settings,
    #[cfg(not(target_arch = "wasm32"))]
    path: Option<PathBuf>,
    #[cfg(target_arch = "wasm32")]
    profile_slot: usize,
    music_enabled: bool,
    catalog: Arc<Catalog>,
    current: Arc<AtomicUsize>,
    speaking: Arc<AtomicBool>,
    emblem: Option<Arc<AtomicUsize>>,
    out: output::Output,
    cues: events::Cues,
}
impl Audio {
    pub(crate) fn open(lib: &mut Library, profile: &str, _offscreen: bool) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let path = crate::settings::directory().map(|d| {
            d.join(if profile == "ra2" {
                "audio.ini"
            } else {
                "audiomd.ini"
            })
        });
        let mut settings = Settings::default();
        let mut music_enabled = true;
        if let Some(ini) = lib.profile_settings() {
            settings.overlay(&ini);
            music_enabled = ini.get("Audio", "InGameMusic").is_none_or(yes);
        }
        #[cfg(target_arch = "wasm32")]
        let profile_slot = usize::from(profile != "ra2");
        #[cfg(target_arch = "wasm32")]
        if let Some(saved) = SESSION_AUDIO.get()[profile_slot] {
            settings = saved;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = &path
            && let Ok(bytes) = std::fs::read(path)
            && let Ok(ini) = Ini::parse(&bytes)
        {
            settings.overlay(&ini);
        }
        let (catalog, bank) = Catalog::load(lib, profile);
        #[cfg(not(target_arch = "wasm32"))]
        let (rate, audible, device, capture) = {
            let capture = std::env::var_os("RERA21_AUDIO_CAPTURE").map(PathBuf::from);
            let silent = _offscreen
                || cfg!(test)
                || capture.is_some()
                || std::env::var_os("RERA21_AUDIO").is_some_and(|s| s == "silent");
            let device = if silent {
                None
            } else {
                output::Device::open()
                    .map_err(|e| eprintln!("Using silent audio: {e}"))
                    .ok()
            };
            let rate = device.as_ref().map_or(44100, |d| d.rate);
            let audible = device.is_some() || capture.is_some();
            (rate, audible, device, capture)
        };
        // The browser host handles muting, including offscreen rendering.
        #[cfg(target_arch = "wasm32")]
        let (rate, audible) = (44_100, true);
        let current = Arc::new(AtomicUsize::new(usize::MAX));
        let mixer = mix::Mixer::new(rate, catalog.clone(), bank, settings, current.clone());
        // Nobody waits for a mixer that nobody hears.
        let speaking = if audible {
            mixer.speaking.clone()
        } else {
            Default::default()
        };
        #[cfg(not(target_arch = "wasm32"))]
        let out = output::Output::new(mixer, device, capture.as_deref());
        #[cfg(target_arch = "wasm32")]
        let out = output::Output::new(mixer);
        lib.movie_audio = Some(MoviePort {
            rate,
            tx: out.tx.clone(),
        });
        let cues = events::Cues::new(&catalog, lib);
        Self {
            settings,
            #[cfg(not(target_arch = "wasm32"))]
            path,
            #[cfg(target_arch = "wasm32")]
            profile_slot,
            music_enabled,
            catalog,
            current,
            speaking,
            emblem: audible.then(Arc::default),
            out,
            cues,
        }
    }
    fn send(&self, c: Command) {
        let _ = self.out.tx.send(c);
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub fn set_active(&mut self, active: bool) {
        self.out.set_active(active);
    }
    pub fn advance(&mut self, ms: f64) {
        self.out.advance(ms);
    }
    pub fn settings(&self) -> Settings {
        self.settings
    }
    pub fn tracks(&self) -> &[String] {
        &self.catalog.titles
    }
    pub fn current(&self) -> Option<usize> {
        let i = self.current.load(Ordering::Acquire);
        (i < self.catalog.list.len()).then_some(i)
    }
    pub fn adjust(&mut self, s: Settings) {
        if self.settings != s {
            self.settings = s;
            self.send(Command::Adjust(s));
        }
    }
    #[cfg(target_arch = "wasm32")]
    pub fn persist(&self) -> Result<(), String> {
        let mut slots = SESSION_AUDIO.get();
        slots[self.profile_slot] = Some(self.settings);
        SESSION_AUDIO.set(slots);
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn persist(&self) -> Result<(), String> {
        self.settings.save(
            self.path
                .as_deref()
                .ok_or("Missing audio settings folder")?,
        )
    }
    /// An announcement is playing or waiting for its turn.
    pub fn speaking(&self) -> bool {
        self.speaking.load(Ordering::Acquire)
    }
    pub fn campaign_emblem(&self, key: &'static str) {
        let Some(count) = &self.emblem else {
            return;
        };
        if let Some(id) = self.catalog.sound(key) {
            self.send(Command::CampaignEmblem(id, EmblemTicket::acquire(count)));
        } else {
            self.send(Command::StopAt(Origin::CampaignEmblem));
        }
    }

    pub fn emblem_playing(&self) -> bool {
        self.emblem
            .as_ref()
            .is_some_and(|count| count.load(Ordering::Acquire) != 0)
    }

    /// Silence the battle before a film.
    pub fn hush(&mut self) {
        self.clear_battle_audio();
    }
    pub fn stop_music(&self) {
        self.send(Command::Music(TrackMode::Stop));
    }
    pub fn play_track(&self, i: usize) {
        if i < self.catalog.list.len() {
            self.send(Command::Music(TrackMode::List(i)));
        }
    }
    pub fn screen(&mut self, key: &str) {
        self.clear_battle_audio();
        if let Some(&idx) = self.catalog.tracks.get(key) {
            self.send(Command::Music(TrackMode::Screen(idx)));
        }
    }
    pub fn dropdown_change<T: Eq>(&self, before: Option<T>, after: Option<T>) {
        if before != after {
            if before.is_some() {
                self.general("guicomboclosesound");
            }
            if after.is_some() {
                self.general("guicomboopensound");
            }
        }
    }

    pub fn general(&self, key: &str) {
        if let Some(&id) = self
            .cues
            .general
            .get(key)
            .or_else(|| self.cues.general.get(&key.to_ascii_lowercase()))
        {
            self.send(Command::Play(Play::ui(id)));
        }
    }
    fn announcement(&self, key: &str) -> Option<Id> {
        self.catalog.eva.get(key)?[self.cues.side]
    }

    pub fn eva(&self, key: &str) {
        if let Some(id) = self.announcement(key) {
            self.send(Command::Play(Play::ui(id)));
        }
    }

    pub fn skirmish_result(&self, won: bool) {
        let key = if won {
            "eva_youarevictorious"
        } else {
            "eva_youhavelost"
        };
        if let Some(verdict) = self.announcement(key) {
            self.send(Command::SkirmishResult {
                verdict,
                defeat: self.announcement("eva_playerdefeated"),
            });
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires standard Yuri audio archives in RERA21_ASSETS"]
    fn mounted_bridge_and_radar_sounds_reach_the_silent_mixer() {
        use std::fs;
        let root = PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
        let lib = Library::open(&[root], "yuri").unwrap();
        let dir = std::env::temp_dir().join(format!("rera21-radar-mix-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let settings = Settings::default();
        let (catalog, bank) = Catalog::load(&lib, "yuri");
        let current = Arc::new(AtomicUsize::new(usize::MAX));
        let mixer = mix::Mixer::new(44100, catalog.clone(), bank, settings, current.clone());
        let mut audio = Audio {
            settings,
            current,
            speaking: Default::default(),
            emblem: None,
            cues: events::Cues::new(&catalog, &lib),
            catalog,
            path: None,
            music_enabled: false,
            out: output::Output::new(mixer, None, Some(&dir)),
        };
        let land = crate::terrain::test_terrain_with_map(4, 4, [0, 0, 4, 4], vec![(3, 3, 0, 0)]);
        for enabled in [true, false] {
            audio.radar_change(enabled);
            audio.advance(2000.);
        }
        for side in 0..3 {
            audio.cues.side = side;
            audio.bridge_repaired((3, 3), true, &land, (0, 0));
            audio.advance(2000.);
        }
        audio.bridge_repaired((3, 3), false, &land, (0, 0));
        audio.advance(2000.);
        drop(audio);

        let log = fs::read_to_string(dir.join("events.tsv")).unwrap();
        let pcm = fs::read(dir.join("mix.s16le")).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        let clips: Vec<_> = log
            .lines()
            .map(|s| s.split_whitespace().nth(2).unwrap())
            .collect();
        assert_eq!(
            clips,
            [
                "uradaron.wav",
                "uradarof.wav",
                "ceva046.wav",
                "urepair.wav",
                "csof046.wav",
                "urepair.wav",
                "cyur046.wav",
                "urepair.wav",
                "urepair.wav",
            ]
        );
        assert_eq!(pcm.len(), 6 * 44100 * 2 * 4);
        for block in pcm.as_chunks::<{ 44100 * 2 * 4 }>().0 {
            assert!(block.iter().any(|&byte| byte != 0));
        }
    }

    #[test]
    #[ignore = "requires standard Yuri audio archives in RERA21_ASSETS"]
    fn mounted_placement_loop_releases_only_its_own_voice() {
        use std::fs;
        let root = PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
        let lib = Library::open(&[root], "yuri").unwrap();
        let dir = std::env::temp_dir().join(format!("rera21-anim-mix-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let settings = Settings::default();
        let (catalog, bank) = Catalog::load(&lib, "yuri");
        let current = Arc::new(AtomicUsize::new(usize::MAX));
        let mixer = mix::Mixer::new(44100, catalog.clone(), bank, settings, current.clone());
        let mut audio = Audio {
            settings,
            current,
            speaking: Default::default(),
            emblem: None,
            cues: events::Cues::new(&catalog, &lib),
            catalog,
            path: None,
            music_enabled: false,
            out: output::Output::new(mixer, None, Some(&dir)),
        };
        let first = (AnimationKey::Placement(1), "CHRONOAR", (410, 450));
        let second = (AnimationKey::Placement(2), "CHRONOAR", (430, 450));
        audio.general("chronoplacement");
        audio.animation_sounds([first]);
        audio.advance(100.);
        audio.animation_sounds([first, second]);
        audio.advance(100.);
        audio.animation_sounds([second]);
        audio.advance(2100.);
        audio.animation_sounds([]);
        audio.advance(100.);
        audio.screen("no-music");
        audio.animation_sounds([first]);
        audio.advance(100.);
        audio.animation_sounds([]);
        audio.advance(100.);
        drop(audio);

        let log = fs::read_to_string(dir.join("events.tsv")).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        let clips = |source: &str| {
            log.lines()
                .filter(|s| s.ends_with(source))
                .filter_map(|s| s.split_whitespace().nth(2))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            clips("Animation(Placement(1))"),
            ["schrlo1.wav", "schrlo3.wav", "schrlo1.wav", "schrlo3.wav",]
        );
        let holding = clips("Animation(Placement(2))");
        assert_eq!(holding[0], "schrlo1.wav");
        assert!(holding[1].starts_with("schrlo2"));
        assert_eq!(holding.last().copied(), Some("schrlo3.wav"));
        let ui = clips(" Ui");
        assert_eq!(ui[0], "schrlo1.wav");
        assert!(ui[1].starts_with("schrlo2"));
        assert!(!ui.contains(&"schrlo3.wav"));
    }

    #[test]
    fn audio_settings_round_trip_without_modifying_game_data() {
        let dir = std::env::temp_dir().join(format!("rera21-sound-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("audio.ini");
        let s = Settings {
            music: 0,
            effects: 100,
            voice: 64,
            repeat: true,
            shuffle: true,
        };
        s.save(&path).unwrap();
        let mut copy = Settings::default();
        copy.overlay(&Ini::parse(&std::fs::read(&path).unwrap()).unwrap());
        assert_eq!(copy, s);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
#[ignore = "requires mounted movies in RERA21_ASSETS"]
fn mounted_clip_sends_pcm_and_stops_with_video() {
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };
    let root = PathBuf::from(std::env::var_os("RERA21_ASSETS").unwrap());
    let mut lib = Library::open(&[root], "yuri").unwrap();
    let (tx, rx) = mpsc::channel();
    lib.movie_audio = Some(MoviePort { rate: 44100, tx });
    let mut clip = crate::menu::MovieClip::open(&lib, "renegade.bik").unwrap();
    let Command::Movie(key) = rx.recv_timeout(Duration::from_secs(1)).unwrap() else {
        panic!("missing start")
    };
    let mut canvas = crate::canvas::Canvas::new();
    let begin = Instant::now();
    let mut frames = 0;
    let mut peak = 0;
    for i in 0..300 {
        assert!(begin.elapsed() < Duration::from_secs(12));
        let playing = clip.draw(&mut canvas, i * 50, false);
        for cmd in rx.try_iter() {
            if let Command::MovieData(id, samples) = cmd {
                assert_eq!(key, id);
                frames += samples.len();
                for [l, r] in samples {
                    peak = peak.max(l.unsigned_abs()).max(r.unsigned_abs());
                }
            }
        }
        if !playing || (frames > 44100 && peak > 100) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(clip);
    assert!(
        frames > 44100 && peak > 100,
        "{frames} silent frames, peak {peak}"
    );
    assert!(
        rx.try_iter()
            .any(|cmd| matches!(cmd,Command::MovieEnd(id) if id==key))
    );
}
