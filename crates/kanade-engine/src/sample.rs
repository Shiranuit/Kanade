//! Recordings: reading files and bringing them to the engine's rate.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::SystemTime;

use kanade_core::{Error, Result, fail};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as Decode;
use symphonia::core::formats::{TrackType, probe::Hint};
use symphonia::core::io::{MediaSource, MediaSourceStream};

/// A recording in memory. Mono files share one buffer for both sides.
#[derive(Debug, Clone)]
pub struct Sample {
    pub rate: u32,
    pub left: Arc<[f32]>,
    pub right: Arc<[f32]>,
}

/// Where the sound of an MP4 file begins and how long it is, in seconds. Encoders add silence at both ends, and the file
/// says how much. Only the usual case is known, one stretch of the first track with sound.
fn kept_part(data: &[u8]) -> Option<(f64, f64)> {
    fn inside<'a>(data: &'a [u8], name: &'a [u8; 4]) -> impl Iterator<Item = &'a [u8]> {
        let mut rest = data;
        std::iter::from_fn(move || {
            while rest.len() >= 8 {
                let size = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
                // Zero: until the end. One: a longer number follows.
                let (head, size) = match size { 0 => (8, rest.len()), 1 => (16, u64::from_be_bytes(rest.get(8..16)?.try_into().unwrap()) as usize), n => (8, n) };
                if size < head || size > rest.len() { return None }
                let (this, next) = rest.split_at(size);
                rest = next;
                if this[4..8] == *name { return Some(&this[head..]) }
            }
            None
        })
    }
    let number = |d: &[u8], at: usize, wide: bool| Some(if wide { i64::from_be_bytes(d.get(at..at + 8)?.try_into().unwrap()) } else { i32::from_be_bytes(d.get(at..at + 4)?.try_into().unwrap()) as i64 });
    // The first byte tells whether times take 64 bits.
    let clock = |d: &[u8]| { let wide = *d.first()? == 1; number(d, if wide { 20 } else { 12 }, false).filter(|n| *n > 0).map(|n| n as f64) };
    let moov = inside(data, b"moov").next()?;
    let whole = clock(inside(moov, b"mvhd").next()?)?;
    let trak = inside(moov, b"trak").find(|t| inside(t, b"mdia").next().and_then(|m| inside(m, b"hdlr").next()).is_some_and(|h| h.get(8..12) == Some(b"soun")))?;
    let own = clock(inside(inside(trak, b"mdia").next()?, b"mdhd").next()?)?;
    let elst = inside(inside(trak, b"edts").next()?, b"elst").next()?;
    let wide = *elst.first()? == 1;
    if number(elst, 4, false)? != 1 { return None }
    let (long, from) = (number(elst, 8, wide)?, number(elst, if wide { 16 } else { 12 }, wide)?);
    (long > 0 && from >= 0).then(|| (from as f64 / own, long as f64 / whole))
}

