//! Built-in effects.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use kanade_core::{Band, EffectKind, Shape};

use crate::dsp::{Biquad, exp2, log2, pace};
use crate::unit::{Context, Spec, Unit};
use crate::{db, gain};

/// Builds a built-in effect. Plugins are made elsewhere.
pub fn build(kind: &Arc<EffectKind>, rate: f32) -> Option<Box<dyn Unit>> {
    let mut unit: Box<dyn Unit> = match &**kind {
        EffectKind::Eq { .. } => Box::new(Eq { rate, bands: [None; MAX_BANDS], state: [[[0.0; 2]; 2]; MAX_BANDS] }),
        EffectKind::Compressor { .. } => Box::new(Compressor { rate, set: [0.0; 6], reduction: 0.0 }),
        EffectKind::Limiter { .. } => Box::new(Limiter::new(rate)),
        EffectKind::Reverb { .. } => Box::new(Reverb::new(rate)),
        EffectKind::Delay { .. } => Box::new(Echo::new(rate)),
        EffectKind::Saturator { .. } => Box::new(Saturator { drive: 1.0, last: [0.0; 2] }),
        EffectKind::Chorus { .. } => Box::new(Chorus { rate, data: vec![[0.0; 2]; (rate * 0.05) as usize], at: 0, phase: 0.0, hz: 0.5, depth: 0.5 }),
        EffectKind::Stereo { .. } => Box::new(Stereo { rate, width: 1.0, low: None, state: [0.0; 2] }),
        EffectKind::Plugin(_) | EffectKind::Patch(_) => return None,
    };
    unit.configure(&mut Spec::Effect(kind.clone()));
    Some(unit)
}

pub const MAX_BANDS: usize = 24;

struct Eq {
    rate: f32,
    bands: [Option<Biquad>; MAX_BANDS],
    state: [[[f64; 2]; 2]; MAX_BANDS],
}

impl Unit for Eq {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        for (band, state) in self.bands.iter().zip(&mut self.state) {
            if let Some(b) = band {
                l.iter_mut().for_each(|x| *x = b.run(&mut state[0], *x));
                r.iter_mut().for_each(|x| *x = b.run(&mut state[1], *x));
            }
        }
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Effect(k) = spec
            && let EffectKind::Eq { bands } = &**k {
                for i in 0..MAX_BANDS {
                    self.bands[i] = bands.get(i).map(|b| Biquad::new(b, self.rate));
                }
            }
    }
}

/// Decibels in a doubling of the level.
const DB_PER_OCTAVE: f32 = 6.020_6;

struct Compressor {
    rate: f32,
    /// threshold, slope, knee, attack pace, release pace, makeup
    set: [f32; 6],
    reduction: f32,
}

impl Unit for Compressor {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        let [threshold, slope, knee, attack, release, makeup] = self.set;
        for (l, r) in l.iter_mut().zip(r) {
            let over = log2(l.abs().max(r.abs())) * DB_PER_OCTAVE - threshold;
            // Bends gently into compression over the width of the knee.
            let wanted = if over <= -knee / 2.0 {
                0.0
            } else if over < knee / 2.0 {
                slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
            } else {
                slope * over
            };
            self.reduction += (wanted - self.reduction) * if wanted > self.reduction { attack } else { release };
            let g = exp2((makeup - self.reduction) * (1.0 / DB_PER_OCTAVE));
            *l *= g;
            *r *= g;
        }
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Effect(k) = spec
            && let EffectKind::Compressor { threshold_db, ratio, attack_ms, release_ms, knee_db, makeup_db } = **k {
                self.set = [threshold_db, 1.0 - 1.0 / ratio.max(1.0), knee_db.max(0.01), pace(attack_ms * 2e-3, self.rate), pace(release_ms * 2e-3, self.rate), makeup_db];
            }
    }
    fn reduction(&self) -> f32 {
        self.reduction
    }
}

const TAPS: usize = 24;

