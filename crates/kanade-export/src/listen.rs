//! Pictures and numbers that stand in for ears.

use kanade_core::Result;
use kanade_engine::render::Stereo;
use rustfft::{FftPlanner, num_complex::Complex};

/// Names and limits of the regions of hearing, in Hz.
pub const REGIONS: [(&str, f32, f32); 7] = [("sub", 20.0, 60.0), ("bass", 60.0, 200.0), ("low mids", 200.0, 500.0), ("mids", 500.0, 2000.0), ("presence", 2000.0, 5000.0), ("brightness", 5000.0, 10000.0), ("air", 10000.0, 20000.0)];

const SIZE: usize = 8192;

/// Power in each bin for `columns` moments spread over the piece.
pub fn power(sound: &Stereo, columns: usize) -> Vec<Vec<f32>> {
    let fft = FftPlanner::new().plan_fft_forward(SIZE);
    let window: Vec<f32> = (0..SIZE).map(|i| 0.5 - 0.5 * (i as f32 * std::f32::consts::TAU / SIZE as f32).cos()).collect();
    let n = sound[0].len();
    let mut buffer = vec![Complex::default(); SIZE];
    (0..columns)
        .map(|c| {
            let middle = (c as f64 + 0.5) / columns as f64 * n as f64;
            let start = middle as isize - SIZE as isize / 2;
            let at = |side: usize, i: usize| usize::try_from(start + i as isize).ok().and_then(|k| sound[side].get(k)).copied().unwrap_or(0.0);
            // Both sides at once: left as the real part, right as the imaginary one.
            for (i, b) in buffer.iter_mut().enumerate() {
                *b = Complex::new(at(0, i) * window[i], at(1, i) * window[i]);
            }
            fft.process(&mut buffer);
            (0..SIZE / 2).map(|k| (buffer[k].norm_sqr() + buffer[(SIZE - k) % SIZE].norm_sqr()) * 0.5 * (4.0 / SIZE as f32).powi(2)).collect()
        })
        .collect()
}

/// Average power of a mono sound in each narrow band, and how many Hz lie between two of them.
pub fn spectrum(x: &[f32], rate: u32) -> (Vec<f32>, f32) {
    let size = x.len().next_power_of_two().clamp(2048, 32768);
    let size = if size > x.len() && size > 2048 { size / 2 } else { size };
    let fft = FftPlanner::new().plan_fft_forward(size);
    let mut sum = vec![0f32; size / 2];
    let last = x.len().saturating_sub(size);
    let count = last / (size / 2) + 1;
    for c in 0..count {
        let from = if count > 1 { last * c / (count - 1) } else { 0 };
        let mut b: Vec<Complex<f32>> = (0..size).map(|i| Complex::new(x.get(from + i).copied().unwrap_or(0.0) * (0.5 - 0.5 * (i as f32 * std::f32::consts::TAU / size as f32).cos()), 0.0)).collect();
        fft.process(&mut b);
        for (s, v) in sum.iter_mut().zip(&b) { *s += v.norm_sqr() / count as f32 }
    }
    (sum, rate as f32 / size as f32)
}

/// Share of the energy in each of [`REGIONS`], in dB below the whole.
pub fn balance(sound: &Stereo, rate: u32) -> [f32; 7] {
    let columns = (sound[0].len() / SIZE).clamp(1, 400);
    let mut sum = [0f64; 7];
    for column in power(sound, columns) {
        for (k, p) in column.iter().enumerate() {
            let hz = k as f32 * rate as f32 / SIZE as f32;
            if let Some(i) = REGIONS.iter().position(|r| hz >= r.1 && hz < r.2) {
                sum[i] += *p as f64;
            }
        }
    }
    let all = sum.iter().sum::<f64>().max(1e-20);
    sum.map(|s| (10.0 * (s / all).max(1e-10).log10()) as f32)
}

/// 1 when both sides are the same, 0 when unrelated, below 0 when they cancel in mono.
pub fn sameness(sound: &Stereo) -> f32 {
    let (mut lr, mut ll, mut rr) = (0f64, 0f64, 0f64);
    for (l, r) in sound[0].iter().zip(&sound[1]) {
        lr += (l * r) as f64;
        ll += (l * l) as f64;
        rr += (r * r) as f64;
    }
    if ll * rr <= 0.0 { 1.0 } else { (lr / (ll * rr).sqrt()) as f32 }
}

