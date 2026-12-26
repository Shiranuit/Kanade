//! Rows of single waves to move through, each prepared for every height so that nothing folds back.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use kanade_core::patch::Table;
use kanade_core::{Result, fail};

use crate::sample::Sample;

/// Samples of one wave.
const SIZE: usize = 2048;
/// Ever fewer overtones, an octave at a time.
const LEVELS: usize = 10;

#[derive(Default)]
pub struct Waves {
    /// Wave by wave, and in each level by level.
    data: Vec<f32>,
    pub count: usize,
}

type Complex = [f32; 2];

fn fft(x: &mut [Complex], back: bool) {
    let n = x.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 { j ^= bit; bit >>= 1 }
        j |= bit;
        if i < j { x.swap(i, j) }
    }
    let mut len = 2;
    while len <= n {
        let a = std::f64::consts::TAU / len as f64 * if back { 1.0 } else { -1.0 };
        for part in x.chunks_mut(len) {
            for k in 0..len / 2 {
                let (s, c) = (a * k as f64).sin_cos();
                let (s, c) = (s as f32, c as f32);
                let (u, v) = (part[k], part[k + len / 2]);
                let v = [v[0] * c - v[1] * s, v[0] * s + v[1] * c];
                part[k] = [u[0] + v[0], u[1] + v[1]];
                part[k + len / 2] = [u[0] - v[0], u[1] - v[1]];
            }
        }
        len *= 2;
    }
}

impl Waves {
    /// From the overtones of each wave, the fundamental first.
    fn new(all: impl Iterator<Item = Vec<Complex>>) -> Self {
        let mut out = Self::default();
        for tones in all {
            // Evened out by its full form, so that no wave jumps out.
            let mut gain = 0.0;
            for level in 0..LEVELS {
                let most = (SIZE / 2 - 1) >> level;
                let mut x = vec![[0.0; 2]; SIZE];
                for (k, t) in tones.iter().take(most).enumerate() { (x[k + 1], x[SIZE - k - 1]) = (*t, [t[0], -t[1]]) }
                fft(&mut x, true);
                if level == 0 {
                    let peak = x.iter().map(|v| v[0].abs()).fold(1e-9, f32::max);
                    let mean = (x.iter().map(|v| v[0] * v[0]).sum::<f32>() / SIZE as f32).sqrt().max(1e-9);
                    gain = (1.0 / peak).min(0.6 / mean);
                }
                out.data.extend(x.iter().map(|v| v[0] * gain));
            }
            out.count += 1;
        }
        out
    }

    /// Where a wave that moves `step` with each sample is read: with as many overtones as fit below half the sample rate.
    pub fn level(step: f32) -> usize {
        ((step.max(1e-7) * SIZE as f32).log2().ceil().max(0.0) as usize).min(LEVELS - 1)
    }
    /// The value at `place` (0 to 1) and `phase` (0 to 1).
    #[inline(always)]
    pub fn at(&self, place: f32, phase: f32, level: usize) -> f32 {
        let place = place.clamp(0.0, 1.0) * (self.count - 1) as f32;
        let a = (place as usize).min(self.count - 1);
        let x = phase * SIZE as f32;
        let i = x as usize;
        let t = x - i as f32;
        let one = |w: usize| {
            let d = &self.data[(w * LEVELS + level) * SIZE..][..SIZE];
            d[i & (SIZE - 1)] * (1.0 - t) + d[(i + 1) & (SIZE - 1)] * t
        };
        let y = one(a);
        if a + 1 == self.count { return y }
        y + (one(a + 1) - y) * (place - a as f32)
    }
}

/// Strengths of overtones as they stand in a sine.
fn sines(x: impl Iterator<Item = f32>) -> Vec<Complex> {
    x.map(|a| [0.0, -a * 0.5]).collect()
}