/// Looks ahead a few milliseconds and also catches peaks that fall between samples.
struct Limiter {
    boost: f32,
    ceiling: f32,
    release: f32,
    look: usize,
    /// Filters that estimate the sound a quarter, half and three quarters of the way between samples.
    between: [[f32; TAPS]; 3],
    history: [[f32; 2]; TAPS],
    delay: Vec<[f32; 2]>,
    at: usize,
    /// Smallest gain within the window: a queue of (time, gain) that only rises.
    lows: std::collections::VecDeque<(u64, f32)>,
    time: u64,
    held: f32,
    ring: Vec<f32>,
    ring_at: usize,
    sum: f64,
    reduction: f32,
    rate: f32,
}

impl Limiter {
    fn new(rate: f32) -> Self {
        let look = (rate * 0.004) as usize;
        let mut between = [[0.0; TAPS]; 3];
        for (p, taps) in between.iter_mut().enumerate() {
            let offset = (p + 1) as f32 / 4.0;
            for (i, tap) in taps.iter_mut().enumerate() {
                let t = i as f32 - (TAPS / 2 - 1) as f32 - offset;
                // Kaiser window: stays accurate close to the highest frequencies.
                let window = bessel(5.0 * (1.0 - (2.0 * t / TAPS as f32).powi(2)).max(0.0).sqrt());
                *tap = (PI * t).sin() / (PI * t) * window;
            }
            let sum: f32 = taps.iter().sum();
            taps.iter_mut().for_each(|t| *t /= sum);
        }
        Self {
            boost: 1.0,
            ceiling: 0.9,
            release: 0.001,
            look,
            between,
            history: [[0.0; 2]; TAPS],
            delay: vec![[0.0; 2]; look - 1 + TAPS / 2],
            at: 0,
            lows: std::collections::VecDeque::with_capacity(look + 2),
            time: 0,
            held: 1.0,
            ring: vec![1.0; look],
            ring_at: 0,
            sum: look as f64,
            reduction: 0.0,
            rate,
        }
    }
}

impl Unit for Limiter {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        self.reduction *= 0.8;
        let mut lowest = 1f32;
        for (l, r) in l.iter_mut().zip(r) {
            let x = [*l * self.boost, *r * self.boost];
            self.history.rotate_left(1);
            self.history[TAPS - 1] = x;
            let mid = self.history[TAPS / 2 - 1];
            let mut peak = mid[0].abs().max(mid[1].abs());
            // Only loud passages can have hidden peaks above the ceiling.
            if self.history.iter().any(|h| h[0].abs().max(h[1].abs()) > self.ceiling * 0.4) {
                for taps in &self.between {
                    let (mut a, mut b) = (0.0, 0.0);
                    for (t, h) in taps.iter().zip(&self.history) {
                        a += t * h[0];
                        b += t * h[1];
                    }
                    peak = peak.max(a.abs()).max(b.abs());
                }
            }
            let need = if peak > self.ceiling { self.ceiling / peak } else { 1.0 };
            while self.lows.back().is_some_and(|b| b.1 >= need) {
                self.lows.pop_back();
            }
            self.lows.push_back((self.time, need));
            while self.lows.front().is_some_and(|f| f.0 + (self.look as u64) <= self.time) {
                self.lows.pop_front();
            }
            self.time += 1;
            let low = self.lows.front().map_or(1.0, |f| f.1);
            self.held = if low < self.held { low } else { self.held + (low - self.held) * self.release };
            // Averaging the held gain gives a smooth ramp that still arrives before the peak does.
            self.sum += self.held as f64 - self.ring[self.ring_at] as f64;
            self.ring[self.ring_at] = self.held;
            self.ring_at = (self.ring_at + 1) % self.look;
            let g = ((self.sum / self.look as f64) as f32).min(1.0);
            let y = std::mem::replace(&mut self.delay[self.at], x);
            self.at = (self.at + 1) % self.delay.len();
            *l = y[0] * g;
            *r = y[1] * g;
            lowest = lowest.min(g);
        }
        self.reduction = self.reduction.max(-db(lowest));
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Effect(k) = spec
            && let EffectKind::Limiter { gain_db, ceiling_db, release_ms } = **k {
                self.boost = gain(gain_db);
                // A hair below, for what the estimate between samples misses.
                self.ceiling = gain(ceiling_db.min(0.0) - 0.05);
                self.release = pace(release_ms * 2e-3, self.rate);
            }
    }
    fn latency(&self) -> usize {
        self.delay.len()
    }
    fn reduction(&self) -> f32 {
        self.reduction
    }
}