/// Some WAV files, such as many that come with FL Studio, only wrap an Ogg file.
fn ogg_inside(d: &[u8]) -> Option<&[u8]> {
    let mut at = 12;
    if d.get(..4)? != b"RIFF" { return None }
    loop {
        let long = u32::from_le_bytes(d.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let body = d.get(at + 8..)?;
        if d.get(at..at + 4)? == b"data" { return Some(&body[..long.min(body.len())]).filter(|b| b.starts_with(b"OggS")) }
        at += 8 + long.next_multiple_of(2);
    }
}

/// Some programs write more into the head of a WAV file than belongs there, and strict readers then refuse it. Takes that out,
/// and says whether there was any.
pub fn mend_wav(data: &mut Vec<u8>) -> bool {
    if data.len() < 12 || &data[..4] != b"RIFF" || &data[8..12] != b"WAVE" { return false }
    let number = |d: &[u8], at: usize| d.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let mut at = 12;
    while let Some(size) = number(data, at + 4) {
        let next = at.saturating_add(8).saturating_add(size).saturating_add(size % 2);
        if next > data.len() { return false }
        if &data[at..at + 4] == b"fmt " {
            // Plain samples need 16 bytes. Anything else names its kind there.
            if size <= 16 || matches!(size, 18 | 40) || !matches!(data[at + 8..at + 10], [1, 0]) { return false }
            data.drain(at + 24..next);
            data[at + 4..at + 8].copy_from_slice(&16u32.to_le_bytes());
            let whole = data.len() as u32 - 8;
            data[4..8].copy_from_slice(&whole.to_le_bytes());
            return true;
        }
        at = next;
    }
    false
}

impl Sample {
    pub fn len(&self) -> usize {
        self.left.len()
    }
    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
    }
    pub fn seconds(&self) -> f64 {
        self.len() as f64 / self.rate as f64
    }

    pub fn read(path: &Path) -> Result<Self> {
        if path.extension().is_some_and(|e| e == "sound") {
            let r = crate::reel::Reel::open(path)?;
            let [left, right] = r.read(0..r.len)?;
            return Ok(Self { rate: r.rate, left: left.into(), right: right.into() });
        }
        let bad = |e: &dyn std::fmt::Display| Error(format!("Could not read {}: {e}", path.display()));
        let file = std::fs::File::open(path).map_err(|e| bad(&e))?;
        let ending = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ["m4a", "mp4", "m4b"].iter().any(|e| ending.eq_ignore_ascii_case(e)) {
            let data = std::fs::read(path).map_err(|e| bad(&e))?;
            let part = kept_part(&data);
            let all = Self::of(std::io::Cursor::new(data), ending).map_err(|e| bad(&e))?;
            return Ok(match part { Some((from, long)) => all.part(from, long), None => all });
        }
        Self::of(file, ending).or_else(|e| {
            if !ending.eq_ignore_ascii_case("wav") { return Err(e) }
            let mut data = std::fs::read(path)?;
            if let Some(ogg) = ogg_inside(&data) { return Self::of(std::io::Cursor::new(ogg.to_vec()), "ogg") }
            if mend_wav(&mut data) { Self::of(std::io::Cursor::new(data), ending) } else { Err(e) }
        }).map_err(|e| bad(&e))
    }
    /// Reads a sound file from anywhere. `ending` is what its name would end with.
    pub fn of(file: impl MediaSource + 'static, ending: &str) -> Result<Self> {
        let bad = |e: &dyn std::fmt::Display| Error(e.to_string());
        let mut hint = Hint::new();
        if !ending.is_empty() { hint.with_extension(ending); }
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut format = symphonia::default::get_probe().probe(&hint, stream, Default::default(), Default::default()).map_err(|e| bad(&e))?;
        let track = format.default_track(TrackType::Audio).ok_or_else(|| bad(&"it has no sound"))?;
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| bad(&"it has no sound"))?;
        let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).map_err(|e| bad(&e))?;
        let id = track.id;
        let (mut left, mut right, mut block, mut rate, mut stereo) = (vec![], vec![], Vec::<f32>::new(), 0, false);
        loop {
            let packet = match format.next_packet() {
                Ok(Some(p)) => p,
                // A cut-off file still gives what it has.
                Ok(None) | Err(Decode::IoError(_)) => break,
                Err(e) => return Err(bad(&e)),
            };
            if packet.track_id != id {
                continue;
            }
            match decoder.decode(&packet) {
                Ok(audio) => {
                    rate = audio.spec().rate();
                    let channels = audio.spec().channels().count().max(1);
                    stereo |= channels > 1;
                    block.resize(audio.samples_interleaved(), 0.0);
                    audio.copy_to_slice_interleaved(&mut block);
                    for frame in block.chunks_exact(channels) {
                        left.push(frame[0]);
                        right.push(frame[channels.min(2) - 1]);
                    }
                }
                Err(Decode::DecodeError(_)) => continue,
                Err(e) => return Err(bad(&e)),
            }
        }
        if left.is_empty() || rate == 0 {
            return fail("it contains no sound");
        }
        let left: Arc<[f32]> = left.into();
        let right = if stereo { right.into() } else { left.clone() };
        Ok(Self { rate, left, right })
    }

    /// From one second to another, as far as there is sound.
    fn part(self, from: f64, long: f64) -> Self {
        let at = |s: f64| ((s * self.rate as f64).round() as usize).min(self.left.len());
        let r = at(from)..at(from + long);
        if r.is_empty() || r.len() == self.left.len() { return self }
        let left: Arc<[f32]> = self.left[r.clone()].into();
        let right = if Arc::ptr_eq(&self.left, &self.right) { left.clone() } else { self.right[r].into() };
        Self { rate: self.rate, left, right }
    }

    pub fn at_rate(self, rate: u32) -> Self {
        if rate == self.rate {
            return self;
        }
        let left: Arc<[f32]> = resample(&self.left, self.rate, rate).into();
        let right = if Arc::ptr_eq(&self.left, &self.right) { left.clone() } else { resample(&self.right, self.rate, rate).into() };
        Self { rate, left, right }
    }

    /// Lowest and highest value in each of `count` equal parts, for drawing.
    pub fn peaks(&self, count: usize) -> Vec<(f32, f32)> {
        let n = self.len();
        (0..count)
            .map(|i| {
                let (a, b) = (i * n / count, ((i + 1) * n / count).max(i * n / count + 1).min(n));
                self.left[a..b].iter().chain(&self.right[a..b]).fold((0f32, 0f32), |m, x| (m.0.min(*x), m.1.max(*x)))
            })
            .collect()
    }
}

