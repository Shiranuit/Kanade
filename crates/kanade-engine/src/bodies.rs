//! Things that sound by themselves: strings, bows, pipes, metal and mouths, calculated from how they move.
//! Everything here runs on the audio thread, on short pieces of sound.

use std::f32::consts::TAU;

use kanade_core::patch::{Metal as Shape, Wood};

use crate::dsp::{Biquad, cubic};
use crate::patch::{PIECE, Row};

/// What a delay lasts at `w` (radians per sample) through `y += (x - y) * (1 - dark)`.
fn lag(dark: f32, w: f32) -> f32 {
    (dark * w.sin()).atan2(1.0 - dark * w.cos()) / w
}
fn passes(dark: f32, w: f32) -> f32 {
    (1.0 - dark) / (1.0 - 2.0 * dark * w.cos() + dark * dark).sqrt()
}

/// What stood `back[i]` samples (at least 2) before each of the next samples, in a ring that goes on at `at`.
/// Only as far as `ahead` allows: what is not written yet cannot be read.
#[inline(always)]
pub(crate) fn read_row(data: &[f32], at: usize, back: &[f32], out: &mut [f32]) {
    let (n, len, k) = (out.len(), data.len(), back[0] as usize);
    // The oldest that the first one needs.
    let first = at + len - k - 2;
    let first = if first >= len { first - len } else { first };
    // Nearly always they lie in a row.
    if first + n + 3 <= len && back.iter().all(|b| *b as usize == k) {
        let row = &data[first..first + n + 3];
        for i in 0..n { out[i] = cubic(row[i + 3], row[i + 2], row[i + 1], row[i], back[i] - k as f32) }
        return;
    }
    for i in 0..n {
        let k = back[i] as usize;
        // The row itself may go round, and what is read lies up to a whole round before it.
        let g = |j: usize| { let x = at + i + len - j; data[if x >= 2 * len { x - 2 * len } else if x >= len { x - len } else { x }] };
        out[i] = cubic(g(k - 1), g(k), g(k + 1), g(k + 2), back[i] - k as f32);
    }
}
/// How many samples can be read before the next one has to be written.
#[inline(always)]
pub(crate) fn ahead(back: &[f32]) -> usize {
    back.iter().enumerate().find(|(i, b)| (**b as usize) < i + 2).map_or(back.len(), |x| x.0)
}
#[inline(always)]
pub(crate) fn write_row(data: &mut [f32], at: &mut usize, x: &[f32]) {
    let ok = |x: f32| if x.is_finite() { x.clamp(-16.0, 16.0) } else { 0.0 };
    let (now, later) = x.split_at(x.len().min(data.len() - *at));
    for (d, x) in data[*at..].iter_mut().zip(now) { *d = ok(*x) }
    for (d, x) in data.iter_mut().zip(later) { *d = ok(*x) }
    *at += x.len();
    if *at >= data.len() { *at -= data.len() }
}

/// A line that sound runs along.
#[derive(Clone)]
pub(crate) struct Line {
    pub data: Vec<f32>,
    pub at: usize,
}

impl Line {
    fn new(n: usize) -> Self {
        Self { data: vec![0.0; n.next_power_of_two()], at: 0 }
    }
    #[inline(always)]
    pub fn read(&self, back: &[f32], out: &mut [f32]) {
        read_row(&self.data, self.at, back, out)
    }
    #[inline(always)]
    pub fn write(&mut self, x: &[f32]) {
        write_row(&mut self.data, &mut self.at, x)
    }
    fn clear(&mut self) {
        self.data.fill(0.0);
    }
    pub fn most(&self) -> f32 {
        self.data.len() as f32 - 4.0
    }
}

/// The lowest note, in Hz, that a line can hold.
const LOWEST: f32 = 18.0;

#[derive(Clone)]
pub struct StringBody {
    pub(crate) line: Line,
    /// What set it in motion a moment ago: it runs both ways, and comes back turned over from the nearer end.
    pub(crate) pluck: Line,
    pub low: f32,
    pub stiff: [[f32; 2]; 4],
    /// The steady part, which must not go round.
    pub still: f32,
    /// Where the pitch stood at the end of the last piece.
    pub back: f32,
    /// Rate, pitch, ring, brightness and stiffness as they were last, and what follows from them.
    set: [f32; 5],
    way: [f32; 4],
}