/// The modified Bessel function used by the Kaiser window.
fn bessel(x: f32) -> f32 {
    (1..20).fold((1.0, 1.0), |(sum, term): (f32, f32), k| { let t = term * (x / 2.0 / k as f32).powi(2); (sum + t, t) }).0
}

/// One place further in a ring of `size`. Dividing for the rest would take many times as long.
#[inline(always)]
fn next(at: usize, size: usize) -> usize {
    if at + 1 == size { 0 } else { at + 1 }
}
/// `by` places back in a ring, at most once around.
#[inline(always)]
fn back(at: usize, by: usize, size: usize) -> usize {
    if at >= by { at - by } else { at + size - by }
}

struct Allpass {
    data: Vec<f32>,
    at: usize,
}

impl Allpass {
    #[inline]
    fn next(&mut self, x: f32) -> f32 {
        let old = self.data[self.at];
        let v = x + old * 0.62;
        self.data[self.at] = v;
        self.at = next(self.at, self.data.len());
        old - v * 0.62
    }
}

/// Eight echoing lines that feed each other, after a diffuser that hides the first echoes.
struct Reverb {
    rate: f32,
    before: Vec<[f32; 2]>,
    before_at: usize,
    predelay: usize,
    diffuse: [Vec<Allpass>; 2],
    lines: [Vec<f32>; 8],
    lengths: [f32; 8],
    write: usize,
    feedback: [f32; 8],
    damp: f32,
    dull: [f32; 8],
    phase: f32,
    low_cut: Option<Biquad>,
    cut: [[f64; 2]; 2],
    width: f32,
}

impl Reverb {
    fn new(rate: f32) -> Self {
        let lengths = [31.71, 37.11, 41.13, 45.77, 53.29, 59.83, 67.19, 73.57].map(|ms| ms * 1e-3 * rate);
        let size = (0.08 * rate) as usize;
        let pass = |ms: [f32; 4]| ms.iter().map(|m| Allpass { data: vec![0.0; (m * 1e-3 * rate) as usize], at: 0 }).collect();
        Self {
            rate,
            before: vec![[0.0; 2]; (rate * 0.26) as usize],
            before_at: 0,
            predelay: 0,
            diffuse: [pass([4.77, 3.59, 12.73, 9.31]), pass([4.99, 3.81, 12.11, 9.77])],
            lines: std::array::from_fn(|_| vec![0.0; size]),
            lengths,
            write: 0,
            feedback: [0.0; 8],
            damp: 0.5,
            dull: [0.0; 8],
            phase: 0.0,
            low_cut: None,
            cut: [[0.0; 2]; 2],
            width: 1.0,
        }
    }
}

