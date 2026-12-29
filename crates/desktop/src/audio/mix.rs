mod speech;
use super::catalog::{Bank, Bus, Catalog, Spec};
use super::source::{Music, Pcm};
use super::{Command, Origin, Play, Settings, TrackMode};
use speech::Speech;
use std::{
    collections::VecDeque,
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

/// The attenuator is calibrated in hundredths of a dB, ten dB per
/// doubling of the integer volume. Pan attenuates the opposite side.
fn attenuation(percent: u32) -> f32 {
    if percent == 0 {
        return 0.;
    }
    let hundredths = (1000. * (percent as f32 / 100.).log2()).round();
    10_f32.powf(hundredths / 2000.)
}
fn volume(level: u8, scale: f32) -> f32 {
    // The mixer consumes the high 14 fractional bits of the combined level.
    let level = (level.min(100) as f64 / 100. * f64::from(scale)).clamp(0., 1.);
    let fixed = (level * 16384.).floor() as u32;
    attenuation((fixed * 100) >> 14)
}
fn gains(settings: Settings, bus: Bus, scale: f32, pan: i32) -> [f32; 2] {
    let level = match bus {
        Bus::Effects => settings.effects,
        Bus::Voice | Bus::Speech => settings.voice,
    };
    let v = volume(level, scale);
    let p = attenuation(100 - pan.unsigned_abs().min(100));
    if pan > 0 { [v * p, v] } else { [v, v * p] }
}

struct Random(u64);
impl Random {
    fn index(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 as usize) % n
    }
    fn shuffle(&mut self, clips: &mut [usize]) {
        for i in (1..clips.len()).rev() {
            clips.swap(i, self.index(i + 1));
        }
    }
    fn range(&mut self, [a, b]: [i32; 2]) -> i32 {
        if a >= b {
            a
        } else {
            (i64::from(a) + self.index((i64::from(b) - i64::from(a) + 1) as usize) as i64) as i32
        }
    }
}

pub(super) fn loss_sound<T: Copy>(sounds: &[T], actor: u32, tick: u32) -> Option<T> {
    match sounds {
        [] => None,
        [only] => Some(*only),
        list => {
            let seed = (u64::from(tick) << 32) | u64::from(actor);
            Some(list[Random(seed.wrapping_add(1)).index(list.len())])
        }
    }
}

/// Use an event-local audio draw. Voice or music playback on one client
/// must not change the battle stream or another unit's feedback decision.
pub(super) fn feedback_choice(actor: u32, tick: u32, count: usize) -> Option<usize> {
    let key = (u64::from(tick) << 32) | u64::from(actor);
    let mut rng = Random(key.wrapping_add(1));
    (count != 0 && rng.index(100) < 30).then(|| rng.index(count))
}

/// Frame offset from the start of the output block. A queued voice still
/// owes silence. A continuation already received a shortened output slice.
#[derive(Clone, Copy)]
enum BlockOffset {
    Pending(usize),
    Rendered(usize),
}

impl BlockOffset {
    fn timing(self, delay: usize) -> (usize, usize) {
        match self {
            Self::Pending(frames) => (frames + delay, frames + delay),
            Self::Rendered(frames) => (delay, frames + delay),
        }
    }
}

struct Playing {
    play: Play,
    group: Vec<usize>,
    current: usize,
    cycles: usize,
    sound: Arc<Pcm>,
    cursor: f64,
    release: usize,
    step: f64,
    wait: usize,
    scale: f32,
    gain: [f32; 2],
    ending: bool,
}

impl Playing {
    fn mix(&mut self, output: &mut [[f32; 2]]) -> usize {
        let skip = output.len().min(self.wait);
        self.wait -= skip;
        let mut n = skip;
        for frame in &mut output[skip..] {
            let k = self.cursor as usize;
            if k >= self.sound.frames() {
                let tail = (self.release as f64 - self.cursor).max(0.);
                let frames = ((tail / self.step).ceil() as usize).min(output.len() - n);
                self.cursor += frames as f64 * self.step;
                return n + frames;
            }
            let sample = self.sound.at(k);
            frame[0] += sample[0] * self.gain[0];
            frame[1] += sample[1] * self.gain[1];
            self.cursor += self.step;
            n += 1;
        }
        n
    }
}

