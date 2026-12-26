//! From rendered sound to files, and measurements of how it sounds.

mod files;
pub mod listen;
#[cfg(windows)]
mod windows_encoder;

use kanade_core::Result;
use kanade_engine::render::Stereo;

pub use files::{Format, ogg, write};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// Of the whole piece, as streaming services measure it.
    pub integrated: f64,
    /// The loudest three seconds.
    pub loudest: f64,
    /// Difference between quiet and loud parts, in LU.
    pub range: f64,
    /// The highest point of the real wave, also between samples, in dB.
    pub true_peak: f64,
}

pub fn loudness(sound: &Stereo, rate: u32) -> Result<Loudness> {
    use ebur128::{EbuR128, Mode};
    let bad = |e: ebur128::Error| kanade_core::Error(format!("Loudness could not be measured: {e}"));
    let mut m = EbuR128::new(2, rate, Mode::I | Mode::LRA | Mode::S | Mode::TRUE_PEAK).map_err(bad)?;
    let mut loudest = f64::NEG_INFINITY;
    let step = rate as usize / 10;
    for (l, r) in sound[0].chunks(step).zip(sound[1].chunks(step)) {
        m.add_frames_planar_f32(&[l, r]).map_err(bad)?;
        loudest = loudest.max(m.loudness_shortterm().unwrap_or(f64::NEG_INFINITY));
    }
    let peak = m.true_peak(0).map_err(bad)?.max(m.true_peak(1).map_err(bad)?);
    let floor = |x: f64| if x.is_finite() { x } else { -100.0 };
    Ok(Loudness { integrated: floor(m.loudness_global().map_err(bad)?), loudest: floor(loudest), range: m.loudness_range().map_err(bad)?, true_peak: floor(20.0 * peak.log10()) })
}

/// Brings the piece to `target` LUFS, but never past `ceiling` dB. Returns the change made, in dB.
pub fn bring_to(sound: &mut Stereo, rate: u32, target: f64, ceiling: f64) -> Result<f64> {
    let now = loudness(sound, rate)?;
    if now.integrated <= -70.0 {
        return kanade_core::fail("The song is silent, so its loudness cannot be set");
    }
    let change = (target - now.integrated).min(ceiling - now.true_peak);
    let g = 10f64.powf(change / 20.0) as f32;
    sound.iter_mut().flatten().for_each(|x| *x *= g);
    Ok(change)
}

/// Makes a piece that repeats without a seam: what rings on after `body` samples is laid over the start.
pub fn fold(sound: &mut Stereo, body: usize) {
    for side in sound {
        if side.len() > body && body > 0 {
            let tail = side.split_off(body);
            tail.iter().enumerate().for_each(|(i, x)| side[i % body] += x);
        }
    }
}
