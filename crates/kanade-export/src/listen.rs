//! Pictures and numbers that stand in for ears.

use kanade_core::Result;
use kanade_engine::render::Stereo;
use rustfft::{FftPlanner, num_complex::Complex};

/// Names and limits of the regions of hearing, in Hz.
pub const REGIONS: [(&str, f32, f32); 7] = [("sub", 20.0, 60.0), ("bass", 60.0, 200.0), ("low mids", 200.0, 500.0), ("mids", 500.0, 2000.0), ("presence", 2000.0, 5000.0), ("brightness", 5000.0, 10000.0), ("air", 10000.0, 20000.0)];

const SIZE: usize = 8192;

/// Power in each bin for `columns` moments spread over the piece.
fn power(sound: &Stereo, columns: usize) -> Vec<Vec<f32>> {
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
