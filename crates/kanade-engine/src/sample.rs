//! Recordings: reading files and bringing them to the engine's rate.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::SystemTime;

use kanade_core::{Error, Result, fail};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as Decode;
use symphonia::core::formats::{TrackType, probe::Hint};
use symphonia::core::io::MediaSourceStream;

/// A recording in memory. Mono files share one buffer for both sides.
#[derive(Debug, Clone)]
pub struct Sample {
    pub rate: u32,
    pub left: Arc<[f32]>,
    pub right: Arc<[f32]>,
}

/// Begins every file made by [`Sample::keep`].
const KEPT: &[u8; 8] = b"kanade 1";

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

    /// Writes sound to a file that is read again without any work. Silence around it is left out.
    pub fn keep(path: &Path, sound: &[Vec<f32>; 2], rate: u32) -> Result<()> {
        let n = sound[0].len().min(sound[1].len());
        let first = (0..n).find(|i| sound[0][*i] != 0.0 || sound[1][*i] != 0.0).unwrap_or(n);
        let last = (first..n).rev().find(|i| sound[0][*i].abs().max(sound[1][*i].abs()) > 1e-6).map_or(first, |i| i + 1);
        // A moment of silence at the end, where a recording would be faded.
        let len = if last > first { last - first + 128 } else { 0 };
        let mut d = Vec::with_capacity(32 + len * 8);
        d.extend_from_slice(KEPT);
        for x in [rate as u64, first as u64, len as u64] { d.extend_from_slice(&x.to_le_bytes()) }
        for s in sound { for i in first..first + len { d.extend_from_slice(&if i < last { s[i] } else { 0.0 }.to_le_bytes()) } }
        // Under another name first, so that nobody reads half of it.
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let temp = path.with_extension(format!("{}-{}", std::process::id(), COUNT.fetch_add(1, Relaxed)));
        std::fs::write(&temp, d)?;
        std::fs::rename(&temp, path)?;
        Ok(())
    }
    /// Rate, first sample and length of a file made by `keep`.
    pub fn kept_size(path: &Path) -> Result<(u32, usize, usize)> {
        use std::io::Read;
        let mut head = [0u8; 32];
        std::fs::File::open(path)?.read_exact(&mut head)?;
        if head[..8] != *KEPT { return fail(format!("{} is not a kept sound", path.display())) }
        let x = |i: usize| u64::from_le_bytes(std::array::from_fn(|k| head[8 + i * 8 + k]));
        Ok((x(0) as u32, x(1) as usize, x(2) as usize))
    }
    fn kept(path: &Path) -> Result<Self> {
        let (rate, _, len) = Self::kept_size(path)?;
        let d = std::fs::read(path)?;
        if d.len() != 32 + len * 8 { return fail(format!("{} is damaged", path.display())) }
        let side = |i: usize| -> Arc<[f32]> { d[32 + i * len * 4..][..len * 4].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect() };
        Ok(Self { rate, left: side(0), right: side(1) })
    }

    pub fn read(path: &Path) -> Result<Self> {
        if path.extension().is_some_and(|e| e == "sound") { return Self::kept(path) }
        let bad = |e: &dyn std::fmt::Display| Error(format!("Could not read {}: {e}", path.display()));
        let file = std::fs::File::open(path).map_err(|e| bad(&e))?;
        let mut hint = Hint::new();
        if let Some(e) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(e);
        }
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
            return fail(format!("{} contains no sound", path.display()));
        }
        let left: Arc<[f32]> = left.into();
        let right = if stereo { right.into() } else { left.clone() };
        Ok(Self { rate, left, right })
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

/// Changes the sample rate with a windowed-sinc filter (about 90 dB clean).
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    const HALF: usize = 24;
    const PHASES: usize = 512;
    let ratio = to as f64 / from as f64;
    let cutoff = ratio.min(1.0) * 0.97;
    // Going down needs a wider filter to keep the removed treble from folding back.
    let half = (HALF as f64 / ratio.min(1.0)).ceil() as usize;
    let bessel = |x: f64| (1..25).fold((1.0, 1.0), |(sum, term): (f64, f64), k| { let t = term * (x / 2.0 / k as f64).powi(2); (sum + t, t) }).0;
    let table: Vec<f32> = (0..=PHASES)
        .flat_map(|p| {
            (0..2 * half).map(move |i| (p, i))
        })
        .map(|(p, i)| {
            let t = i as f64 - (half as f64 - 1.0) - p as f64 / PHASES as f64;
            let sinc = if t.abs() < 1e-9 { cutoff } else { (std::f64::consts::PI * t * cutoff).sin() / (std::f64::consts::PI * t) };
            let w = (1.0 - (t / half as f64).powi(2)).max(0.0).sqrt();
            (sinc * bessel(9.0 * w) / bessel(9.0)) as f32
        })
        .collect();
    let out = (x.len() as f64 * ratio).ceil() as usize;
    (0..out)
        .map(|n| {
            let pos = n as f64 / ratio;
            let base = pos.floor() as isize;
            let phase = (pos - base as f64) * PHASES as f64;
            let (p, f) = (phase as usize, phase.fract() as f32);
            let (a, b) = (&table[p * 2 * half..(p + 1) * 2 * half], &table[(p + 1).min(PHASES) * 2 * half..][..2 * half]);
            let first = base - (half as isize - 1);
            let mut sum = 0.0;
            for i in 0..2 * half {
                if let Some(v) = usize::try_from(first + i as isize).ok().and_then(|k| x.get(k)) {
                    sum += v * (a[i] + (b[i] - a[i]) * f);
                }
            }
            sum
        })
        .collect()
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
    samples: HashMap<PathBuf, Arc<Sample>>,
    reversed: HashMap<PathBuf, Arc<Sample>>,
    fonts: HashMap<PathBuf, Arc<rustysynth::SoundFont>>,
}

impl Library {
    pub fn new(rate: u32) -> Self {
        Self { rate, samples: HashMap::new(), reversed: HashMap::new(), fonts: HashMap::new() }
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