impl StringBody {
    pub fn new(rate: f32) -> Self {
        Self { line: Line::new((rate / LOWEST) as usize + 8), pluck: Line::new((rate / LOWEST * 0.5) as usize + 8), low: 0.0, stiff: [[0.0; 2]; 4], still: 0.0, back: 0.0, set: [f32::NAN; 5], way: [0.0; 4] }
    }
    pub fn start(&mut self) {
        self.line.clear();
        self.pluck.clear();
        (self.low, self.stiff, self.still, self.back) = (0.0, [[0.0; 2]; 4], 0.0, 0.0);
    }
    /// How dark and how stiff it is, how long, and how much it keeps with each round.
    fn ways(&self, [rate, hz, ring, bright, stiff]: [f32; 5], w: f32) -> [f32; 4] {
        // High strings would lose everything to the same darkening, so it follows the pitch a little.
        let dark = (0.72 * (1.0 - bright.clamp(0.0, 1.0)).powf(1.5) * (440.0 / hz).powf(0.35).min(1.6)).clamp(0.0, 0.93);
        let a = -0.72 * stiff.clamp(0.0, 1.0).sqrt() * (330.0 / hz).sqrt().min(1.0);
        let slower = if a == 0.0 { 0.0 } else { 4.0 * (1.0 - 2.0 * (a * w.sin()).atan2(1.0 + a * w.cos()) / w) };
        let goal = (rate / hz - lag(dark, w) - slower + 0.02f32.atan() / w).clamp(3.0, self.line.most());
        let keep = (0.001f32.powf(1.0 / (hz * ring.max(0.02))) / passes(dark, w) / 0.02f32.atan().cos()).min(1.3);
        // Above 1 only to make up for what the darkening takes away at the pitch itself. Nothing below can ring.
        [dark, a, goal, keep]
    }
    /// Pitch (radians per sample), and what `ways` says for these settings.
    #[inline(always)]
    pub fn tune(&mut self, [hz, ring, bright, stiff]: [f32; 4], rate: f32) -> (f32, [f32; 4]) {
        let hz = hz.clamp(LOWEST, rate * 0.2);
        let w = TAU * hz / rate;
        let set = [rate, hz, ring, bright, stiff];
        if self.set != set { (self.set, self.way) = (set, self.ways(set, w)) }
        (w, self.way)
    }
    #[inline(always)]
    pub fn run(&mut self, [x, hz, ring, bright, stiff, at]: [&Row; 6], out: &mut [f32], rate: f32) {
        let n = out.len();
        let at = at[0].clamp(0.0, 0.5);
        let (w, [dark, a, goal, keep]) = self.tune([hz[n - 1], ring[0], bright[0], stiff[0]], rate);
        if self.back == 0.0 { self.back = goal }
        let step = (goal - self.back) / n as f32;
        let (mut far, mut near) = ([0.0; PIECE], [0.0; PIECE]);
        for i in 0..n {
            self.back += step;
            far[i] = self.back;
            near[i] = (self.back * at).clamp(3.0, self.pluck.most());
        }
        let mut done = 0;
        while done < n {
            // What comes back was sent long ago, so many samples can be read at once.
            let mut m = ahead(&far[done..n]);
            if at > 0.0 { m = m.min(ahead(&near[done..n])) }
            let (mut y, mut push, mut new) = ([0.0; PIECE], [0.0; PIECE], [0.0; PIECE]);
            let (y, push, x) = (&mut y[..m], &mut push[..m], &x[done..done + m]);
            self.line.read(&far[done..done + m], y);
            push.copy_from_slice(x);
            if at > 0.0 {
                let mut p = [0.0; PIECE];
                self.pluck.read(&near[done..done + m], &mut p[..m]);
                for i in 0..m { push[i] = (push[i] - p[i]) * 0.75 }
                self.pluck.write(x);
            }
            for i in 0..m {
                self.low += (y[i] - self.low) * (1.0 - dark);
                let mut z = self.low;
                if a != 0.0 {
                    for s in &mut self.stiff {
                        let o = a * (z - s[1]) + s[0];
                        *s = [z, o];
                        z = o;
                    }
                }
                self.still += (z - self.still) * w * 0.02;
                new[i] = push[i] + (z - self.still) * keep;
            }
            self.line.write(&new[..m]);
            for i in 0..m { out[done + i] = y[i] * 1.6 }
            done += m;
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
    #[inline(always)]
    fn hear(&mut self, x: &[f32], hz: f32, rate: f32) {
        let step = hz / rate;
        // About three rounds long, so that only what is near the pitch counts.
        let p = step * 0.45;
        let (mut turn, mut round, mut v) = ([0.0; PIECE], [false; PIECE], [[0.0; PIECE]; 2]);
        for i in 0..x.len() {
            turn[i] = self.turn;
            self.turn += step;
            round[i] = self.turn >= 1.0;
            if round[i] { self.turn -= 1.0 }
        }
        for i in 0..x.len() {
            v[0][i] = x[i] * crate::dsp::cos(turn[i] * TAU);
            v[1][i] = -x[i] * crate::dsp::sin(turn[i] * TAU);
        }
        for i in 0..x.len() {
            for (l, v) in self.low.iter_mut().zip(&v) {
                l[0] += (v[i] - l[0]) * p;
                l[1] += (l[0] - l[1]) * p;
            }
            if round[i] { self.compare(self.low[0][1], self.low[1][1]) }
        }
    }
    /// Once a round: where the sound stands against the wave now, and before.
    fn compare(&mut self, a: f32, b: f32) {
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
    pub(crate) body: [f32; 2],
    ear: Ear,
}

impl BowBody {
    pub fn new(rate: f32) -> Self {
        let n = (rate / LOWEST) as usize + 8;
        Self { neck: Line::new(n), bridge: Line::new(n / 4), low: 0.0, body: [0.0; 2], ear: Ear::new() }
    }
    pub fn start(&mut self) {
        self.neck.clear();
        self.bridge.clear();
        (self.low, self.body, self.ear) = (0.0, [0.0; 2], Ear::new());
    }
    /// Pitch, darkness, how far it is to both ends, how steep the grip is and how rough.
    fn tune(&self, [hz, force, bright]: [f32; 3], rate: f32) -> [f32; 6] {
        const AT: f32 = 0.127;
        let f = hz.clamp(LOWEST, rate * 0.1);
        let w = TAU * f / rate;
        let dark = (0.78 - 0.5 * bright.clamp(0.0, 1.0)) * (330.0 / f).powf(0.25).clamp(0.5, 1.15);
        let whole = (rate / f - lag(dark, w)).max(8.0) * self.ear.fit;
        let (near, far) = ((whole * AT).clamp(2.0, self.bridge.most()), (whole * (1.0 - AT)).clamp(2.0, self.neck.most()));
        [f, dark, near, far, 4.0 - 3.1 * force.clamp(0.02, 0.98), 0.012 + 0.02 * (1.0 - force.clamp(0.0, 1.0))]
    }
    #[inline(always)]
    pub fn run(&mut self, input: [&Row; 4], out: &mut [f32], rate: f32, noise: &mut u32) {
        self.string(input, out, rate, noise);
        let [warm, thin] = Self::wood(rate);
        for o in out {
            let s = &mut self.body;
            s[0] += (*o - s[0]) * warm;
            s[1] += (s[0] - s[1]) * thin;
            *o = (s[0] - s[1]) * 2.4;
        }
    }
    /// The wood: a little warmer than the bare string, and without rumble.
    pub(crate) fn wood(rate: f32) -> [f32; 2] {
        [(TAU * 3600.0 / rate).min(0.8), TAU * 170.0 / rate]
    }
    /// The string alone, as it pulls at the bridge.
    #[inline(always)]
    pub(crate) fn string(&mut self, [hz, speed, force, bright]: [&Row; 4], out: &mut [f32], rate: f32, noise: &mut u32) {
        let [f, dark, near, far, slope, rough] = self.tune([hz[out.len() - 1], force[0], bright[0]], rate);
        let (near, far) = ([near; PIECE], [far; PIECE]);
        let mut done = 0;
        while done < out.len() {
            let rest = out.len() - done;
            let m = ahead(&near[..rest]).min(ahead(&far[..rest]));
            let (mut b, mut nut, mut low, mut hiss) = ([0.0; PIECE], [0.0; PIECE], [0.0; PIECE], [0.0; PIECE]);
            self.bridge.read(&near[..m], &mut b[..m]);
            self.neck.read(&far[..m], &mut nut[..m]);
            for i in 0..m {
                self.low += (b[i] - self.low) * (1.0 - dark);
                low[i] = self.low;
                hiss[i] = crate::patch::noise(noise);
            }
            let (mut one, mut two) = ([0.0; PIECE], [0.0; PIECE]);
            for i in 0..m {
                let v = speed[done + i].clamp(0.0, 1.0);
                // A player who hardly moves the bow does not touch the string either.
                let pull = 0.05 * (v * 24.0).min(1.0) + 0.2 * v;
                let (back, nut) = (-0.96 * low[i], -nut[i]);
                let d = pull * (1.0 + rough * hiss[i]) - (back + nut);
                let grip = ((d * slope).abs() + 0.75).powi(4).recip().clamp(0.01, 0.98) * (v * 60.0).min(1.0);
                let more = d * grip;
                (one[i], two[i]) = (back + more, nut + more);
            }
            self.neck.write(&one[..m]);
            self.bridge.write(&two[..m]);
            out[done..done + m].copy_from_slice(&b[..m]);
            self.ear.hear(&b[..m], f, rate);
            done += m;
        }
    }
}

#[derive(Clone)]
pub struct PipeBody {
    bore: Line,
    jet: Line,
    low: f32,
    dc: [f32; 2],
    ear: Ear,
}

impl PipeBody {
    pub fn new(rate: f32) -> Self {
        let n = (rate / LOWEST * 1.5) as usize + 8;
        Self { bore: Line::new(n), jet: Line::new(n), low: 0.0, dc: [0.0; 2], ear: Ear::new() }
    }
    pub fn start(&mut self) {
        self.bore.clear();
        self.jet.clear();
        (self.low, self.dc, self.ear) = (0.0, [0.0; 2], Ear::new());
    }
    #[inline(always)]
    pub fn run(&mut self, closed: bool, [hz, breath, bright, air]: [&Row; 4], out: &mut [f32], rate: f32, seed: &mut u32) {
        let n = out.len();
        let f = hz[n - 1].clamp(LOWEST * 2.0, rate * 0.1);
        let w = TAU * f / rate;
        let dark = ((0.74 - 0.5 * bright[0].clamp(0.0, 1.0)) * (520.0 / f).powf(0.3).clamp(0.4, 1.2)).min(0.9);
        let hiss = air[0].clamp(0.0, 1.0);
        let r = (TAU * 24.0 / rate).min(0.02);
        let mut done = 0;
        let b: [f32; PIECE] = std::array::from_fn(|i| breath[i].clamp(0.0, 1.0));
        if closed {
            let back = [((rate / f * 0.5 - lag(dark, w)) * self.ear.fit).clamp(3.0, self.bore.most()); PIECE];
            while done < n {
                let m = ahead(&back[..n - done]);
                let (mut y, mut new) = ([0.0; PIECE], [0.0; PIECE]);
                self.bore.read(&back[..m], &mut y[..m]);
                for i in 0..m {
                    let b = b[done + i];
                    let push = (0.72 + 0.2 * b) * (b * 14.0).min(1.0) * (1.0 + 0.2 * hiss * crate::patch::noise(seed));
                    self.low += (y[i] - self.low) * (1.0 - dark);
                    let d = -0.95 * self.low - push;
                    let reed = (0.7 - 0.3 * d).clamp(-1.0, 1.0);
                    new[i] = push + d * reed;
                    self.dc[0] += (y[i] - self.dc[0]) * r;
                    out[done + i] = (y[i] - self.dc[0]) * 0.75 * (b * 14.0).min(1.0) * (0.25 + 0.75 * b);
                }
                self.bore.write(&new[..m]);
                self.ear.hear(&out[done..done + m], f, rate);
                done += m;
            }
        } else {
            // What comes back is turned upside down, and the second way to swing sounds: one and a half rounds long.
            let whole = ((rate / f * 1.5 - lag(dark, w)) * self.ear.fit).clamp(6.0, self.bore.most());
            // It is written before it is read, so that one sample more is there.
            let jet = [(whole * 0.32).clamp(2.0, self.jet.most()); PIECE];
            let whole = [whole; PIECE];
            while done < n {
                let m = ahead(&whole[..n - done]);
                let (mut y, mut t, mut push, mut air, mut j, mut new) = ([0.0; PIECE], [0.0; PIECE], [0.0; PIECE], [0.0; PIECE], [0.0; PIECE], [0.0; PIECE]);
                self.bore.read(&whole[..m], &mut y[..m]);
                for i in 0..m {
                    push[i] = crate::patch::noise(seed);
                    air[i] = crate::patch::noise(seed);
                    self.low += (y[i] - self.low) * (1.0 - dark);
                    // What the closed air column sends back, without the steady push.
                    let back = -self.low;
                    self.dc[0] += (back - self.dc[0]) * r;
                    t[i] = back - self.dc[0];
                }
                for i in 0..m {
                    let b = b[done + i];
                    let p = 0.82 + 0.27 * b;
                    new[i] = p * (b * 14.0).min(1.0) * (1.0 + 0.32 * hiss * push[i]) - 0.5 * t[i];
                }
                let before = self.jet.at;
                self.jet.write(&new[..m]);
                read_row(&self.jet.data, (before + 1) & (self.jet.data.len() - 1), &jet[..m], &mut j[..m]);
                for i in 0..m {
                    let bend = (j[i] * (j[i] * j[i] - 1.0)).clamp(-1.0, 1.0);
                    new[i] = bend + 0.5 * t[i];
                }
                self.bore.write(&new[..m]);
                for i in 0..m {
                    self.dc[1] += (y[i] - self.dc[1]) * r;
                    new[i] = y[i] - self.dc[1];
                }
                for i in 0..m {
                    let b = b[done + i];
                    out[done + i] = new[i] * 0.5 * (b * 14.0).min(1.0) * (0.25 + 0.75 * b) + 0.05 * hiss * b * air[i];
                }
                self.ear.hear(&new[..m], f, rate);
                done += m;
            }
        }
    }
}

/// `N` groups of eight that swing, each at one pitch, and die away.
#[derive(Clone, Copy)]
struct Modes<const N: usize> {
    re: [[f32; 8]; N],
    im: [[f32; 8]; N],
    /// How far each turns and what it keeps (cosine, sine), and how strongly it is struck.
    cos: [[f32; 8]; N],
    sin: [[f32; 8]; N],
    strong: [[f32; 8]; N],
}

impl<const N: usize> Modes<N> {
    fn new() -> Self {
        let zero = [[0.0; 8]; N];
        Self { re: zero, im: zero, cos: zero, sin: zero, strong: zero }
    }
    fn still(&mut self) {
        (self.re, self.im) = ([[0.0; 8]; N], [[0.0; 8]; N]);
    }
    fn set(&mut self, i: usize, [cos, sin, strong]: [f32; 3]) {
        (self.cos[i / 8][i % 8], self.sin[i / 8][i % 8], self.strong[i / 8][i % 8]) = (cos, sin, strong);
    }
    /// The first `many` of them together. Those that turn and keep nothing stay silent.
    #[inline(always)]
    fn run(&mut self, many: usize, x: &[f32], out: &mut [f32]) {
        let (mut res, mut ims) = (self.re, self.im);
        for (o, &x) in out.iter_mut().zip(x) {
            for j in 0..many.div_ceil(8) {
                let (re, im, c, s, g) = (&mut res[j], &mut ims[j], &self.cos[j], &self.sin[j], &self.strong[j]);
                for k in 0..8 {
                    let new = re[k] * c[k] - im[k] * s[k] + x * g[k];
                    im[k] = re[k] * s[k] + im[k] * c[k];
                    re[k] = new;
                }
            }
            // In their order, whatever the processor can.
            *o = ims.as_flattened()[..many].iter().fold(0.0, |sum, y| sum + y);
        }
        (self.re, self.im) = (res, ims);
        for (re, im) in self.re.as_flattened_mut().iter_mut().zip(self.im.as_flattened_mut()) { if !(*re + *im).is_finite() { (*re, *im) = (0.0, 0.0) } }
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
pub struct MetalBody {
    modes: Modes<2>,
    /// Rate, pitch, ring and brightness as they were last.
    set: [f32; 4],
}

impl MetalBody {
    pub fn new() -> Self {
        Self { modes: Modes::new(), set: [f32::NAN; 4] }
    }
    pub fn start(&mut self) {
        self.modes.still();
    }
    #[inline(always)]
    pub fn run(&mut self, shape: Shape, [x, hz, ring, bright]: [&Row; 4], out: &mut [f32], rate: f32) {
        let n = out.len();
        let (hz, ring, bright) = (hz[n - 1].clamp(5.0, rate * 0.45), ring[0].max(0.01), bright[0].clamp(0.0, 1.0));
        let all = modes(shape);
        if self.set != [rate, hz, ring, bright] {
            self.set = [rate, hz, ring, bright];
            for (i, &(at, loud, long)) in all.iter().enumerate() {
                // What lies too high to be heard stays still.
                if hz * at > rate * 0.45 { self.modes.set(i, [0.0; 3]); continue }
                // Dull things lose their high partials first.
                let long = ring * long.powf(1.6 - 1.2 * bright);
                let keep = (-6.9 / (long * rate)).exp();
                let (s, c) = (TAU * (hz * at) / rate).sin_cos();
                self.modes.set(i, [c * keep, s * keep, 0.11 * loud * at.max(1.0).powf(1.1 * bright - 0.9)]);
            }
        }
        self.modes.run(all.len(), &x[..n], out);
    }
}

/// Eight resonances that are worked out together, and how many such groups there are.
type Eight = [f32; 8];
const GROUPS: usize = 4;
const PEAKS: usize = GROUPS * 8;

/// The wood behind a string. Its resonances stay where they are while the pitch moves across them,
/// so that vibrato makes every overtone swell and fade in its own way.
#[derive(Clone)]
pub struct WoodBody {
    /// Hz, strength and sharpness of each resonance.
    peaks: [(f32, f32, f32); PEAKS],
    /// What the strings give besides the resonances.
    bare: f32,
    re: [Eight; GROUPS],
    im: [Eight; GROUPS],
    /// Rate and size as they were last, and what follows from them for each resonance: its turn and strength.
    set: [f32; 2],
    ways: [[Eight; GROUPS]; 3],
}

impl WoodBody {
    pub fn new(wood: Wood) -> Self {
        // The known lowest resonances, then where the crowd above begins and ends, where it is strongest, and how wide that hill is (octaves).
        let (known, (from, to, hill, wide), sharp, bare): (&[(f32, f32)], _, f32, f32) = match wood {
            Wood::Violin => (&[(275.0, 0.8), (405.0, 0.35), (460.0, 0.9), (550.0, 1.0), (700.0, 0.4)], (820.0, 7200.0, 2500.0, 1.1), 36.0, 0.1),
            Wood::Cello => (&[(95.0, 0.7), (150.0, 0.45), (185.0, 0.9), (220.0, 1.0), (310.0, 0.55), (400.0, 0.5)], (480.0, 5200.0, 1100.0, 1.4), 32.0, 0.1),
            Wood::Guitar => (&[(100.0, 1.0), (200.0, 0.95), (260.0, 0.4), (375.0, 0.5), (430.0, 0.45)], (520.0, 6000.0, 900.0, 1.7), 24.0, 0.3),
            Wood::Koto => (&[(88.0, 0.45), (170.0, 0.7), (265.0, 0.9), (345.0, 0.8), (480.0, 0.8)], (600.0, 8000.0, 1500.0, 1.8), 26.0, 0.42),
            Wood::Harp => (&[(120.0, 0.6), (165.0, 0.8), (240.0, 1.0), (330.0, 0.8), (440.0, 0.7)], (540.0, 6500.0, 700.0, 1.8), 18.0, 0.4),
            Wood::Skin => (&[(270.0, 0.8), (430.0, 1.0), (680.0, 0.9)], (850.0, 7500.0, 1900.0, 1.4), 18.0, 0.2),
        };
        let mut seed = 77 + wood as u32 * 1013;
        let mut peaks = [(0.0, 0.0, 0.0); PEAKS];
        for (p, &(f, g)) in peaks.iter_mut().zip(known) { *p = (f, g, sharp * 0.8) }
        let many = PEAKS - known.len();
        for (i, p) in peaks[known.len()..].iter_mut().enumerate() {
            let mut any = || crate::patch::noise(&mut seed);
            let f: f32 = from * f32::powf(to / from, (i as f32 + 0.5 + any() * 0.42) / many as f32);
            let g = (-(f32::log2(f / hill) / wide).powi(2)).exp() * (0.6 + 0.4 * any());
            // Half of them push the other way, which leaves gaps between.
            *p = (f, if i % 2 == 0 { g } else { -g }, sharp * (1.0 + 0.4 * any()));
        }
        Self { peaks, bare, re: Default::default(), im: Default::default(), set: [f32::NAN; 2], ways: Default::default() }
    }
    pub fn start(&mut self) {
        (self.re, self.im) = Default::default();
    }
    #[inline(always)]
    pub fn run(&mut self, [x, size]: [&Row; 2], out: &mut [f32], rate: f32) {
        let size = size[0].clamp(0.25, 4.0);
        if self.set != [rate, size] {
            (self.set, self.ways) = ([rate, size], Default::default());
            let [c, s, g] = &mut self.ways;
            for (i, &(f, loud, sharp)) in self.peaks.iter().enumerate() {
                let f = f / size;
                if f > rate * 0.45 { continue }
                let keep = (-std::f32::consts::PI * f / sharp / rate).exp();
                let (sin, cos) = (TAU * f / rate).sin_cos();
                (c[i / 8][i % 8], s[i / 8][i % 8], g[i / 8][i % 8]) = (cos * keep, sin * keep, loud * (1.0 - keep) * 2.0);
            }
        }
        let [c, s, g] = &self.ways;
        // Here rather than in memory, which each sample would otherwise wait for.
        let (mut res, mut ims) = (self.re, self.im);
        for (o, &x) in out.iter_mut().zip(x.iter()) {
            let mut sum = [0.0f32; 8];
            for j in 0..GROUPS {
                let (re, im, c, s, g) = (&mut res[j], &mut ims[j], &c[j], &s[j], &g[j]);
                for k in 0..8 {
                    let new = re[k] * c[k] - im[k] * s[k] + x * g[k];
                    im[k] = re[k] * s[k] + im[k] * c[k];
                    re[k] = new;
                    sum[k] += im[k];
                }
            }
            *o = sum.iter().sum::<f32>() + x * self.bare;
        }
        (self.re, self.im) = (res, ims);
        if !self.re.iter().chain(&self.im).flatten().all(|v| v.is_finite()) { self.start() }
    }
}

/// Five regions of a sound, each louder or quieter.
#[derive(Clone, Default)]
pub struct ToneBody {
    set: Option<[f32; 5]>,
    pub bands: [Biquad; 5],
    pub state: [[f64; 2]; 5],
}

impl ToneBody {
    /// How loud each region is to be, in dB.
    #[inline(always)]
    pub fn tune(&mut self, set: [f32; 5], rate: f32) {
        let set = set.map(|v| if v.is_finite() { v.clamp(-30.0, 30.0) } else { 0.0 });
        if self.set != Some(set) {
            use kanade_core::{Band, Shape::*};
            let at = [(LowShelf, 190.0, 0.7), (Bell, 400.0, 0.8), (Bell, 1000.0, 0.8), (Bell, 2500.0, 0.8), (HighShelf, 5200.0, 0.7)];
            for (b, ((shape, hz, q), gain_db)) in self.bands.iter_mut().zip(at.into_iter().zip(set)) { *b = Biquad::new(&Band { shape, hz, gain_db, q }, rate) }
            self.set = Some(set);
        }
    }
    #[inline(always)]
    pub fn run(&mut self, [x, deep, warm, middle, clear, air]: [&Row; 6], out: &mut [f32], rate: f32) {
        self.tune([deep[0], warm[0], middle[0], clear[0], air[0]], rate);
        for (o, x) in out.iter_mut().zip(x.iter()) {
            let mut y = if x.is_finite() { *x } else { 0.0 };
            for (b, s) in self.bands.iter().zip(&mut self.state) { y = b.run(s, y) }
            *o = y;
        }
    }
}

/// The filter of the first synthesizers: four steps in a row, with what comes out fed back to the front.
#[derive(Clone)]
pub struct LadderBody {
    pub steps: [f32; 4],
    /// Where it cut last, and how far each step goes.
    pub set: (f32, f32),
}

impl LadderBody {
    pub fn new() -> Self {
        Self { steps: [0.0; 4], set: (f32::NAN, 0.0) }
    }
    pub fn start(&mut self) {
        *self = Self::new();
    }
    #[inline(always)]
    pub fn run(&mut self, [x, cut, resonance, drive]: [&Row; 4], out: &mut [f32], rate: f32) {
        for (i, o) in out.iter_mut().enumerate() {
            if self.set.0 != cut[i] { self.set = (cut[i], 1.0 - (-std::f32::consts::PI * cut[i].clamp(10.0, rate * 0.4) / rate).exp()) }
            let back = 4.0 * resonance[i].clamp(0.0, 1.2);
            // Two half steps, so that it stays steady at high cuts.
            for _ in 0..2 {
                let mut x = crate::dsp::tanh(x[i] * drive[i] - back * self.steps[3]);
                for s in &mut self.steps {
                    *s += self.set.1 * (x - *s);
                    x = *s;
                }
            }
            *o = self.steps[3];
        }
        if !self.steps.iter().all(|s| s.is_finite()) { self.start() }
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

#[derive(Clone)]
pub struct VowelBody {
    modes: Modes<1>,
    /// Rate, place and size as they were last.
    set: Option<[f32; 3]>,
}

impl Default for VowelBody {
    fn default() -> Self {
        Self { modes: Modes::new(), set: None }
    }
}

impl VowelBody {
    pub fn start(&mut self) {
        self.modes.still();
    }
    #[inline(always)]
    pub fn run(&mut self, [x, place, size]: [&Row; 3], out: &mut [f32], rate: f32) {
        let (at, size) = (place[0].clamp(0.0, 4.0), size[0].clamp(0.4, 2.5));
        if self.set != Some([rate, at, size]) {
            self.set = Some([rate, at, size]);
            let k = (at as usize).min(3);
            let t = at - k as f32;
            for (i, (a, b)) in MOUTH[k].iter().zip(&MOUTH[k + 1]).enumerate() {
                let mid = |a: f32, b: f32| a + (b - a) * t;
                // Pitches move evenly to the ear.
                let f = (a.0.ln() + (b.0.ln() - a.0.ln()) * t).exp() * size;
                let wide = mid(a.2, b.2) * size * 1.3;
                let keep = (-std::f32::consts::PI * wide / rate).exp();
                let (s, c) = (TAU * f.min(rate * 0.45) / rate).sin_cos();
                // The ends of high notes would fall between the narrow peaks, hence a little more than nature gives.
                self.modes.set(i, [c * keep, s * keep, crate::gain(mid(a.1, b.1) * 0.75) * (1.0 - keep) * 5.0]);
            }
        }
        self.modes.run(5, &x[..out.len()], out);
    }
}