pub(super) struct Mixer {
    pub rate: u32,
    pub catalog: Arc<Catalog>,
    bank: Bank,
    settings: Settings,
    active: Vec<Playing>,
    pending: Vec<Play>,
    speech: Speech,
    random: Random,
    music: Option<Music>,
    mode: TrackMode,
    song: Option<usize>,
    current: Arc<AtomicUsize>,
    /// An announcement is playing or waiting for its turn.
    pub speaking: Arc<AtomicBool>,
    music_gain: f32,
    movie: Option<(u64, VecDeque<[i16; 2]>)>,
    movie_gain: f32,
    clock: u64,
    pub log: Option<std::io::BufWriter<std::fs::File>>,
}
impl Mixer {
    pub fn new(
        rate: u32,
        catalog: Arc<Catalog>,
        bank: Bank,
        settings: Settings,
        current: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            rate,
            speech: Speech::new(catalog.specs.len()),
            catalog,
            bank,
            settings,
            current,
            speaking: Default::default(),
            active: Vec::new(),
            pending: Vec::new(),
            random: Random(37817220239),
            music: None,
            mode: TrackMode::Stop,
            song: None,
            music_gain: volume(settings.music, 1.),
            movie: None,
            movie_gain: volume(settings.effects, 1.),
            clock: 0,
            log: None,
        }
    }
    fn order(rng: &mut Random, s: &Spec) -> Vec<usize> {
        let (start, rest) = s.clips.split_at(s.attack);
        let (body, tail) = rest.split_at(rest.len() - s.decay);
        let mut group = Vec::with_capacity(
            usize::from(!start.is_empty())
                + if s.all { body.len() } else { 1 }
                + usize::from(!tail.is_empty()),
        );
        if !start.is_empty() {
            group.push(start[rng.index(start.len())]);
        }
        if s.all {
            let first = group.len();
            group.extend_from_slice(body);
            if s.random {
                rng.shuffle(&mut group[first..]);
            }
        } else {
            group.push(body[if s.random { rng.index(body.len()) } else { 0 }]);
        }
        if !tail.is_empty() {
            group.push(tail[rng.index(tail.len())]);
        }
        group
    }
    fn voice(
        &mut self,
        play: Play,
        group: Vec<usize>,
        i: usize,
        cycles: usize,
        ending: bool,
        offset: BlockOffset,
    ) -> Option<Playing> {
        let index = group[i];
        let spec = &self.catalog.specs[play.id];
        let clip = &mut self.bank.clips[index];
        let sound = clip.decode()?;
        let pitch = self.random.range(spec.pitch).clamp(-99, 400);
        let hz = (u64::from(sound.hz) * (100 + pitch) as u64) / 100;
        let step = hz.max(1) as f64 / self.rate as f64;
        let variation = self.random.range([0, spec.variation]);
        let scale = spec.volume * (1. - variation as f32 / 100.);
        // Voice occupancy ends when the stream releases its last packet.
        // The device refills a quarter second at a time in whole codec blocks.
        let release = if spec.bus == Bus::Voice {
            let samples = clip
                .index
                .as_ref()
                .filter(|e| e.flags & 8 != 0 && e.chunk_size > 0)
                .map_or(sound.frames(), |e| {
                    e.length.div_ceil(e.chunk_size) as usize * e.chunk_size as usize * 2
                        / sound.channels
                });
            let quarter = (sound.hz as usize / 4).max(1);
            samples.div_ceil(quarter) * quarter
        } else {
            sound.frames()
        };
        let gain = gains(self.settings, spec.bus, scale * play.gain, play.pan);
        let delay = if spec.predelay || spec.ambient || cycles > 0 || i > 0 {
            self.random.range(spec.delay).max(0) as u64
        } else {
            0
        };
        let (wait, onset) = offset.timing((delay * u64::from(self.rate) / 1000) as usize);
        if let Some(log) = &mut self.log {
            let _ = writeln!(
                log,
                "{} {} {} {} {:.6} {:.6} {} {:?}",
                self.clock + onset as u64,
                spec.name,
                clip.name,
                hz,
                gain[0],
                gain[1],
                play.pan,
                play.origin
            );
        }
        Some(Playing {
            play,
            group,
            current: i,
            cycles,
            sound,
            cursor: 0.,
            release,
            step,
            wait,
            scale,
            gain,
            ending,
        })
    }
    fn dispatch_speech(&mut self, frames: usize) -> bool {
        while let Some((play, offset)) = self.speech.take(self.clock, frames) {
            let group = Self::order(&mut self.random, &self.catalog.specs[play.id]);
            if let Some(voice) = self.voice(play, group, 0, 0, false, BlockOffset::Pending(offset))
            {
                self.speech.started(play.id);
                self.active.push(voice);
                return true;
            }
        }
        false
    }

    fn start(&mut self, play: Play) {
        let spec = &self.catalog.specs[play.id];
        if spec.bus == Bus::Speech {
            if self
                .speech
                .submit(play, spec.utterance, spec.priority, self.clock)
            {
                self.active
                    .retain(|v| self.catalog.specs[v.play.id].bus != Bus::Speech);
            }
            self.dispatch_speech(1);
            return;
        }
        // A new response can overlap an earlier, different command.
        // Do not restart a still-playing response to the same command.
        if spec.bus == Bus::Voice
            && self
                .active
                .iter()
                .any(|v| v.play.id == play.id && v.cursor < v.release as f64)
        {
            return;
        }
        if spec.repeat
            && self
                .active
                .iter()
                .any(|v| v.play.origin == play.origin && v.play.id == play.id && !v.ending)
        {
            return;
        }
        if spec.limit != 0
            && self.active.iter().filter(|v| v.play.id == play.id).count() >= spec.limit
        {
            if !spec.interrupt {
                return;
            }
            if let Some(i) = self.active.iter().position(|v| v.play.id == play.id) {
                self.active.remove(i);
            }
        }
        let group = Self::order(&mut self.random, spec);
        if let Some(voice) = self.voice(play, group, 0, 0, false, BlockOffset::Pending(0)) {
            self.active.push(voice);
        }
    }
    fn next(&mut self, v: Playing, rendered: usize) -> Option<Playing> {
        let s = &self.catalog.specs[v.play.id];
        if v.ending {
            return None;
        }
        let mut group = v.group;
        let mut cycles = v.cycles;
        let mut i = v.current + 1;
        let end = group.len() - usize::from(s.decay > 0 && s.repeat);
        let mut ending = false;
        if i >= end {
            cycles += 1;
            if s.repeat && (s.cycles == 0 || cycles < s.cycles) {
                i = usize::from(s.attack > 0);
                // A loop repeats only the body. Keep the release sample
                // selected when the voice started.
                if s.random && s.all {
                    self.random.shuffle(&mut group[i..end]);
                }
            } else if i < group.len() {
                ending = true;
            } else {
                return None;
            }
        }
        self.voice(
            v.play,
            group,
            i,
            cycles,
            ending,
            BlockOffset::Rendered(rendered),
        )
    }
    fn stop_origin(&mut self, origin: Origin) {
        let mut i = self.active.len();
        while i > 0 {
            i -= 1;
            if self.active[i].play.origin != origin {
                continue;
            }
            let v = self.active.swap_remove(i);
            if self.catalog.specs[v.play.id].bus == Bus::Speech {
                self.speech.ended(self.clock, self.rate);
            }
            let last = v.group.len() - 1;
            if !v.ending
                && self.catalog.specs[v.play.id].decay > 0
                && last > v.current
                && let Some(mut end) =
                    self.voice(v.play, v.group, last, 0, true, BlockOffset::Pending(0))
            {
                end.wait = 0;
                self.active.push(end);
            }
        }
    }
    fn song(&mut self, mode: TrackMode) {
        let list = &self.catalog.list;
        let n = match mode {
            TrackMode::Stop => None,
            TrackMode::Screen(i) => Some(i),
            TrackMode::List(i) => list.get(i).copied(),
        };
        let playing = n
            .and_then(|i| self.bank.songs.get(i))
            .and_then(|s| s.open());
        if let (Some(i), Some(log)) = (n, &mut self.log) {
            let _ = writeln!(
                log,
                "{} music {} {:.6}",
                self.clock, self.bank.songs[i].name, self.music_gain
            );
        }
        self.current.store(
            match mode {
                TrackMode::List(i) if playing.is_some() => i,
                _ => usize::MAX,
            },
            Ordering::Release,
        );
        self.song = n;
        self.music = playing;
        self.mode = mode;
    }
    fn advance_song(&mut self) {
        let n = self.catalog.list.len();
        let next = match self.mode {
            TrackMode::List(i) if n > 0 => TrackMode::List(if self.settings.repeat {
                i
            } else if self.settings.shuffle && n > 1 {
                (i + 1 + self.random.index(n - 1)) % n
            } else {
                (i + 1) % n
            }),
            TrackMode::Screen(i) if self.bank.songs[i].repeat => self.mode,
            _ => TrackMode::Stop,
        };
        self.song(next);
    }
    pub fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::Play(p) => {
                let spec = &self.catalog.specs[p.id];
                // Single-instance interruptible one-shots supersede an earlier
                // request for the same sound before the next sound service.
                if spec.bus == Bus::Effects && spec.interrupt && spec.limit == 1 && !spec.repeat {
                    if let Some(queued) = self.pending.iter_mut().find(|q| q.id == p.id) {
                        *queued = p;
                    } else {
                        self.pending.push(p);
                    }
                } else {
                    self.start(p);
                }
            }
            Command::ServiceEffects => {
                for i in 0..self.pending.len() {
                    self.start(self.pending[i]);
                }
                self.pending.clear();
            }
            Command::StopAt(origin) => {
                self.pending.retain(|q| q.origin != origin);
                self.stop_origin(origin);
            }
            Command::Clear => {
                self.pending.clear();
                self.active.clear();
                self.speech.clear();
                self.movie = None;
                self.song(TrackMode::Stop);
            }
            Command::Music(mode) => self.song(mode),
            Command::Adjust(s) => {
                self.settings = s;
                self.music_gain = volume(s.music, 1.);
                self.movie_gain = volume(s.effects, 1.);
                for v in &mut self.active {
                    v.gain = gains(
                        s,
                        self.catalog.specs[v.play.id].bus,
                        v.scale * v.play.gain,
                        v.play.pan,
                    );
                }
                if let Some(log) = &mut self.log {
                    let _ = writeln!(
                        log,
                        "{} volume {} {} {}",
                        self.clock, s.effects, s.voice, s.music
                    );
                }
            }
            Command::Position(p) => {
                for q in &mut self.pending {
                    if q.origin == p.origin && q.id == p.id {
                        *q = p;
                    }
                }
                for v in &mut self.active {
                    if v.play.origin == p.origin && v.play.id == p.id {
                        v.play = p;
                        v.gain = gains(
                            self.settings,
                            self.catalog.specs[p.id].bus,
                            v.scale * p.gain,
                            p.pan,
                        );
                    }
                }
            }
            Command::Movie(id) => self.movie = Some((id, VecDeque::new())),
            Command::MovieData(id, chunk) => {
                if let Some((active, queue)) = &mut self.movie
                    && *active == id
                {
                    queue.extend(chunk);
                }
            }
            Command::MovieEnd(id) => {
                if self.movie.as_ref().is_some_and(|(key, _)| *key == id) {
                    self.movie = None;
                }
            }
            Command::Quit => {}
        }
    }
    pub fn mix(&mut self, out: &mut [[f32; 2]]) {
        out.fill([0.; 2]);
        if let Some((_, queue)) = &mut self.movie {
            for frame in out.iter_mut() {
                if let Some([l, r]) = queue.pop_front() {
                    *frame = [l as f32 * self.movie_gain, r as f32 * self.movie_gain];
                }
            }
        } else if let Some(song) = &mut self.music {
            let n = song.render(out, self.rate, self.music_gain);
            if n < out.len() {
                self.advance_song();
                if let Some(song) = &mut self.music {
                    song.render(&mut out[n..], self.rate, self.music_gain);
                }
            }
        }
        let mut i = 0;
        while i < self.active.len() || self.dispatch_speech(out.len()) {
            let mut n = 0;
            loop {
                n += self.active[i].mix(&mut out[n..]);
                if n == out.len() {
                    i += 1;
                    break;
                }
                let v = self.active.swap_remove(i);
                let speech = self.catalog.specs[v.play.id].bus == Bus::Speech;
                if let Some(next) = self.next(v, n) {
                    self.active.push(next);
                    let j = self.active.len() - 1;
                    self.active.swap(i, j);
                } else {
                    if speech {
                        self.speech.ended(self.clock + n as u64, self.rate);
                    }
                    break;
                }
            }
        }
        self.clock += out.len() as u64;
        let speaking = self.speech.queued()
            || self
                .active
                .iter()
                .any(|v| self.catalog.specs[v.play.id].bus == Bus::Speech);
        self.speaking.store(speaking, Ordering::Release);
        for frame in out.iter_mut() {
            for x in frame {
                *x = (*x / 32768.).clamp(-1., 1.);
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod mounted;
