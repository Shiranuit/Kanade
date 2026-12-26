//! Small building blocks: filters, envelopes, delays.

use std::f32::consts::PI;

use kanade_core::{Band, Shape};

/// A second-order filter. Coefficients follow the RBJ cookbook.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

impl Biquad {
    pub fn new(band: &Band, rate: f32) -> Self {
        let hz = (band.hz as f64).clamp(5.0, rate as f64 * 0.49);
        let w = std::f64::consts::TAU * hz / rate as f64;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * (band.q as f64).clamp(0.05, 40.0));
        let a = 10f64.powf(band.gain_db as f64 / 40.0);
        let root = 2.0 * a.sqrt() * alpha;
        let (b0, b1, b2, a0, a1, a2) = match band.shape {
            Shape::Bell => (1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a),
            Shape::LowCut => ((1.0 + cos) / 2.0, -1.0 - cos, (1.0 + cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Shape::HighCut => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Shape::LowShelf => (
                a * ((a + 1.0) - (a - 1.0) * cos + root),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                a * ((a + 1.0) - (a - 1.0) * cos - root),
                (a + 1.0) + (a - 1.0) * cos + root,
                -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                (a + 1.0) + (a - 1.0) * cos - root,
            ),
            Shape::HighShelf => (
                a * ((a + 1.0) + (a - 1.0) * cos + root),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                a * ((a + 1.0) + (a - 1.0) * cos - root),
                (a + 1.0) - (a - 1.0) * cos + root,
                2.0 * ((a - 1.0) - (a + 1.0) * cos),
                (a + 1.0) - (a - 1.0) * cos - root,
            ),
        };
        Self { b: [b0 / a0, b1 / a0, b2 / a0], a: [a1 / a0, a2 / a0] }
    }

    #[inline]
    pub fn run(&self, state: &mut [f64; 2], x: f32) -> f32 {
        let x = x as f64;
        let y = self.b[0] * x + state[0];
        state[0] = self.b[1] * x - self.a[0] * y + state[1];
        state[1] = self.b[2] * x - self.a[1] * y;
        y as f32
    }

    /// Level change in dB at `hz`, for drawing the curve.
    pub fn response(&self, hz: f32, rate: f32) -> f32 {
        let w = std::f64::consts::TAU * hz as f64 / rate as f64;
        let at = |c0: f64, c1: f64, c2: f64| {
            let re = c0 + c1 * w.cos() + c2 * (2.0 * w).cos();
            let im = c1 * w.sin() + c2 * (2.0 * w).sin();
            re * re + im * im
        };
        (10.0 * (at(self.b[0], self.b[1], self.b[2]) / at(1.0, self.a[0], self.a[1])).max(1e-20).log10()) as f32
    }
}

/// The curve of a whole EQ at `hz`, in dB.
pub fn eq_response(bands: &[Band], hz: f32, rate: f32) -> f32 {
    bands.iter().map(|b| Biquad::new(b, rate).response(hz, rate)).sum()
}

/// How much of the way a one-pole smoother goes per sample to settle in `seconds`.
pub fn pace(seconds: f32, rate: f32) -> f32 {
    1.0 - (-4.0 / (seconds.max(1e-5) * rate)).exp()
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Stage {
    #[default]
    Idle,
    Attack,
    Decay,
    Release,
}

/// Per-sample steps of an ADSR envelope, worked out once.
#[derive(Debug, Clone, Copy, Default)]
pub struct EnvelopeRates {
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
}

impl EnvelopeRates {
    pub fn new(e: &kanade_core::Envelope, rate: f32) -> Self {
        Self { attack: 1.0 / (e.attack.max(0.0005) * rate), decay: pace(e.decay.max(0.001), rate), sustain: e.sustain.clamp(0.0, 1.0), release: pace(e.release.max(0.004), rate) }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Env {
    stage: Stage,
    value: f32,
}

impl Env {
    pub fn start(&mut self) {
        self.stage = Stage::Attack;
    }
    pub fn release(&mut self) {
        if self.stage != Stage::Idle {
            self.stage = Stage::Release;
        }
    }
    pub fn releasing(&self) -> bool {
        self.stage == Stage::Release
    }
    pub fn active(&self) -> bool {
        self.stage != Stage::Idle
    }
    pub fn value(&self) -> f32 {
        self.value
    }
    #[inline]
    pub fn next(&mut self, r: &EnvelopeRates) -> f32 {
        match self.stage {
            Stage::Idle => self.value = 0.0,
            Stage::Attack => {
                self.value += r.attack;
                if self.value >= 1.0 {
                    self.value = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.value += (r.sustain - self.value) * r.decay;
                if r.sustain == 0.0 && self.value < 1e-4 {
                    self.stage = Stage::Idle;
                }
            }
            Stage::Release => {
                self.value -= self.value * r.release;
                if self.value < 1e-4 {
                    self.stage = Stage::Idle;
                }
            }
        }
        self.value
    }
}

/// A resonant low-pass that stays stable while its cutoff moves.
#[derive(Debug, Clone, Copy, Default)]
pub struct Svf {
    s: [f32; 2],
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SvfRates(f32, f32, f32, f32);

impl SvfRates {
    pub fn new(hz: f32, resonance: f32, rate: f32) -> Self {
        let g = (PI * hz.clamp(16.0, rate * 0.45) / rate).tan();
        let k = 2.0 - 1.9 * resonance.clamp(0.0, 1.0);
        let a = 1.0 / (1.0 + g * (g + k));
        Self(a, g * a, g * g * a, k)
    }
}

impl Svf {
    /// What lies below, around and above the cutoff.
    #[inline]
    pub fn all(&mut self, r: &SvfRates, x: f32) -> [f32; 3] {
        let v3 = x - self.s[1];
        let v1 = r.0 * self.s[0] + r.1 * v3;
        let v2 = self.s[1] + r.1 * self.s[0] + r.2 * v3;
        self.s = [2.0 * v1 - self.s[0], 2.0 * v2 - self.s[1]];
        if !(self.s[0] + self.s[1]).is_finite() { self.s = [0.0; 2] }
        [v2, v1, x - r.3 * v1 - v2]
    }
    #[inline]
    pub fn low(&mut self, r: &SvfRates, x: f32) -> f32 {
        let v3 = x - self.s[1];
        let v1 = r.0 * self.s[0] + r.1 * v3;
        let v2 = self.s[1] + r.1 * self.s[0] + r.2 * v3;
        self.s = [2.0 * v1 - self.s[0], 2.0 * v2 - self.s[1]];
        v2
    }
}

/// Base-2 logarithm of a positive number, exact to about seven digits and much faster than the standard one.
#[inline]
#[allow(clippy::approx_constant, clippy::excessive_precision)] // terms of a fitted series
pub fn log2(x: f32) -> f32 {
    let bits = x.max(1e-20).to_bits();
    // Splits off the exponent so that what remains lies around 1.
    let e = (bits.wrapping_sub(0x3f35_04f3) as i32) >> 23;
    let m = f32::from_bits(bits.wrapping_sub((e << 23) as u32));
    let t = (m - 1.0) / (m + 1.0);
    let q = t * t;
    e as f32 + t * (2.885_390_1 + q * (0.961_796_7 + q * (0.577_078 + q * 0.412_198_6)))
}

/// Two to the power of `x`, for ordinary sizes.
#[inline]
#[allow(clippy::approx_constant, clippy::excessive_precision)] // terms of a fitted series
pub fn exp2(x: f32) -> f32 {
    let x = x.clamp(-100.0, 100.0);
    let whole = (x + if x < 0.0 { -0.5 } else { 0.5 }) as i32;
    let f = x - whole as f32;
    let y = 1.0 + f * (0.693_147_2 + f * (0.240_226_5 + f * (0.055_504_11 + f * (0.009_618_13 + f * (0.001_333_36 + f * 0.000_154_035)))));
    f32::from_bits((y.to_bits() as i32 + (whole << 23)) as u32)
}

/// The moving pitch of a voice, as a factor of its speed. Costs nothing until it moves.
#[derive(Debug, Clone, Copy)]
pub struct Glide {
    now: f32,
    goal: f32,
    pub ratio: f32,
    /// How loud, and how loud it will be.
    pub gain: f32,
    loud: f32,
    /// Nothing was heard yet, so it may jump.
    fresh: bool,
}

impl Default for Glide {
    fn default() -> Self {
        Self { now: 0.0, goal: 0.0, ratio: 1.0, gain: 1.0, loud: 1.0, fresh: true }
    }
}

impl Glide {
    pub fn to(&mut self, semitones: f32, gain: f32) {
        (self.goal, self.loud) = (semitones, gain);
        if self.fresh { (self.now, self.ratio, self.gain) = (semitones, exp2(semitones / 12.0), gain) }
    }
    pub fn semitones(&self) -> f32 {
        self.now
    }
    /// Moves on by one of the steps that `pace` was made for.
    #[inline]
    pub fn step(&mut self, pace: f32) -> f32 {
        self.fresh = false;
        if self.now != self.goal {
            self.now += (self.goal - self.now) * pace;
            if (self.now - self.goal).abs() < 1e-4 { self.now = self.goal }
            self.ratio = exp2(self.now / 12.0);
        }
        if self.gain != self.loud {
            self.gain += (self.loud - self.gain) * pace;
            if (self.gain - self.loud).abs() < 1e-5 { self.gain = self.loud }
        }
        self.ratio
    }
    /// The step for voices that move on once in `samples`.
    pub fn pace(rate: f32, samples: usize) -> f32 {
        pace(0.004, rate / samples as f32)
    }
}

/// A fixed delay for both sides.
#[derive(Debug, Clone, Default)]
pub struct DelayLine {
    data: Vec<[f32; 2]>,
    at: usize,
}

impl DelayLine {
    pub fn new(samples: usize) -> Self {
        Self { data: vec![[0.0; 2]; samples], at: 0 }
    }
    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    #[inline]
    pub fn next(&mut self, x: [f32; 2]) -> [f32; 2] {
        if self.data.is_empty() {
            return x;
        }
        let y = std::mem::replace(&mut self.data[self.at], x);
        self.at += 1;
        if self.at == self.data.len() {
            self.at = 0;
        }
        y
    }
}

/// A smooth curve through four neighbouring samples; `t` goes from `b` to `c`.
#[inline]
pub fn cubic(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let c1 = 0.5 * (c - a);
    let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let c3 = 0.5 * (d - a) + 1.5 * (b - c);
    ((c3 * t + c2) * t + c1) * t + b
}

#[cfg(test)]
mod tests {
    #[test]
    fn quick_maths_is_accurate() {
        for i in -400..400 {
            let x = 2f32.powf(i as f32 * 0.031);
            assert!((super::log2(x) - x.log2()).abs() < 2e-6 * x.log2().abs().max(1.0), "log2 {x}");
            let y = i as f32 * 0.031;
            assert!((super::exp2(y) / y.exp2() - 1.0).abs() < 1e-6, "exp2 {y}");
        }
    }
}
