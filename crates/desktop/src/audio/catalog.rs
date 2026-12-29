use super::source::{Clip, Region, Track};
use crate::library::Library;
use rera21_assets::{audio::parse_idx, ini::Ini};
use std::{collections::HashMap, sync::Arc};

pub(crate) type Id = usize;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Bus {
    Effects,
    Voice,
    Speech,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Utterance {
    #[default]
    Standard,
    Queue,
    Interrupt,
    QueuedInterrupt,
}

pub(super) struct Spec {
    pub utterance: Utterance,
    pub name: String,
    pub clips: Vec<usize>,
    pub bus: Bus,
    pub volume: f32,
    pub min: f32,
    pub range: f32,
    pub priority: u8,
    pub limit: usize,
    pub global: bool,
    pub local: bool,
    pub shroud: bool,
    pub repeat: bool,
    pub cycles: usize,
    pub random: bool,
    pub all: bool,
    pub interrupt: bool,
    pub ambient: bool,
    pub predelay: bool,
    pub attack: usize,
    pub decay: usize,
    pub pitch: [i32; 2],
    pub variation: i32,
    pub delay: [i32; 2],
}
impl Spec {
    pub(super) fn read(
        name: &str,
        entries: &[(String, String)],
        defaults: &[(String, String)],
        bus: Bus,
        clips: Vec<usize>,
    ) -> Self {
        let val = |key: &str| {
            value(entries, key)
                .or_else(|| value(defaults, key))
                .unwrap_or("")
        };
        let number = |key: &str, otherwise: i32| val(key).parse::<i32>().unwrap_or(otherwise);
        let fraction = |k: &str, n| number(k, n).clamp(0, 100) as f32 / 100.;
        let pair = |k: &str| {
            let mut items = tokens(val(k)).filter_map(|v| v.parse::<i32>().ok());
            let a = items.next().unwrap_or(0);
            let b = items.next().unwrap_or(a);
            [a.min(b), a.max(b)]
        };
        let ctl = |flag: &str| tokens(val("Control")).any(|v| v.eq_ignore_ascii_case(flag));
        let kind = |flag: &str| tokens(val("Type")).any(|v| v.eq_ignore_ascii_case(flag));
        // Attack and decay are banks of alternatives, not durations. Even a
        // truncated sample list must leave a playable body between the banks.
        let bank = |key, available| {
            if ctl(key) {
                (number(key, 1).max(1) as usize).min(available)
            } else {
                0
            }
        };
        let attack = bank("Attack", clips.len().saturating_sub(1));
        let decay = bank("Decay", clips.len().saturating_sub(attack + 1));
        let priority = match val("Priority").to_ascii_lowercase().as_str() {
            "lowest" => 0,
            "low" => 1,
            "high" | "important" => 3,
            "critical" => 4,
            _ => 2,
        };
        Self {
            name: name.into(),
            clips,
            bus,
            volume: fraction("Volume", 100),
            min: fraction("MinVolume", 50),
            range: number("Range", 10).max(1) as f32,
            priority,
            limit: number("Limit", 0).max(0) as usize,
            utterance: if kind("queue") {
                Utterance::Queue
            } else if kind("interrupt") {
                Utterance::Interrupt
            } else if kind("queued_interrupt") {
                Utterance::QueuedInterrupt
            } else {
                Utterance::Standard
            },
            global: kind("global"),
            local: kind("local"),
            shroud: kind("shroud"),
            repeat: ctl("loop"),
            cycles: number("Loop", 0).max(0) as usize,
            random: ctl("random"),
            all: ctl("all"),
            interrupt: ctl("interrupt"),
            ambient: ctl("ambient"),
            predelay: ctl("predelay"),
            attack,
            decay,
            pitch: pair("FShift"),
            variation: number("VShift", 0).clamp(0, 100),
            delay: pair("Delay"),
        }
    }
}

#[derive(Default)]
pub(super) struct Catalog {
    pub specs: Vec<Spec>,
    pub names: HashMap<String, Id>,
    pub eva: HashMap<String, [Option<Id>; 3]>,
    pub tracks: HashMap<String, usize>,
    pub list: Vec<usize>,
    pub titles: Vec<String>,
}
#[derive(Default)]
pub(super) struct Bank {
    pub clips: Vec<Clip>,
    pub songs: Vec<Track>,
}
pub(super) fn value<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
}
pub(super) fn tokens(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|x| !x.is_empty())
}
pub(super) fn ini(lib: &Library, files: &[&str]) -> Ini {
    files
        .iter()
        .find_map(|n| Ini::parse(&lib.read(n).ok()?).ok())
        .unwrap_or_default()
}
struct Load<'a> {
    lib: &'a Library,
    bank: Bank,
    cached: HashMap<String, usize>,
}
impl Load<'_> {
    fn add(&mut self, clip: Clip) -> usize {
        let id = self.bank.clips.len();
        self.cached.insert(clip.name.clone(), id);
        self.bank.clips.push(clip);
        id
    }
    fn sample(&mut self, stem: &str) -> Option<usize> {
        let mut file = stem
            .trim_start_matches(['$', '+', '#'])
            .to_ascii_lowercase();
        if file.is_empty() || file == "<none>" {
            return None;
        }
        if !file.ends_with(".wav") {
            file.push_str(".wav");
        }
        if let Some(&id) = self.cached.get(&file) {
            return Some(id);
        }
        let data = Region::find(self.lib, &file)?;
        Some(self.add(Clip {
            name: file,
            data,
            index: None,
            cache: None,
            failed: false,
        }))
    }
    fn index(&mut self) {
        let Some(bag) = Region::find(self.lib, "audio.bag") else {
            return;
        };
        let Some(items) = self
            .lib
            .read("audio.idx")
            .and_then(|bytes| parse_idx(&bytes))
            .ok()
        else {
            return;
        };
        for entry in items {
            let key = entry.name.to_ascii_lowercase();
            if self.cached.contains_key(&key) || self.lib.loose_sample(&key) {
                continue;
            }
            let Some(data) = bag.part(entry.offset, entry.length) else {
                continue;
            };
            self.add(Clip {
                name: key,
                data,
                index: Some(entry),
                cache: None,
                failed: false,
            });
        }
    }
}

