//! Things that sound by themselves: strings, bows, pipes, metal and mouths, calculated from how they move.
//! Everything here runs on the audio thread, on short pieces of sound.

use std::f32::consts::TAU;

use kanade_core::patch::Metal as Shape;

use crate::dsp::cubic;
use crate::patch::Row;

/// What a delay lasts at `w` (radians per sample) through `y += (x - y) * (1 - dark)`.
fn lag(dark: f32, w: f32) -> f32 {
    (dark * w.sin()).atan2(1.0 - dark * w.cos()) / w
}
fn passes(dark: f32, w: f32) -> f32 {
    (1.0 - dark) / (1.0 - 2.0 * dark * w.cos() + dark * dark).sqrt()
}

/// A line that sound runs along.
#[derive(Clone)]
struct Line {
    data: Vec<f32>,
    at: usize,
}

impl Line {
    fn new(n: usize) -> Self {
        Self { data: vec![0.0; n.next_power_of_two()], at: 0 }
    }
    #[inline]
    fn read(&self, back: f32) -> f32 {
        let mask = self.data.len() - 1;
        let k = back as usize;
        let g = |j: usize| self.data[(self.at + mask + 1 - j) & mask];
        cubic(g(k - 1), g(k), g(k + 1), g(k + 2), back - k as f32)
    }
    #[inline]
    fn write(&mut self, x: f32) {
        self.data[self.at] = if x.is_finite() { x.clamp(-16.0, 16.0) } else { 0.0 };
        self.at = (self.at + 1) & (self.data.len() - 1);
    }
    fn clear(&mut self) {
        self.data.fill(0.0);
    }
    fn most(&self) -> f32 {
        self.data.len() as f32 - 4.0
    }
}

/// The lowest note, in Hz, that a line can hold.
const LOWEST: f32 = 18.0;

#[derive(Clone)]
pub struct StringBody {
    line: Line,
    low: f32,
    stiff: [[f32; 2]; 4],
    /// The steady part, which must not go round.
    still: f32,
    /// Where the pitch stood at the end of the last piece.
    back: f32,
}

impl StringBody {
    pub fn new(rate: f32) -> Self {
        Self { line: Line::new((rate / LOWEST) as usize + 8), low: 0.0, stiff: [[0.0; 2]; 4], still: 0.0, back: 0.0 }
    }
    pub fn start(&mut self) {
        self.line.clear();
        (self.low, self.stiff, self.still, self.back) = (0.0, [[0.0; 2]; 4], 0.0, 0.0);
    }
    pub fn run(&mut self, [x, hz, ring, bright, stiff]: [&Row; 5], out: &mut [f32], rate: f32) {
        let n = out.len();
        let hz = hz[n - 1].clamp(LOWEST, rate * 0.2);
        let w = TAU * hz / rate;
        // High strings would lose everything to the same darkening, so it follows the pitch a little.
        let dark = (0.72 * (1.0 - bright[0].clamp(0.0, 1.0)).powf(1.5) * (440.0 / hz).powf(0.35).min(1.6)).clamp(0.0, 0.93);
        let a = -0.72 * stiff[0].clamp(0.0, 1.0).sqrt() * (330.0 / hz).sqrt().min(1.0);
        let slower = if a == 0.0 { 0.0 } else { 4.0 * (1.0 - 2.0 * (a * w.sin()).atan2(1.0 + a * w.cos()) / w) };
        let goal = (rate / hz - lag(dark, w) - slower + 0.02f32.atan() / w).clamp(3.0, self.line.most());
        let keep = (0.001f32.powf(1.0 / (hz * ring[0].max(0.02))) / passes(dark, w) / 0.02f32.atan().cos()).min(1.3);
        // Above 1 only to make up for what the darkening takes away at the pitch itself. Nothing below can ring.
        if self.back == 0.0 { self.back = goal }
        let step = (goal - self.back) / n as f32;
        for i in 0..n {
            self.back += step;
            let y = self.line.read(self.back);
            self.low += (y - self.low) * (1.0 - dark);
            let mut z = self.low;
            if a != 0.0 {
                for s in &mut self.stiff {
                    let o = a * (z - s[1]) + s[0];
                    *s = [z, o];
                    z = o;
                }
            }
            self.still += (z - self.still) * w * 0.02;
            self.line.write(x[i] + (z - self.still) * keep);
            out[i] = y * 1.6;
        }
        self.back = goal;
    }
}