/// A picture of the piece: time from left to right, pitch from 30 Hz (bottom) to 16 kHz (top).
/// Thin lines mark 100 Hz, 1 kHz and 10 kHz. The strip below shows the level.
pub fn picture(sound: &Stereo, rate: u32, width: usize, height: usize) -> Result<Vec<u8>> {
    let strip = height / 6;
    let tall = height - strip;
    let columns = power(sound, width);
    let bin = |y: f32| 30.0 * (16000f32 / 30.0).powf(1.0 - y / tall as f32) * SIZE as f32 / rate as f32;
    // One hue from the dark surface to near white.
    let ramp = [(20.0, 20.0, 23.0), (92.0, 46.0, 30.0), (196.0, 96.0, 52.0), (240.0, 172.0, 116.0), (255.0, 244.0, 228.0)];
    let color = |t: f32| {
        let t = t.clamp(0.0, 1.0) * 4.0;
        let i = (t as usize).min(3);
        let f = t - i as f32;
        let (a, b) = (ramp[i], ramp[i + 1]);
        [(a.0 + (b.0 - a.0) * f) as u8, (a.1 + (b.1 - a.1) * f) as u8, (a.2 + (b.2 - a.2) * f) as u8]
    };
    let mut pixels = vec![0u8; width * height * 3];
    let lines: Vec<usize> = [100f32, 1000.0, 10000.0].iter().map(|hz| ((1.0 - (hz / 30.0).ln() / (16000f32 / 30.0).ln()) * tall as f32) as usize).collect();
    for (x, column) in columns.iter().enumerate() {
        for y in 0..tall {
            let (b, a) = (bin(y as f32), bin(y as f32 + 1.0));
            let (first, last) = (a as usize, (b as usize).max(a as usize + 1).min(column.len()));
            let p = column[first.min(column.len() - 1)..last].iter().fold(0f32, |m, v| m.max(*v));
            let mut c = color((10.0 * p.max(1e-12).log10() + 90.0) / 75.0);
            if lines.contains(&y) {
                c = c.map(|v| v.saturating_add(26));
            }
            pixels[(y * width + x) * 3..][..3].copy_from_slice(&c);
        }
        let n = sound[0].len();
        let (a, b) = (x * n / width, ((x + 1) * n / width).max(x * n / width + 1).min(n));
        let peak = sound.iter().flat_map(|s| &s[a.min(n - 1)..b]).fold(0f32, |m, v| m.max(v.abs())).min(1.0);
        for y in 0..strip {
            let on = (y as f32 + 0.5 - strip as f32 / 2.0).abs() <= peak * (strip as f32 / 2.0 - 2.0);
            let c = if y == 0 { [58, 58, 62] } else if on { [236, 138, 88] } else { [28, 28, 32] };
            pixels[((tall + y) * width + x) * 3..][..3].copy_from_slice(&c);
        }
    }
    let bad = |e: png::EncodingError| kanade_core::Error(format!("The picture could not be made: {e}"));
    let mut out = vec![];
    let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().map_err(bad)?;
    writer.write_image_data(&pixels).map_err(bad)?;
    writer.finish().map_err(bad)?;
    Ok(out)
}

/// How many bands [`bands`] tells apart, each a third of an octave, from 40 Hz up.
pub const BANDS: usize = 26;

/// The middle of a band, in Hz.
pub fn band_hz(i: usize) -> f32 {
    40.0 * 2f32.powf(i as f32 / 3.0)
}

/// Power in each band, `every` seconds from the start on.
pub fn bands(sound: &Stereo, rate: u32, every: f64) -> Vec<[f32; BANDS]> {
    let columns = (sound[0].len() as f64 / rate as f64 / every).round().max(1.0) as usize;
    let edge = |i: usize| (band_hz(i) * 2f32.powf(-1.0 / 6.0) * SIZE as f32 / rate as f32).round() as usize;
    power(sound, columns).into_iter().map(|c| std::array::from_fn(|i| c[edge(i).min(c.len() - 1)..edge(i + 1).clamp(edge(i).min(c.len() - 1) + 1, c.len())].iter().sum())).collect()
}

/// How the end of a loop meets its beginning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seam {
    /// The step of the wave there, against the largest one nearby. Above 1 it stands out.
    pub click: f32,
    /// How much louder it gets, in dB, and the most that happens at the other places given.
    pub level: f32,
    pub usual_level: f32,
    /// How different the tone is, from 0 to 1, and the most at the other places.
    pub tone: f32,
    pub usual_tone: f32,
}