impl Catalog {
    pub fn load(lib: &Library, profile: &str) -> (Arc<Self>, Bank) {
        let mut index = Self::default();
        let mut load = Load {
            lib,
            bank: Bank::default(),
            cached: HashMap::new(),
        };
        load.index();
        let md = profile == "yuri";
        let sounds = ini(
            lib,
            if md {
                &["soundmd.ini", "sound.ini"]
            } else {
                &["sound.ini"]
            },
        );
        let defaults = sounds.section("Defaults").unwrap_or_default();
        for (name, props) in sounds.sections() {
            let Some(samples) = value(props, "Sounds") else {
                continue;
            };
            let clips: Vec<_> = tokens(samples).filter_map(|s| load.sample(s)).collect();
            if clips.is_empty() {
                continue;
            }
            let bus = if samples.starts_with('$') {
                Bus::Voice
            } else {
                Bus::Effects
            };
            index
                .names
                .insert(name.to_ascii_lowercase(), index.specs.len());
            index
                .specs
                .push(Spec::read(name, props, defaults, bus, clips));
        }
        for (key, name) in sounds.section("SoundList").unwrap_or_default() {
            if let Some(id) = index.sound(name) {
                index.names.insert(key.to_owned(), id);
            }
        }
        let eva = ini(
            lib,
            if md {
                &["evamd.ini", "eva.ini"]
            } else {
                &["eva.ini"]
            },
        );
        for (name, props) in eva.sections() {
            let ids = ["Allied", "Russian", "Yuri"].map(|k| {
                let clip = load.sample(value(props, k)?)?;
                let id = index.specs.len();
                index
                    .specs
                    .push(Spec::read(name, props, &[], Bus::Speech, vec![clip]));
                Some(id)
            });
            if ids.iter().any(Option::is_some) {
                index.eva.insert(name.to_ascii_lowercase(), ids);
            }
        }
        for (key, name) in eva.section("DialogList").unwrap_or_default() {
            if let Some(ids) = index.eva.get(&name.to_ascii_lowercase()).copied() {
                index.eva.insert(key.to_owned(), ids);
            }
        }
        let themes = ini(
            lib,
            if md {
                &["thememd.ini", "theme.ini"]
            } else {
                &["theme.ini"]
            },
        );
        let labels = crate::menu::load_csf(lib, profile);
        for (_, key) in themes.section("Themes").unwrap_or_default() {
            let Some(fields) = themes.section(key) else {
                continue;
            };
            let Some(stem) = value(fields, "Sound") else {
                continue;
            };
            let repeat = value(fields, "Repeat").is_some_and(yes);
            let Some(song) = Track::read(lib, &format!("{stem}.wav"), repeat) else {
                continue;
            };
            let n = load.bank.songs.len();
            index.tracks.insert(key.to_ascii_lowercase(), n);
            if value(fields, "Normal").is_none_or(yes) {
                let title = value(fields, "Name")
                    .and_then(|s| labels.get(&s.to_ascii_lowercase()))
                    .map_or(key.as_str(), String::as_str);
                let seconds = song.display_seconds();
                index.list.push(n);
                index.titles.push(format!(
                    "{:02} - {} [{}:{:02}]",
                    index.list.len(),
                    title,
                    seconds / 60,
                    seconds % 60
                ));
            }
            load.bank.songs.push(song);
        }
        (Arc::new(index), load.bank)
    }
    pub fn sound(&self, name: &str) -> Option<Id> {
        self.names
            .get(name)
            .or_else(|| self.names.get(&name.to_ascii_lowercase()))
            .copied()
    }
}
pub(super) fn yes(s: &str) -> bool {
    ["yes", "true", "1"]
        .iter()
        .any(|v| v.eq_ignore_ascii_case(s))
}