fn named(name: &str) -> Vec<Vec<Complex>> {
    let row = |n: usize, f: &dyn Fn(f32, f32) -> f32| (0..n).map(|i| sines((1..=600).map(|h| f(i as f32 / (n - 1) as f32, h as f32)))).collect::<Vec<_>>();
    match name {
        // Several drawbars, pulled out one after the other.
        "organ" => {
            let bars = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 10.0, 12.0, 16.0];
            row(9, &|p, h| bars.iter().position(|b| *b == h).map_or(0.0, |i| (p * 8.0 + 1.0 - i as f32).clamp(0.0, 1.0) * 0.86f32.powi(i as i32)))
        }
        // The mouth goes from u over o, a and e to i.
        "voice" => {
            let mouths = [[325.0, 700.0, 2530.0], [450.0, 800.0, 2830.0], [800.0, 1150.0, 2900.0], [400.0, 1600.0, 2700.0], [320.0, 2000.0, 2950.0]];
            mouths.iter().map(|m| sines((1..=48).map(|h| {
                let hz = h as f32 * 165.0;
                (0..3).map(|k| { let d = (hz - m[k]) / (90.0 + 60.0 * k as f32); [1.0, 0.55, 0.3][k] / (1.0 + d * d) }).sum::<f32>() + 0.05 / h as f32
            }))).collect()
        }
        "glass" => row(8, &|p, h| if h == 1.0 { 1.0 } else if h % 3.0 == 0.0 || h % 7.0 == 0.0 { (0.5 * p + 0.08) * (-(h - 4.0 - 22.0 * p).powi(2) / 90.0).exp() } else { 0.0 }),
        // A pulse that grows narrower.
        "reed" => row(8, &|p, h| { let w = 0.5 - 0.44 * p; (std::f32::consts::PI * h * w).sin().abs() / h * (-h / 90.0).exp() }),
        // Only every second overtone, from a triangle to a square.
        "hollow" => row(8, &|p, h| if h % 2.0 == 1.0 { h.powf(-2.4 + 1.4 * p) } else { 0.0 }),
        _ => row(8, &|p, h| (-(h - 1.0) * 1.8 * (1.0 - p).powi(2)).exp() / h),
    }
}

/// The waves in a recording, one after the other.
fn cut(s: &Sample) -> Vec<Vec<Complex>> {
    let count = s.left.len() / SIZE;
    if count == 0 {
        // A single wave of another length.
        let mut x: Vec<Complex> = (0..SIZE).map(|i| { let p = i as f32 / SIZE as f32 * s.left.len() as f32; let a = p as usize; [s.left[a] + (s.left[(a + 1) % s.left.len()] - s.left[a]) * p.fract(), 0.0] }).collect();
        fft(&mut x, false);
        return vec![x[1..SIZE / 2].iter().map(|v| [v[0] / SIZE as f32, v[1] / SIZE as f32]).collect()];
    }
    // 64 are plenty, as those between are mixed.
    let used = count.min(64);
    (0..used).map(|i| {
        let k = if used == 1 { 0 } else { i * (count - 1) / (used - 1) };
        let mut x: Vec<Complex> = s.left[k * SIZE..][..SIZE].iter().map(|v| [*v, 0.0]).collect();
        fft(&mut x, false);
        x[1..SIZE / 2].iter().map(|v| [v[0] / SIZE as f32, v[1] / SIZE as f32]).collect()
    }).collect()
}

static READY: Mutex<Option<HashMap<String, Arc<Waves>>>> = Mutex::new(None);

/// The waves of a part, prepared once and then shared.
pub fn waves(table: &Table, file: Option<&PathBuf>) -> Result<Arc<Waves>> {
    let key = match file { Some(f) => f.display().to_string(), None => format!("{table:?}") };
    let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
    let all = ready.get_or_insert_default();
    if let Some(w) = all.get(&key) { return Ok(w.clone()) }
    let made = match (file, table) {
        (Some(f), _) => { let s = Sample::read(Path::new(f))?; if s.is_empty() { return fail(format!("{} is empty", f.display())) } cut(&s) }
        (None, Table::Named(n)) => named(n),
        (None, Table::Waves(w)) => w.iter().map(|w| sines(w.iter().copied())).collect(),
    };
    let w = Arc::new(Waves::new(made.into_iter()));
    // While one is drawn by hand, many come and go.
    if all.len() > 60 { all.retain(|_, w| Arc::strong_count(w) > 1) }
    all.insert(key, w.clone());
    Ok(w)
}
