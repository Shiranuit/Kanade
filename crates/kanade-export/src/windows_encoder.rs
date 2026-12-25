//! MP3 and AAC through the encoders that come with Windows.

use std::path::Path;

use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{Error, HSTRING, Interface, Result};

/// `samples` alternate left and right.
pub fn encode(path: &Path, samples: &[i32], rate: u32, kbps: u32, aac: bool) -> Result<()> {
    unsafe {
        // Already set up in another way on this thread is fine too.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let done = run(path, samples, rate, kbps, aac);
        let _ = MFShutdown();
        done
    }
}

unsafe fn run(path: &Path, samples: &[i32], rate: u32, kbps: u32, aac: bool) -> Result<()> {
    unsafe {
        let kind = if aac { MFAudioFormat_AAC } else { MFAudioFormat_MP3 };
        // Only combinations the encoder lists are accepted, so the closest of those is taken.
        let list = MFTranscodeGetAudioOutputAvailableTypes(&kind, MFT_ENUM_FLAG_ALL.0 as u32, None)?;
        let mut best: Option<(u32, IMFMediaType)> = None;
        for i in 0..list.GetElementCount()? {
            let t: IMFMediaType = list.GetElement(i)?.cast()?;
            let get = |key| t.GetUINT32(key).unwrap_or(0);
            if get(&MF_MT_AUDIO_NUM_CHANNELS) != 2 || get(&MF_MT_AUDIO_SAMPLES_PER_SECOND) != rate || (aac && get(&MF_MT_AAC_PAYLOAD_TYPE) != 0) {
                continue;
            }
            let off = get(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND).abs_diff(kbps * 125);
            if best.as_ref().is_none_or(|b| off < b.0) {
                best = Some((off, t));
            }
        }
        let Some((_, output)) = best else { return Err(Error::new(MF_E_INVALIDMEDIATYPE, format!("{rate} Hz is not possible here. Use 44100 or 48000"))) };
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, None)?;
        let stream = writer.AddStream(&output)?;
        let input = MFCreateMediaType()?;
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        input.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        for (key, value) in [(MF_MT_AUDIO_BITS_PER_SAMPLE, 16), (MF_MT_AUDIO_SAMPLES_PER_SECOND, rate), (MF_MT_AUDIO_NUM_CHANNELS, 2), (MF_MT_AUDIO_BLOCK_ALIGNMENT, 4), (MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate * 4)] {
            input.SetUINT32(&key, value)?;
        }
        writer.SetInputMediaType(stream, &input, None)?;
        writer.BeginWriting()?;
        let mut at = 0u64;
        for part in samples.chunks(rate as usize) {
            let bytes: Vec<u8> = part.iter().flat_map(|x| (*x as i16).to_le_bytes()).collect();
            let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut to = std::ptr::null_mut();
            buffer.Lock(&mut to, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            let time = |frames: u64| (frames * 10_000_000 / rate as u64) as i64;
            let frames = part.len() as u64 / 2;
            sample.SetSampleTime(time(at))?;
            sample.SetSampleDuration(time(at + frames) - time(at))?;
            writer.WriteSample(stream, &sample)?;
            at += frames;
        }
        writer.Finalize()
    }
}
