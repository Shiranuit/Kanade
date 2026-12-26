//! Runs an instrument at a sample rate of its own and brings its sound to the song's.

use crate::{Processor, Transport};

/// Samples looked at on each side of a point.
const REACH: usize = 32;
/// Finely spaced places between two samples.
const STEPS: usize = 512;

/// What makes the sound: an instrument, or something simpler in tests.
pub trait Source {
    fn note_on(&mut self, offset: u32, pitch: u8, velocity: f32, id: i32);
    fn note_off(&mut self, offset: u32, pitch: u8, id: i32);
    fn set_param(&mut self, offset: u32, id: u32, value: f64);
    fn process(&mut self, left: &mut [f32], right: &mut [f32], t: &Transport) -> bool;
}

impl Source for Processor {
    fn note_on(&mut self, offset: u32, pitch: u8, velocity: f32, id: i32) { self.note_on(offset, pitch, velocity, id) }
    fn note_off(&mut self, offset: u32, pitch: u8, id: i32) { self.note_off(offset, pitch, id) }
    fn set_param(&mut self, offset: u32, id: u32, value: f64) { self.set_param(offset, id, value) }
    fn process(&mut self, left: &mut [f32], right: &mut [f32], t: &Transport) -> bool { self.process(left, right, t) }
}

pub struct Rated<S = Processor> {
    inner: S,
    /// Samples of the instrument for each one of the song.
    step: f64,
    made: [Vec<f32>; 2],
    /// Where the next sample of the song lies in `made`.
    at: f64,
    /// A smooth curve through the samples, for each place between two.
    curve: Vec<f32>,
    fresh: [Vec<f32>; 2],
}

impl<S: Source> Rated<S> {
    /// The `inner` one must have been made ready for blocks of `inner_block`.
    pub fn new(inner: S, own_rate: f64, rate: f64, max_block: usize) -> Self {
        let step = own_rate / rate;
        // Nothing above what both rates can hold.
        let cut = (1.0 / step).min(1.0) * 0.97;
        let mut curve = Vec::with_capacity((STEPS + 1) * 2 * REACH);
        for s in 0..=STEPS {
            let start = curve.len();
            for k in 0..2 * REACH {
                let x = k as f64 - (REACH as f64 - 1.0) - s as f64 / STEPS as f64;
                let sinc = if x.abs() < 1e-9 { cut } else { (std::f64::consts::PI * x * cut).sin() / (std::f64::consts::PI * x) };
                curve.push((sinc * bell(x / REACH as f64)) as f32);
            }
            // Steady sound keeps its level exactly.
            let sum: f32 = curve[start..].iter().sum();
            curve[start..].iter_mut().for_each(|c| *c /= sum);
        }
        let room = inner_block(own_rate, rate, max_block) + 4 * REACH;
        let empty = || { let mut v = Vec::with_capacity(room * 2); v.resize(2 * REACH, 0.0); v };
        Self { inner, step, made: [empty(), empty()], at: REACH as f64 - 1.0, curve, fresh: [vec![0.0; room], vec![0.0; room]] }
    }

    /// A place in the song's next block, as a place in the instrument's.
    fn place(&self, offset: u32) -> u32 {
        (self.at + offset as f64 * self.step + REACH as f64 + 1.0 - self.made[0].len() as f64).round().max(0.0) as u32
    }
    pub fn note_on(&mut self, offset: u32, pitch: u8, velocity: f32, id: i32) {
        self.inner.note_on(self.place(offset), pitch, velocity, id)
    }
    pub fn note_off(&mut self, offset: u32, pitch: u8, id: i32) {
        self.inner.note_off(self.place(offset), pitch, id)
    }
    pub fn set_param(&mut self, offset: u32, id: u32, value: f64) {
        self.inner.set_param(self.place(offset), id, value)
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], t: &Transport) -> bool {
        let n = left.len().min(right.len());
        if n == 0 { return true }
        let last = self.at + (n - 1) as f64 * self.step;
        let need = (last as usize + REACH + 1).saturating_sub(self.made[0].len());
        if need > self.fresh[0].len() { return false }
        let [l, r] = &mut self.fresh;
        l[..need].fill(0.0);
        r[..need].fill(0.0);
        // The same moment, counted in the instrument's own samples.
        let own = Transport { sample: (t.sample as f64 * self.step).round() as i64, ..*t };
        let ok = need == 0 || self.inner.process(&mut l[..need], &mut r[..need], &own);
        for (all, new) in self.made.iter_mut().zip(&self.fresh) { all.extend_from_slice(&new[..need]) }
        for i in 0..n {
            let at = self.at + i as f64 * self.step;
            let whole = at as usize;
            let part = (at - whole as f64) * STEPS as f64;
            let (s, f) = (part as usize, part.fract() as f32);
            let (a, b) = (&self.curve[s * 2 * REACH..][..2 * REACH], &self.curve[(s + 1).min(STEPS) * 2 * REACH..][..2 * REACH]);
            let from = whole + 1 - REACH;
            for (out, x) in [&mut *left, &mut *right].into_iter().zip(&self.made) {
                out[i] = x[from..from + 2 * REACH].iter().zip(a.iter().zip(b)).map(|(x, (a, b))| x * (a + (b - a) * f)).sum();
            }
        }
        self.at += n as f64 * self.step;
        // What lies behind is not needed any more.
        let gone = (self.at as usize + 1).saturating_sub(REACH).min(self.made[0].len());
        self.made.iter_mut().for_each(|m| { m.drain(..gone); });
        self.at -= gone as f64;
        ok
    }
}