/// Listens to its own pitch and corrects it, as players do. It goes beside its sound with a wave of the right pitch:
/// if the two drift apart, it is too high or too low.
#[derive(Clone, Copy)]
struct Ear {
    turn: f32,
    low: [[f32; 2]; 2],
    /// Where the sound stood against the wave a round ago.
    before: Option<f32>,
    /// By what the length is corrected, and how often it was: quickly at first, then with patience.
    fit: f32,
    rounds: f32,
}

impl Ear {
    fn new() -> Self {
        Self { turn: 0.0, low: [[0.0; 2]; 2], before: None, fit: 1.0, rounds: 0.0 }
    }
    #[inline]
    fn hear(&mut self, x: f32, hz: f32, rate: f32) {
        let step = hz / rate;
        // About three rounds long, so that only what is near the pitch counts.
        let p = step * 0.45;
        let (sin, cos) = (self.turn * TAU).sin_cos();
        for (l, v) in self.low.iter_mut().zip([x * cos, -x * sin]) {
            l[0] += (v - l[0]) * p;
            l[1] += (l[0] - l[1]) * p;
        }
        self.turn += step;
        if self.turn < 1.0 { return }
        self.turn -= 1.0;
        let (a, b) = (self.low[0][1], self.low[1][1]);
        if a * a + b * b < 1e-7 { self.before = None; return }
        let now = b.atan2(a) / TAU;
        if let Some(before) = self.before {
            let ahead = now - before;
            let ahead = ahead - ahead.round();
            self.fit = (self.fit * (1.0 + ahead * (0.03 + 0.12 / (1.0 + self.rounds * 0.05)))).clamp(0.85, 1.18);
            self.rounds += 1.0;
        }
        self.before = Some(now);
    }
}

#[derive(Clone)]
pub struct BowBody {
    neck: Line,
    bridge: Line,
    low: f32,
    body: [f32; 4],
    ear: Ear,
}

impl BowBody {
    pub fn new(rate: f32) -> Self {
        let n = (rate / LOWEST) as usize + 8;
        Self { neck: Line::new(n), bridge: Line::new(n / 4), low: 0.0, body: [0.0; 4], ear: Ear::new() }
    }
    pub fn start(&mut self) {
        self.neck.clear();
        self.bridge.clear();
        (self.low, self.body, self.ear) = (0.0, [0.0; 4], Ear::new());
    }
    pub fn run(&mut self, [hz, speed, force, bright]: [&Row; 4], out: &mut [f32], rate: f32, noise: &mut u32) {
        const AT: f32 = 0.127;
        let n = out.len();
        let f = hz[n - 1].clamp(LOWEST, rate * 0.1);
        let w = TAU * f / rate;
        let dark = (0.78 - 0.5 * bright[0].clamp(0.0, 1.0)) * (330.0 / f).powf(0.25).clamp(0.5, 1.15);
        let whole = (rate / f - lag(dark, w)).max(8.0) * self.ear.fit;
        let (near, far) = ((whole * AT).clamp(2.0, self.bridge.most()), (whole * (1.0 - AT)).clamp(2.0, self.neck.most()));
        let slope = 4.0 - 3.1 * force[0].clamp(0.02, 0.98);
        let rough = 0.012 + 0.02 * (1.0 - force[0].clamp(0.0, 1.0));
        let (warm, thin) = (TAU * 3600.0 / rate, TAU * 170.0 / rate);
        for (i, o) in out.iter_mut().enumerate() {
            let v = speed[i].clamp(0.0, 1.0);
            // A player who hardly moves the bow does not touch the string either.
            let pull = 0.05 * (v * 24.0).min(1.0) + 0.2 * v;
            let b = self.bridge.read(near);
            self.low += (b - self.low) * (1.0 - dark);
            let (back, nut) = (-0.96 * self.low, -self.neck.read(far));
            let d = pull * (1.0 + rough * crate::patch::noise(noise)) - (back + nut);
            let grip = ((d * slope).abs() + 0.75).powi(4).recip().clamp(0.01, 0.98) * (v * 60.0).min(1.0);
            let more = d * grip;
            self.neck.write(back + more);
            self.bridge.write(nut + more);
            // The wood: a little warmer than the bare string, and without rumble.
            let s = &mut self.body;
            s[0] += (b - s[0]) * warm.min(0.8);
            s[1] += (s[0] - s[1]) * thin;
            *o = (s[0] - s[1]) * 2.4;
            self.ear.hear(b, f, rate);
        }
    }
}