/// The filters to go from one rate to another. Each new sample lies `down / up` old ones after the last, so there are only
/// `up` places between two old samples, and a filter of `2 * half` numbers for each.
struct Steps {
    up: usize,
    down: usize,
    half: usize,
    table: Vec<f32>,
}

impl Steps {
    fn new(from: u32, to: u32) -> Self {
        const HALF: usize = 24;
        let (mut a, mut b) = (from.max(1), to.max(1));
        while b != 0 { (a, b) = (b, a % b) }
        let (up, down) = ((to.max(1) / a) as usize, (from.max(1) / a) as usize);
        let ratio = up as f64 / down as f64;
        let cutoff = ratio.min(1.0) * 0.97;
        // Going down needs a wider filter to keep the removed treble from folding back. In eights, as they are worked out.
        let half = ((HALF as f64 / ratio.min(1.0)).ceil() as usize).next_multiple_of(4);
        let bessel = |x: f64| (1..25).fold((1.0, 1.0), |(sum, term): (f64, f64), k| { let t = term * (x / 2.0 / k as f64).powi(2); (sum + t, t) }).0;
        let whole = bessel(9.0);
        let table = (0..up).flat_map(|p| (0..2 * half).map(move |i| (p, i))).map(|(p, i)| {
            let t = i as f64 - (half as f64 - 1.0) - p as f64 / up as f64;
            let sinc = if t.abs() < 1e-9 { cutoff } else { (std::f64::consts::PI * t * cutoff).sin() / (std::f64::consts::PI * t) };
            let w = (1.0 - (t / half as f64).powi(2)).max(0.0).sqrt();
            (sinc * bessel(9.0 * w) / whole) as f32
        }).collect();
        Self { up, down, half, table }
    }
    /// Made once for each pair of rates, as an instrument may have hundreds of recordings.
    fn of(from: u32, to: u32) -> Arc<Self> {
        static MADE: LazyLock<Mutex<HashMap<(u32, u32), Arc<Steps>>>> = LazyLock::new(Mutex::default);
        let look = || MADE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = look().get(&(from, to)) { return s.clone() }
        let new = Arc::new(Self::new(from, to));
        // Rates that have little in common need a large table, which is not worth keeping.
        if new.table.len() < 1 << 22 { look().insert((from, to), new.clone()); }
        new
    }
    /// `x` has silence on both sides, as far as the filters reach.
    #[inline(always)]
    fn run(&self, x: &[f32], out: &mut [f32]) {
        let (wide, mut base, mut place) = (2 * self.half, 1, 0);
        for out in out {
            let (Some(x), Some(a)) = (x.get(base..base + wide), self.table.get(place * wide..(place + 1) * wide)) else { break };
            let mut sum = [0.0f32; 8];
            for (x, a) in x.as_chunks::<8>().0.iter().zip(a.as_chunks::<8>().0) { for i in 0..8 { sum[i] += x[i] * a[i] } }
            *out = sum.iter().sum();
            place += self.down;
            base += place / self.up;
            place %= self.up;
        }
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn run_wide(&self, x: &[f32], out: &mut [f32]) {
        self.run(x, out)
    }
}

/// Changes the sample rate with a windowed-sinc filter (about 90 dB clean).
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    let steps = Steps::of(from, to);
    let mut long = vec![0.0; x.len() + 2 * steps.half + 2];
    long[steps.half..][..x.len()].copy_from_slice(x);
    let mut out = vec![0.0; (x.len() * steps.up).div_ceil(steps.down)];
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: the processor was asked whether it can.
        unsafe { steps.run_wide(&long, &mut out) };
        return out;
    }
    steps.run(&long, &mut out);
    out
}

/// How many recordings are being made ready, and how many of them are.
#[derive(Debug, Default)]
pub struct Loading {
    pub done: AtomicUsize,
    pub all: AtomicUsize,
}

type Known<T> = Mutex<HashMap<(PathBuf, u32, Option<SystemTime>), Weak<T>>>;
static SAMPLES: LazyLock<Known<Sample>> = LazyLock::new(Mutex::default);
static FONTS: LazyLock<Known<rustysynth::SoundFont>> = LazyLock::new(Mutex::default);

/// What is in memory already for another song or export is used again.
fn shared<T>(known: &Known<T>, path: &Path, rate: u32, load: impl FnOnce() -> Result<T>) -> Result<Arc<T>> {
    let key = (path.to_owned(), rate, std::fs::metadata(path).and_then(|m| m.modified()).ok());
    let look = || known.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(x) = look().get(&key).and_then(Weak::upgrade) { return Ok(x) }
    let x = Arc::new(load()?);
    let mut k = look();
    k.retain(|_, w| w.strong_count() > 0);
    k.insert(key, Arc::downgrade(&x));
    Ok(x)
}