impl Unit for Reverb {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        let size = self.lines[0].len();
        for (l, r) in l.iter_mut().zip(r) {
            self.before[self.before_at] = [*l, *r];
            let n = self.before.len();
            let mut x = self.before[back(self.before_at, self.predelay, n)];
            self.before_at = next(self.before_at, n);
            for (side, x) in x.iter_mut().enumerate() {
                if let Some(f) = &self.low_cut {
                    *x = f.run(&mut self.cut[side], *x);
                }
                for a in &mut self.diffuse[side] {
                    *x = a.next(*x);
                }
            }
            // The lines drift slowly in length, which keeps the tail from ringing.
            self.phase = (self.phase + 0.7 / self.rate).fract();
            let (mut out, mut long) = ([0.0f32; 8], self.lengths);
            for (i, l) in long.iter_mut().enumerate() { *l += 6.0 * crate::dsp::sin(TAU * (self.phase + i as f32 / 8.0)) }
            for i in 0..8 {
                let whole = long[i] as usize;
                let t = long[i] - whole as f32;
                let a = self.lines[i][back(self.write, whole, size)];
                let b = self.lines[i][back(self.write, whole + 1, size)];
                self.dull[i] += (a + (b - a) * t - self.dull[i]) * self.damp;
                out[i] = self.dull[i] * self.feedback[i];
            }
            let shared = out.iter().sum::<f32>() * 0.25;
            for i in 0..8 {
                self.lines[i][self.write] = x[i % 2] * 0.5 + out[i] - shared;
            }
            self.write = next(self.write, size);
            let a = out[0] - out[2] + out[4] - out[6] + 0.3 * (out[1] - out[5]);
            let b = out[1] - out[3] + out[5] - out[7] + 0.3 * (out[0] - out[4]);
            let (mid, side) = ((a + b) * 0.5, (a - b) * 0.5 * self.width);
            *l = (mid + side) * 0.6;
            *r = (mid - side) * 0.6;
        }
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Effect(k) = spec
            && let EffectKind::Reverb { size, damping, predelay_ms, low_cut_hz, width } = **k {
                self.feedback = self.lengths.map(|n| 10f32.powf(-3.0 * n / (size.clamp(0.1, 30.0) * self.rate)));
                self.damp = 1.0 - (-TAU * (16000.0 * (1.0 - damping.clamp(0.0, 1.0)).powi(2) + 700.0) / self.rate).exp();
                self.predelay = ((predelay_ms * 1e-3 * self.rate).max(0.0) as usize).min(self.before.len() - 1);
                self.low_cut = (low_cut_hz > 10.0).then(|| Biquad::new(&Band { shape: Shape::LowCut, hz: low_cut_hz, gain_db: 0.0, q: 0.7 }, self.rate));
                self.width = width.clamp(0.0, 2.0);
            }
    }
}

struct Echo {
    rate: f32,
    data: Vec<[f32; 2]>,
    at: usize,
    beats: f32,
    time: f32,
    feedback: f32,
    ping_pong: bool,
    high: f32,
    dull: [f32; 2],
}

impl Echo {
    fn new(rate: f32) -> Self {
        Self { rate, data: vec![[0.0; 2]; (rate * 6.0) as usize], at: 0, beats: 1.0, time: 0.0, feedback: 0.3, ping_pong: false, high: 0.5, dull: [0.0; 2] }
    }
}

impl Unit for Echo {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &Context) {
        let n = self.data.len();
        let want = (self.beats * 60.0 / c.bpm.max(1.0) as f32 * self.rate).clamp(32.0, n as f32 - 4.0);
        if self.time == 0.0 {
            self.time = want;
        }
        for (l, r) in l.iter_mut().zip(r) {
            // Slides to a new time instead of jumping, like tape.
            self.time += (want - self.time) * 0.0005;
            if (want - self.time).abs() < 0.01 {
                self.time = want;
            }
            let whole = self.time as usize;
            let t = self.time - whole as f32;
            let (a, b) = (self.data[(self.at + n - whole) % n], self.data[(self.at + n - whole - 1) % n]);
            for side in 0..2 {
                self.dull[side] += (a[side] + (b[side] - a[side]) * t - self.dull[side]) * self.high;
            }
            let y = self.dull;
            self.data[self.at] = if self.ping_pong { [(*l + *r) * 0.7 + y[1] * self.feedback, y[0] * if self.feedback > 0.0 { self.feedback.sqrt() } else { 0.0 }] } else { [*l + y[0] * self.feedback, *r + y[1] * self.feedback] };
            self.at = (self.at + 1) % n;
            *l = y[0];
            *r = y[1];
        }
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Effect(k) = spec
            && let EffectKind::Delay { beats, feedback, ping_pong, high_cut_hz } = **k {
                self.beats = beats.max(0.01);
                self.feedback = feedback.clamp(0.0, 0.95);
                self.ping_pong = ping_pong;
                self.high = 1.0 - (-TAU * high_cut_hz.clamp(200.0, 20000.0) / self.rate).exp();
            }
    }
}