#[derive(Clone)]
pub struct PipeBody {
    bore: Line,
    jet: Line,
    low: f32,
    dc: [f32; 2],
    out: f32,
    ear: Ear,
}

impl PipeBody {
    pub fn new(rate: f32) -> Self {
        let n = (rate / LOWEST * 1.5) as usize + 8;
        Self { bore: Line::new(n), jet: Line::new(n), low: 0.0, dc: [0.0; 2], out: 0.0, ear: Ear::new() }
    }
    pub fn start(&mut self) {
        self.bore.clear();
        self.jet.clear();
        (self.low, self.dc, self.out, self.ear) = (0.0, [0.0; 2], 0.0, Ear::new());
    }
    pub fn run(&mut self, closed: bool, [hz, breath, bright, air]: [&Row; 4], out: &mut [f32], rate: f32, seed: &mut u32) {
        let n = out.len();
        let f = hz[n - 1].clamp(LOWEST * 2.0, rate * 0.1);
        let w = TAU * f / rate;
        let dark = ((0.74 - 0.5 * bright[0].clamp(0.0, 1.0)) * (520.0 / f).powf(0.3).clamp(0.4, 1.2)).min(0.9);
        let hiss = air[0].clamp(0.0, 1.0);
        let r = (TAU * 24.0 / rate).min(0.02);
        if closed {
            let back = ((rate / f * 0.5 - lag(dark, w)) * self.ear.fit).clamp(3.0, self.bore.most());
            for (i, o) in out.iter_mut().enumerate() {
                let b = breath[i].clamp(0.0, 1.0);
                let push = (0.72 + 0.2 * b) * (b * 14.0).min(1.0) * (1.0 + 0.2 * hiss * crate::patch::noise(seed));
                let y = self.bore.read(back);
                self.low += (y - self.low) * (1.0 - dark);
                let d = -0.95 * self.low - push;
                let reed = (0.7 - 0.3 * d).clamp(-1.0, 1.0);
                self.bore.write(push + d * reed);
                self.dc[0] += (y - self.dc[0]) * r;
                *o = (y - self.dc[0]) * 0.75 * (b * 14.0).min(1.0) * (0.25 + 0.75 * b);
                self.ear.hear(*o, f, rate);
            }
        } else {
            // What comes back is turned upside down, and the second way to swing sounds: one and a half rounds long.
            let whole = ((rate / f * 1.5 - lag(dark, w)) * self.ear.fit).clamp(6.0, self.bore.most());
            let jet = (whole * 0.32).clamp(2.0, self.jet.most());
            for (i, o) in out.iter_mut().enumerate() {
                let b = breath[i].clamp(0.0, 1.0);
                let push = 0.82 + 0.27 * b;
                let push = push * (b * 14.0).min(1.0) * (1.0 + 0.32 * hiss * crate::patch::noise(seed));
                let y = self.bore.read(whole);
                self.low += (y - self.low) * (1.0 - dark);
                // What the closed air column sends back, without the steady push.
                let t = -self.low;
                self.dc[0] += (t - self.dc[0]) * r;
                let t = t - self.dc[0];
                self.jet.write(push - 0.5 * t);
                let j = self.jet.read(jet);
                let bend = (j * (j * j - 1.0)).clamp(-1.0, 1.0);
                self.bore.write(bend + 0.5 * t);
                self.dc[1] += (y - self.dc[1]) * r;
                self.out = (y - self.dc[1]) * 0.5 * (b * 14.0).min(1.0) * (0.25 + 0.75 * b) + 0.05 * hiss * b * crate::patch::noise(seed);
                *o = self.out;
                self.ear.hear(y - self.dc[1], f, rate);
            }
        }
    }
}

