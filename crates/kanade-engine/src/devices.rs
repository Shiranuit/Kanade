//! Sound outputs and inputs of this computer, and recording from them.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use kanade_core::{Error, Result, fail};

use crate::Sample;

/// Records what the computer plays instead of a microphone.
pub const COMPUTER: &str = "What the computer plays";

/// Where sound goes and comes from. `None` is what the system has chosen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wanted {
    pub output: Option<String>,
    /// Samples per block. Fewer react faster, more never stutter.
    pub block: Option<u32>,
    /// Samples per second to calculate. The system converts them for the sound card. Its own rate when `None`.
    pub rate: Option<u32>,
    /// How many processor cores may play tracks at once. The sound is the same with any number.
    pub cores: usize,
}

fn name(d: &cpal::Device) -> Option<String> {
    d.description().ok().map(|d| d.name().to_string())
}

pub fn outputs() -> Vec<String> {
    cpal::default_host().output_devices().into_iter().flatten().filter_map(|d| name(&d)).collect()
}
pub fn inputs() -> Vec<String> {
    cpal::default_host().input_devices().into_iter().flatten().filter_map(|d| name(&d)).chain([COMPUTER.to_owned()]).collect()
}

/// The device with this name, or the system's when it is not there.
pub(crate) fn output(wanted: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    let named = wanted.and_then(|w| host.output_devices().ok()?.find(|d| name(d).as_deref() == Some(w)));
    named.or_else(|| host.default_output_device()).ok_or_else(|| Error("This computer has no sound output".into()))
}

/// Nanoseconds on a clock all sound threads share.
pub fn now() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

#[derive(Default)]
struct Heard {
    data: Mutex<Vec<f32>>,
    peak: AtomicU32,
    frames: AtomicU64,
    /// When the first of it reached the computer, from [`now`].
    first: OnceLock<i64>,
    broken: AtomicBool,
}

impl Heard {
    fn take<T: Copy>(&self, data: &[T], channels: usize, late: Duration, convert: impl Fn(T) -> f32) {
        self.first.get_or_init(|| now() - late.as_nanos() as i64);
        let mut all = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let mut peak = f32::from_bits(self.peak.load(Relaxed));
        for f in data.chunks_exact(channels) {
            let (l, r) = (convert(f[0]), convert(f[if channels > 1 { 1 } else { 0 }]));
            all.extend([l, r]);
            peak = peak.max(l.abs()).max(r.abs());
        }
        self.peak.store(peak.to_bits(), Relaxed);
        self.frames.store(all.len() as u64 / 2, Relaxed);
    }
}

/// Listens until it is finished or dropped.
pub struct Recorder {
    heard: Arc<Heard>,
    /// Dropping it ends the thread that holds the stream.
    _stop: mpsc::Sender<()>,
    pub rate: u32,
    pub device: String,
}

impl Recorder {
    pub fn start(input: Option<&str>) -> Result<Self> {
        let heard = Arc::new(Heard::default());
        let (stop, stopped) = mpsc::channel::<()>();
        let (tell, told) = mpsc::channel();
        let h = heard.clone();
        let input = input.map(str::to_owned);
        std::thread::spawn(move || {
            if std::env::var_os("KANADE_SILENT").is_some() {
                // For tests: a steady tone, so that no microphone is opened.
                let _ = tell.send(Ok((48000, "Test tone".to_owned())));
                // By the clock, since waiting takes longer than asked for.
                let (mut i, began) = (0u32, std::time::Instant::now());
                while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(Duration::from_millis(i as u64 / 48 + 10).saturating_sub(began.elapsed())) {
                    let block: Vec<f32> = (0..480).map(|k| ((i + k) as f32 * 440.0 / 48000.0 * std::f32::consts::TAU).sin() * 0.5).collect();
                    h.take(&block, 1, Duration::from_millis(10), |x| x);
                    i += 480;
                }
                return;
            }
            match open(input.as_deref(), h) {
                Ok((stream, rate, device)) => {
                    let _ = tell.send(Ok((rate, device)));
                    let _ = stopped.recv();
                    drop(stream);
                }
                Err(e) => drop(tell.send(Err(e))),
            }
        });
        let (rate, device) = told.recv_timeout(Duration::from_secs(10)).map_err(|_| Error("The sound input does not answer".into()))??;
        Ok(Self { heard, _stop: stop, rate, device })
    }
    pub fn seconds(&self) -> f64 {
        self.heard.frames.load(Relaxed) as f64 / self.rate as f64
    }
    /// The loudest moment since the last call, 0 to 1.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.heard.peak.swap(0, Relaxed))
    }
    pub fn is_broken(&self) -> bool {
        self.heard.broken.load(Relaxed)
    }
    /// When the recording began, on the clock of [`now`].
    pub fn began(&self) -> Option<i64> {
        self.heard.first.get().copied()
    }
    pub fn finish(self) -> Result<Sample> {
        let data = std::mem::take(&mut *self.heard.data.lock().unwrap_or_else(|e| e.into_inner()));
        if data.is_empty() {
            return fail(format!("Nothing arrived from {}. Is it plugged in, and may programs use the microphone? See Windows Settings, Privacy, Microphone", self.device));
        }
        Ok(Sample { left: data.iter().step_by(2).copied().collect(), right: data.iter().skip(1).step_by(2).copied().collect(), rate: self.rate })
    }
}

fn open(input: Option<&str>, heard: Arc<Heard>) -> Result<(cpal::Stream, u32, String)> {
    let host = cpal::default_host();
    let bad = |e: &dyn std::fmt::Display| Error(format!("The sound input could not be opened: {e}"));
    let device = if input == Some(COMPUTER) {
        output(None)?
    } else {
        let named = input.and_then(|w| host.input_devices().ok()?.find(|d| name(d).as_deref() == Some(w)));
        named.or_else(|| host.default_input_device()).ok_or_else(|| Error("This computer has no microphone or other sound input".into()))?
    };
    let config = if input == Some(COMPUTER) { device.default_output_config() } else { device.default_input_config() }.map_err(|e| bad(&e))?;
    let (format, config) = (config.sample_format(), cpal::StreamConfig::from(config));
    let (rate, channels) = (config.sample_rate, config.channels as usize);
    let late = |i: &cpal::InputCallbackInfo| { let t = i.timestamp(); t.callback.saturating_duration_since(t.capture) };
    let h = heard.clone();
    let trouble = move |e: cpal::Error| {
        eprintln!("Sound input: {e}");
        h.broken.store(true, Relaxed);
    };
    let stream = match format {
        cpal::SampleFormat::F32 => device.build_input_stream(config, move |d: &[f32], i: &cpal::InputCallbackInfo| heard.take(d, channels, late(i), |x| x), trouble, None),
        cpal::SampleFormat::I16 => device.build_input_stream(config, move |d: &[i16], i: &cpal::InputCallbackInfo| heard.take(d, channels, late(i), |x| x as f32 / 32768.0), trouble, None),
        cpal::SampleFormat::I32 => device.build_input_stream(config, move |d: &[i32], i: &cpal::InputCallbackInfo| heard.take(d, channels, late(i), |x| (x as f64 / 2147483648.0) as f32), trouble, None),
        f => return fail(format!("The sound input uses a format Kanade does not know: {f}")),
    }
    .map_err(|e| bad(&e))?;
    stream.play().map_err(|e| bad(&e))?;
    let label = if input == Some(COMPUTER) { COMPUTER.to_owned() } else { name(&device).unwrap_or_else(|| "Sound input".into()) };
    Ok((stream, rate, label))
}