/// Looks at the seam of a loop, and at other `places` (in samples) to compare with.
pub fn seam(sound: &Stereo, rate: u32, places: &[usize]) -> Seam {
    let n = sound[0].len();
    let get = |side: usize, i: isize| sound[side][i.rem_euclid(n as isize) as usize];
    let near = (rate as isize / 50).min(n as isize / 4).max(2);
    let mut click = 0f32;
    for side in 0..2 {
        let step = |i: isize| (get(side, i) - get(side, i - 1)).abs();
        let around = (-near..near).filter(|i| *i != 0).map(step).fold(0f32, f32::max);
        let here = step(0);
        // Steps nobody hears do not count.
        if here > 0.004 { click = click.max(here / around.max(0.002)) }
    }
    let size = (rate as usize / 4).min(n / 2).max(1);
    let fft = FftPlanner::new().plan_fft_forward(size);
    let look = |from: isize| -> (f32, [f32; BANDS]) {
        let mut sum = 0f32;
        let mut b: Vec<Complex<f32>> = (0..size).map(|i| {
            let (l, r) = (get(0, from + i as isize), get(1, from + i as isize));
            sum += l * l + r * r;
            Complex::new(l, r) * (0.5 - 0.5 * (i as f32 * std::f32::consts::TAU / size as f32).cos())
        }).collect();
        fft.process(&mut b);
        let mut out = [0f32; BANDS];
        for (k, c) in b.iter().enumerate().skip(1) {
            let hz = k.min(size - k) as f32 * rate as f32 / size as f32;
            let i = (3.0 * (hz / 40.0).log2()).round();
            if (0.0..BANDS as f32).contains(&i) { out[i as usize] += c.norm_sqr().powf(0.3) }
        }
        (10.0 * (sum / size as f32).max(1e-9).log10(), out)
    };
    let meet = |at: isize| {
        let (a, b) = (look(at - size as isize), look(at));
        let dot = |x: &[f32; BANDS], y: &[f32; BANDS]| x.iter().zip(y).map(|(a, b)| a * b).sum::<f32>();
        let tone = 1.0 - dot(&a.1, &b.1) / (dot(&a.1, &a.1) * dot(&b.1, &b.1)).sqrt().max(1e-9);
        ((b.0 - a.0).abs(), if a.0.max(b.0) < -70.0 { 0.0 } else { tone.clamp(0.0, 1.0) })
    };
    let here = meet(0);
    let usual = places.iter().filter(|p| **p > size && **p + size < n).map(|p| meet(*p as isize)).fold((0f32, 0f32), |m, x| (m.0.max(x.0), m.1.max(x.1)));
    Seam { click, level: here.0, usual_level: usual.0, tone: here.1, usual_tone: usual.1 }
}

/// Beats per minute that a piece seems to have, best first, each with how clearly it shows (0 to 1).
pub fn tempos(sound: &Stereo, rate: u32) -> Vec<(f32, f32)> {
    // Rises of the level in a few regions, a hundred times a second.
    let hop = (rate / 100).max(1) as usize;
    let mut flux = vec![0f32; sound[0].len() / hop];
    // Three simple filters part the low, middle and high sounds.
    for (low, high) in [(0.0, 150.0), (150.0, 2000.0), (2000.0, 9000.0)] {
        let k = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / rate as f32).exp();
        let (a, b) = (k(low), k(high));
        let (mut x, mut y, mut before) = (0f32, 0f32, -11.5f32);
        for (i, f) in flux.iter_mut().enumerate() {
            let mut sum = 0f32;
            for j in i * hop..(i + 1) * hop {
                let v = (sound[0][j] + sound[1][j]) * 0.5;
                y += b * (v - y);
                x += a * (y - x);
                sum += (y - x) * (y - x);
            }
            let level = (sum / hop as f32 + 1e-5).ln();
            *f += (level - before).max(0.0);
            before = level;
        }
    }
    let mean = flux.iter().sum::<f32>() / flux.len().max(1) as f32;
    flux.iter_mut().for_each(|x| *x -= mean);
    // A little blur, so that a beat between two steps still meets itself.
    let flux: Vec<f32> = (0..flux.len()).map(|i| (flux[i.saturating_sub(1)] + 2.0 * flux[i] + flux[(i + 1).min(flux.len() - 1)]) / 4.0).collect();
    let all = flux.iter().map(|x| x * x).sum::<f32>().max(1e-9);
    let agree = |lag: f32| {
        let (i, f) = (lag as usize, lag.fract());
        if i + 1 >= flux.len() { return 0.0 }
        (0..flux.len() - i - 1).map(|k| flux[k] * (flux[k + i] * (1.0 - f) + flux[k + i + 1] * f)).sum::<f32>() / all
    };
    // A tempo must also hold over two and four beats.
    let mut out: Vec<(f32, f32)> = (0..=560).map(|i| 50.0 + i as f32 * 0.25).map(|bpm| { let lag = 6000.0 / bpm; (bpm, (agree(lag) + agree(lag * 2.0) + agree(lag * 4.0)) / 3.0) }).collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut best: Vec<(f32, f32)> = vec![];
    for x in out { if best.len() < 5 && best.iter().all(|b| (b.0 / x.0 - 1.0).abs() > 0.04) { best.push(x) } }
    best
}