/// Swings at one pitch and dies away.
#[derive(Clone, Copy, Default)]
struct Mode {
    re: f32,
    im: f32,
}
impl Mode {
    #[inline]
    fn step(&mut self, x: f32, c: f32, s: f32) -> f32 {
        let re = self.re * c - self.im * s + x;
        self.im = self.re * s + self.im * c;
        self.re = re;
        self.im
    }
}

/// How the partials of a thing lie, how strong each is, and how much sooner than the first it ends.
fn modes(shape: Shape) -> &'static [(f32, f32, f32)] {
    match shape {
        Shape::Bar => &[(1.0, 1.0, 1.0), (2.756, 0.55, 0.5), (5.404, 0.35, 0.28), (8.933, 0.2, 0.16), (13.34, 0.12, 0.1), (18.64, 0.08, 0.07)],
        Shape::Tuned => &[(1.0, 1.0, 1.0), (4.0, 0.42, 0.4), (10.0, 0.4, 0.2), (17.2, 0.14, 0.1)],
        Shape::Xylo => &[(1.0, 1.0, 1.0), (3.0, 0.42, 0.55), (6.1, 0.4, 0.35), (10.2, 0.2, 0.2), (15.3, 0.1, 0.12)],
        Shape::Bell => &[(0.5, 0.55, 1.6), (1.0, 0.9, 1.0), (1.2, 0.75, 0.75), (1.5, 0.35, 0.55), (2.0, 1.0, 0.6), (2.51, 0.3, 0.4), (2.66, 0.35, 0.35), (3.01, 0.4, 0.33), (4.17, 0.3, 0.24), (5.43, 0.24, 0.18), (6.79, 0.18, 0.14), (8.21, 0.13, 0.1)],
        // Two of each, a hair apart: they beat.
        Shape::Bowl => &[(1.0, 1.0, 1.0), (1.0035, 0.8, 1.0), (2.71, 0.6, 0.7), (2.716, 0.5, 0.7), (5.15, 0.35, 0.45), (5.157, 0.3, 0.45), (8.43, 0.2, 0.28), (12.32, 0.1, 0.18)],
        Shape::Plate => &[(1.0, 1.0, 1.0), (1.47, 0.6, 0.9), (2.09, 0.8, 0.8), (2.56, 0.6, 0.75), (3.29, 0.55, 0.65), (3.91, 0.5, 0.6), (4.86, 0.45, 0.5), (5.57, 0.4, 0.45), (6.93, 0.35, 0.38), (8.12, 0.3, 0.33), (9.77, 0.25, 0.28), (11.4, 0.2, 0.22), (13.7, 0.16, 0.18)],
        Shape::Gong => &[(1.0, 1.0, 1.0), (1.032, 0.7, 0.95), (1.51, 0.75, 0.9), (1.98, 0.8, 0.85), (2.02, 0.5, 0.85), (2.44, 0.6, 0.75), (2.92, 0.55, 0.7), (3.39, 0.5, 0.6), (3.95, 0.45, 0.55), (4.51, 0.4, 0.5), (5.23, 0.36, 0.45), (6.07, 0.32, 0.4), (7.01, 0.28, 0.34), (8.19, 0.24, 0.3), (9.6, 0.2, 0.25), (11.3, 0.15, 0.2)],
        Shape::Drum => &[(1.0, 1.0, 1.0), (1.594, 0.7, 0.55), (2.136, 0.5, 0.4), (2.296, 0.4, 0.36), (2.653, 0.36, 0.3), (2.918, 0.3, 0.26), (3.156, 0.26, 0.22), (3.501, 0.22, 0.2), (3.6, 0.2, 0.18), (4.06, 0.16, 0.15)],
    }
}

