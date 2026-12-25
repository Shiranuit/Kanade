use std::num::{NonZeroU8, NonZeroU32};
use std::path::Path;

use kanade_core::{Error, Result, fail};
use kanade_engine::render::Stereo;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    /// 16, 24 or 32 bits; 32 is floating point.
    Wav { bits: u8 },
    /// 16 or 24 bits.
    Flac { bits: u8 },
    /// Quality from 0 to 1.
    Ogg { quality: f32 },
    /// Kilobits per second.
    Mp3 { kbps: u32 },
    M4a { kbps: u32 },
}

impl Format {
    /// A good default for a file name ending. `quality` runs from 0 to 1.
    pub fn from_name(path: &Path, bits: Option<u8>, quality: Option<f32>) -> Result<Self> {
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let q = quality.unwrap_or(0.7).clamp(0.0, 1.0);
        let pick = |steps: &[u32]| steps[((q * (steps.len() - 1) as f32).round() as usize).min(steps.len() - 1)];
        let bits_in = |ok: &[u8]| match bits {
            None => Ok(24),
            Some(b) if ok.contains(&b) => Ok(b),
            Some(b) => fail(format!("{b} bits is not possible for {ext}. Possible: {ok:?}")),
        };
        Ok(match ext.as_str() {
            "wav" => Self::Wav { bits: bits_in(&[16, 24, 32])? },
            "flac" => Self::Flac { bits: bits_in(&[16, 24])? },
            "ogg" => Self::Ogg { quality: q },
            "mp3" => Self::Mp3 { kbps: pick(&[128, 160, 192, 256, 320]) },
            "m4a" | "aac" => Self::M4a { kbps: pick(&[96, 128, 160, 192]) },
            _ => return fail(format!("\"{}\" must end in .wav, .flac, .ogg, .mp3 or .m4a", path.display())),
        })
    }
}

/// Whole numbers of `bits` bits, with a trace of noise in 16 bits that hides rounding.
fn integers(sound: &Stereo, bits: u8) -> Vec<i32> {
    let top = (1i64 << (bits - 1)) as f32;
    let mut seed = 0x2545_f491u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let mut out = Vec::with_capacity(sound[0].len() * 2);
    for (l, r) in sound[0].iter().zip(&sound[1]) {
        for x in [l, r] {
            let noise = if bits == 16 && *x != 0.0 { random() - random() } else { 0.0 };
            out.push((x * top + noise).round().clamp(-top, top - 1.0) as i32);
        }
    }
    out
}

/// Writes a file. `repeat` marks the whole of a WAV as a loop, which game engines understand.
pub fn write(path: &Path, sound: &Stereo, rate: u32, format: Format, repeat: bool) -> Result<()> {
    let bad = |e: &dyn std::fmt::Display| Error(format!("{} could not be written: {e}", path.display()));
    if sound[0].is_empty() {
        return fail("There is no sound to write");
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| bad(&e))?;
    }
    match format {
        Format::Wav { bits } => {
            let data: Vec<u8> = if bits == 32 {
                sound[0].iter().zip(&sound[1]).flat_map(|(l, r)| [l.to_le_bytes(), r.to_le_bytes()]).flatten().collect()
            } else {
                let bytes = bits as usize / 8;
                integers(sound, bits).iter().flat_map(|x| x.to_le_bytes().into_iter().take(bytes)).collect()
            };
            std::fs::write(path, wav(&data, rate, bits, sound[0].len() as u32, repeat)?).map_err(|e| bad(&e))
        }
        Format::Flac { bits } => {
            use flacenc::component::BitRepr;
            use flacenc::error::Verify;
            let config = flacenc::config::Encoder::default().into_verified().map_err(|e| bad(&e.1))?;
            let source = flacenc::source::MemSource::from_samples(&integers(sound, bits), 2, bits as usize, rate as usize);
            let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size).map_err(|e| bad(&format!("{e:?}")))?;
            let mut sink = flacenc::bitsink::ByteSink::new();
            stream.write(&mut sink).map_err(|e| bad(&format!("{e:?}")))?;
            let mut data = sink.as_slice().to_vec();
            // The smallest block size must leave out the last, shorter block; this encoder counts it,
            // and strict readers then expect another kind of stream.
            if let Some(header) = data.get_mut(8..12) {
                header.copy_within(2..4, 0);
            }
            std::fs::write(path, data).map_err(|e| bad(&e))
        }
        Format::Ogg { quality } => {
            use vorbis_rs::{VorbisBitrateManagementStrategy as Strategy, VorbisEncoderBuilder};
            let file = std::io::BufWriter::new(std::fs::File::create(path).map_err(|e| bad(&e))?);
            let (rate, two) = (NonZeroU32::new(rate).ok_or_else(|| bad(&"no sample rate"))?, NonZeroU8::MIN.saturating_add(1));
            let mut e = VorbisEncoderBuilder::new(rate, two, file).map_err(|e| bad(&e))?.bitrate_management_strategy(Strategy::QualityVbr { target_quality: quality }).build().map_err(|e| bad(&e))?;
            for (l, r) in sound[0].chunks(4096).zip(sound[1].chunks(4096)) {
                e.encode_audio_block([l, r]).map_err(|e| bad(&e))?;
            }
            use std::io::Write;
            e.finish().map_err(|e| bad(&e))?.flush().map_err(|e| bad(&e))
        }
        #[cfg(windows)]
        Format::Mp3 { kbps } => crate::windows_encoder::encode(path, &integers(sound, 16), rate, kbps, false).map_err(|e| bad(&e)),
        #[cfg(windows)]
        Format::M4a { kbps } => crate::windows_encoder::encode(path, &integers(sound, 16), rate, kbps, true).map_err(|e| bad(&e)),
        #[cfg(not(windows))]
        _ => fail("MP3 and M4A can only be written on Windows for now. OGG works everywhere"),
    }
}

fn wav(data: &[u8], rate: u32, bits: u8, frames: u32, repeat: bool) -> Result<Vec<u8>> {
    let Ok(size) = u32::try_from(data.len() + 200) else { return fail("The song is too long for a WAV file. Use FLAC") };
    let frame = bits as u32 / 4;
    let mut f = Vec::with_capacity(size as usize);
    f.extend(b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0");
    f.extend((if bits == 32 { 3u16 } else { 1 }).to_le_bytes());
    f.extend(2u16.to_le_bytes());
    f.extend(rate.to_le_bytes());
    f.extend((rate * frame).to_le_bytes());
    f.extend((frame as u16).to_le_bytes());
    f.extend((bits as u16).to_le_bytes());
    if repeat {
        f.extend(b"smpl");
        let period = 1_000_000_000 / rate;
        for v in [60, 0, 0, period, 60, 0, 0, 0, 1, 0, 0, 0, 0, frames - 1, 0, 0] {
            f.extend((v as u32).to_le_bytes());
        }
    }
    f.extend(b"data");
    f.extend((data.len() as u32).to_le_bytes());
    f.extend(data);
    if data.len() % 2 == 1 {
        f.push(0);
    }
    let riff = f.len() as u32 - 8;
    f[4..8].copy_from_slice(&riff.to_le_bytes());
    Ok(f)
}