/// The largest block an instrument with `own_rate` is asked for.
pub fn inner_block(own_rate: f64, rate: f64, max_block: usize) -> usize {
    (max_block as f64 * own_rate / rate).ceil() as usize + 2
}

/// Samples of the song that the sound comes late, for an instrument that is itself late by `own`.
pub fn latency(own_rate: f64, rate: f64, own: u32) -> u32 {
    ((REACH as f64 + 1.0 + own as f64) * rate / own_rate).round() as u32
}

/// Fades the curve out towards its ends (Kaiser, about 90 dB).
fn bell(x: f64) -> f64 {
    let i0 = |x: f64| (1..30).fold((1.0, 1.0), |(sum, term), k| { let t = term * (x / 2.0 / k as f64).powi(2); (sum + t, t) }).0;
    if x.abs() >= 1.0 { 0.0 } else { i0(9.0 * (1.0 - x * x).sqrt()) / i0(9.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sine of 1 kHz from the moment a note begins, and how many samples were asked for.
    struct Sine { rate: f64, begin: Option<u32>, t: Option<u64>, most: usize }
    impl Source for Sine {
        fn note_on(&mut self, offset: u32, _: u8, _: f32, _: i32) { self.begin = Some(offset) }
        fn note_off(&mut self, _: u32, _: u8, _: i32) {}
        fn set_param(&mut self, _: u32, _: u32, _: f64) {}
        fn process(&mut self, left: &mut [f32], right: &mut [f32], _: &Transport) -> bool {
            self.most = self.most.max(left.len());
            for i in 0..left.len() {
                if self.begin.is_some_and(|b| i as u32 >= b) { (self.begin, self.t) = (None, Some(0)) }
                if let Some(t) = &mut self.t {
                    left[i] = (*t as f64 / self.rate * 1000.0 * std::f64::consts::TAU).sin() as f32 * 0.5;
                    *t += 1;
                }
                right[i] = -left[i];
            }
            true
        }
    }

    #[test]
    fn a_sound_made_at_another_rate_keeps_its_pitch_place_and_purity() {
        let t = Transport { playing: true, tempo: 120.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
        for (own, rate) in [(44_100.0, 48_000.0), (48_000.0, 44_100.0), (44_100.0, 96_000.0), (96_000.0, 48_000.0)] {
            let most = inner_block(own, rate, 512);
            let mut x = Rated::new(Sine { rate: own, begin: None, t: None, most: 0 }, own, rate, 512);
            let (mut left, mut right, mut begin) = (vec![], vec![], 0);
            // Blocks of all sizes, down to a single sample.
            for (i, n) in [512, 1, 2, 100, 512, 37].into_iter().cycle().take(300).enumerate() {
                if i == 6 { begin = left.len() + 200; x.note_on(200, 60, 1.0, 1) }
                let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
                assert!(x.process(&mut l, &mut r, &t));
                left.extend(l);
                right.extend(r);
            }
            assert!(x.inner.most <= most, "{} samples in a block made for {most}", x.inner.most);
            // Against the ideal sine, once it is running.
            let late = latency(own, rate, 0) as usize;
            let from = begin + late + 2000;
            // Whole waves only, or the ends would count as a fault.
            let wave = (rate / 100.0) as usize;
            let part = from..from + (left.len() - 600 - from) / wave * wave;
            let (mut s, mut c, mut all) = (0.0, 0.0, 0.0);
            for i in part.clone() {
                let a = (i - begin - late) as f64 / rate * 1000.0 * std::f64::consts::TAU;
                let v = left[i] as f64;
                (s, c, all) = (s + v * a.sin(), c + v * a.cos(), all + v * v);
                assert_eq!(left[i], -right[i]);
            }
            let n = part.len() as f64;
            let (s, c) = (2.0 * s / n, 2.0 * c / n);
            assert!((s.hypot(c) - 0.5).abs() < 0.001, "{own} to {rate}: level {}", s.hypot(c));
            let rest = (all / n - (s * s + c * c) / 2.0).max(0.0).sqrt();
            assert!(rest < 0.0001, "{own} to {rate}: {rest} is not the sine");
            // At most one sample of either side from its place.
            let off = c.atan2(s) / std::f64::consts::TAU / 1000.0 * rate;
            assert!(off.abs() <= 1.0 + rate / own, "{own} to {rate}: {off} samples from its place");
        }
    }
}