#[derive(Clone)]
pub struct MetalBody([Mode; 16]);

impl MetalBody {
    pub fn new() -> Self {
        Self([Mode::default(); 16])
    }
    pub fn start(&mut self) {
        self.0 = [Mode::default(); 16];
    }
    pub fn run(&mut self, shape: Shape, [x, hz, ring, bright]: [&Row; 4], out: &mut [f32], rate: f32) {
        out.fill(0.0);
        let n = out.len();
        let (hz, ring, bright) = (hz[n - 1].clamp(5.0, rate * 0.45), ring[0].max(0.01), bright[0].clamp(0.0, 1.0));
        for (m, &(at, loud, long)) in self.0.iter_mut().zip(modes(shape)) {
            let f = hz * at;
            if f > rate * 0.45 { *m = Mode::default(); continue }
            // Dull things lose their high partials first.
            let long = ring * long.powf(1.6 - 1.2 * bright);
            let keep = (-6.9 / (long * rate)).exp();
            let (s, c) = (TAU * f / rate).sin_cos();
            let g = 0.11 * loud * at.max(1.0).powf(1.1 * bright - 0.9);
            for i in 0..n { out[i] += m.step(x[i] * g, c * keep, s * keep) }
            if !(m.re + m.im).is_finite() { *m = Mode::default() }
        }
    }
}

/// How a mouth stands for a, e, i, o and u: where it rings, how strongly (dB) and how widely (Hz).
const MOUTH: [[(f32, f32, f32); 5]; 5] = [
    [(650.0, 0.0, 80.0), (1080.0, -6.0, 90.0), (2650.0, -7.0, 120.0), (2900.0, -8.0, 130.0), (3250.0, -22.0, 140.0)],
    [(400.0, 0.0, 70.0), (1700.0, -14.0, 80.0), (2600.0, -12.0, 100.0), (3200.0, -14.0, 120.0), (3580.0, -20.0, 120.0)],
    [(290.0, 0.0, 40.0), (1870.0, -15.0, 90.0), (2800.0, -18.0, 100.0), (3250.0, -20.0, 120.0), (3540.0, -30.0, 120.0)],
    [(400.0, 0.0, 40.0), (800.0, -10.0, 80.0), (2600.0, -12.0, 100.0), (2800.0, -12.0, 120.0), (3000.0, -26.0, 120.0)],
    [(350.0, 0.0, 40.0), (600.0, -20.0, 60.0), (2700.0, -17.0, 100.0), (2900.0, -14.0, 120.0), (3300.0, -26.0, 120.0)],
];

#[derive(Clone, Default)]
pub struct VowelBody([Mode; 5]);

impl VowelBody {
    pub fn start(&mut self) {
        self.0 = Default::default();
    }
    pub fn run(&mut self, [x, place, size]: [&Row; 3], out: &mut [f32], rate: f32) {
        out.fill(0.0);
        let at = place[0].clamp(0.0, 4.0);
        let k = (at as usize).min(3);
        let t = at - k as f32;
        let size = size[0].clamp(0.4, 2.5);
        for (j, m) in self.0.iter_mut().enumerate() {
            let (a, b) = (MOUTH[k][j], MOUTH[k + 1][j]);
            let mid = |a: f32, b: f32| a + (b - a) * t;
            // Pitches move evenly to the ear.
            let f = (a.0.ln() + (b.0.ln() - a.0.ln()) * t).exp() * size;
            let wide = mid(a.2, b.2) * size * 1.3;
            let keep = (-std::f32::consts::PI * wide / rate).exp();
            let (s, c) = (TAU * f.min(rate * 0.45) / rate).sin_cos();
            // The ends of high notes would fall between the narrow peaks, hence a little more than nature gives.
            let g = crate::gain(mid(a.1, b.1) * 0.75) * (1.0 - keep) * 5.0;
            for i in 0..out.len() { out[i] += m.step(x[i] * g, c * keep, s * keep) }
            if !(m.re + m.im).is_finite() { *m = Mode::default() }
        }
    }
}