/// Recordings and sound fonts already loaded, at one rate. They stay loaded, so nothing is freed while playing.
pub struct Library {
    pub rate: u32,
    /// How many files are read at once.
    pub cores: usize,
    pub loading: Arc<Loading>,
    samples: HashMap<PathBuf, Arc<Sample>>,
    reversed: HashMap<PathBuf, Arc<Sample>>,
    fonts: HashMap<PathBuf, Arc<rustysynth::SoundFont>>,
    packs: HashMap<String, Arc<crate::packs::Pack>>,
}

impl Library {
    pub fn new(rate: u32) -> Self {
        Self { rate, cores: std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4), loading: Arc::default(), samples: HashMap::new(), reversed: HashMap::new(), fonts: HashMap::new(), packs: HashMap::new() }
    }
    /// Holds a recorded instrument, so that it is there at once when it is wanted again. One that is not here is told by the node that plays it.
    pub fn hold(&mut self, name: &str) {
        if self.packs.contains_key(name) { return }
        if let Ok(p) = crate::packs::load(name, self.rate, self.cores) { self.packs.insert(name.to_owned(), p); }
    }
    /// Reads many recordings at once. What cannot be read is told by `sample`.
    pub fn fetch<'a>(&mut self, paths: impl Iterator<Item = &'a PathBuf>) {
        let mut seen = HashSet::new();
        let list: Vec<&PathBuf> = paths.filter(|p| !self.samples.contains_key(*p) && seen.insert(*p)).collect();
        if list.len() < 2 { return }
        let (rate, next, loading) = (self.rate, AtomicUsize::new(0), self.loading.clone());
        loading.done.store(0, Relaxed);
        loading.all.store(list.len(), Relaxed);
        let work = || {
            let mut mine = vec![];
            while let Some(p) = list.get(next.fetch_add(1, Relaxed)) {
                if let Ok(s) = shared(&SAMPLES, p, rate, || Ok(Sample::read(p)?.at_rate(rate))) { mine.push(((*p).clone(), s)) }
                loading.done.fetch_add(1, Relaxed);
            }
            mine
        };
        let found: Vec<_> = std::thread::scope(|s| {
            let all: Vec<_> = (0..self.cores.clamp(1, list.len())).map(|_| s.spawn(work)).collect();
            // One that broke down leaves its files to `sample`.
            all.into_iter().filter_map(|t| t.join().ok()).flatten().collect()
        });
        self.samples.extend(found);
        loading.all.store(0, Relaxed);
    }
    pub fn sample(&mut self, path: &Path) -> Result<Arc<Sample>> {
        if let Some(s) = self.samples.get(path) {
            return Ok(s.clone());
        }
        let rate = self.rate;
        let s = shared(&SAMPLES, path, rate, || Ok(Sample::read(path)?.at_rate(rate)))?;
        self.samples.insert(path.to_owned(), s.clone());
        Ok(s)
    }
    /// The recording, from end to beginning if asked.
    pub fn turned(&mut self, path: &Path, reverse: bool) -> Result<Arc<Sample>> {
        if !reverse {
            return self.sample(path);
        }
        if let Some(s) = self.reversed.get(path) {
            return Ok(s.clone());
        }
        let s = self.sample(path)?;
        let turn = |x: &[f32]| -> Arc<[f32]> { x.iter().rev().copied().collect() };
        let left = turn(&s.left);
        let right = if Arc::ptr_eq(&s.left, &s.right) { left.clone() } else { turn(&s.right) };
        let s = Arc::new(Sample { rate: s.rate, left, right });
        self.reversed.insert(path.to_owned(), s.clone());
        Ok(s)
    }
    pub fn font(&mut self, path: &Path) -> Result<Arc<rustysynth::SoundFont>> {
        if let Some(s) = self.fonts.get(path) {
            return Ok(s.clone());
        }
        let font = shared(&FONTS, path, 0, || {
            let file = std::fs::File::open(path).map_err(|e| Error(format!("Could not open {}: {e}", path.display())))?;
            rustysynth::SoundFont::new(&mut std::io::BufReader::new(file)).map_err(|e| Error(format!("{} is not a usable SoundFont: {e:?}", path.display())))
        })?;
        self.fonts.insert(path.to_owned(), font.clone());
        Ok(font)
    }
    /// Forgets a file, so the next use reads it again.
    pub fn forget(&mut self, path: &Path) {
        self.samples.remove(path);
        self.reversed.remove(path);
        self.fonts.remove(path);
    }
}