struct Saturator {
    drive: f32,
    last: [f32; 2],
}

/// ln(cosh x), written so that large values do not overflow.
fn ln_cosh(x: f64) -> f64 {
    let x = x.abs();
    x + (-2.0 * x).exp().ln_1p() - std::f64::consts::LN_2
}

impl Unit for Saturator {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        // Quiet sound keeps some of its level; loud sound is rounded off.
        let level = 1.0 / self.drive.powf(0.6);
        for (side, x) in [l, r].into_iter().enumerate() {
            let last = &mut self.last[side];
            for x in x.iter_mut() {
                let v = *x * self.drive;
                let (a, b) = (v as f64, *last as f64);
                // Averages the curve between two samples, which avoids harsh folded tones.
                let y = if (a - b).abs() < 1e-3 { ((a + b) * 0.5).tanh() } else { (ln_cosh(a) - ln_cosh(b)) / (a - b) };
                *last = v;
                *x = y as f32 * level;
            }
        }
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Effect(k) = spec
            && let EffectKind::Saturator { drive_db } = **k {
                self.drive = gain(drive_db.clamp(0.0, 48.0));
            }
    }
}

struct Chorus {
    rate: f32,
    data: Vec<[f32; 2]>,
    at: usize,
    phase: f32,
    hz: f32,
    depth: f32,
}

impl Unit for Chorus {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        let n = self.data.len();
        for (l, r) in l.iter_mut().zip(r) {
            self.data[self.at] = [*l, *r];
            self.phase = (self.phase + self.hz / self.rate).fract();
            let read = |side: usize, turn: f32| {
                let ms = 14.0 + 6.0 * self.depth * (TAU * (self.phase + turn)).sin();
                let back = ms * 1e-3 * self.rate;
                let k = back as usize;
                let (a, b) = (self.data[(self.at + n - k) % n][side], self.data[(self.at + n - k - 1) % n][side]);
                a + (b - a) * (back - k as f32)
            };
            let (a, b) = ((read(0, 0.0) + read(0, 0.33)) * 0.5, (read(1, 0.25) + read(1, 0.58)) * 0.5);
            *l = *l * 0.7 + a * 0.7;
            *r = *r * 0.7 + b * 0.7;
            self.at = (self.at + 1) % n;
        }
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Effect(k) = spec
            && let EffectKind::Chorus { rate_hz, depth } = **k {
                self.hz = rate_hz.clamp(0.01, 10.0);
                self.depth = depth.clamp(0.0, 1.0);
            }
    }
}

struct Stereo {
    rate: f32,
    width: f32,
    low: Option<Biquad>,
    state: [f64; 2],
}

impl Unit for Stereo {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        for (l, r) in l.iter_mut().zip(r) {
            let mid = (*l + *r) * 0.5;
            let mut side = (*l - *r) * 0.5 * self.width;
            // Without its low part the side signal leaves the bass in the middle.
            if let Some(f) = &self.low {
                side = f.run(&mut self.state, side);
            }
            *l = mid + side;
            *r = mid - side;
        }
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Effect(k) = spec
            && let EffectKind::Stereo { width, mono_below_hz } = **k {
                self.width = width.clamp(0.0, 4.0);
                self.low = (mono_below_hz > 10.0).then(|| Biquad::new(&Band { shape: Shape::LowCut, hz: mono_below_hz, gain_db: 0.0, q: 0.7 }, self.rate));
            }
    }
}
