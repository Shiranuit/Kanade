//! Live playback through the computer's sound output.

use std::sync::{Arc, mpsc};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use kanade_core::{Error, Id, Project, Result};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::devices::{self, Wanted};
use crate::mixer::{Mixer, Shared};
use crate::plan::{Builder, Host, Plan, Stands};
use crate::reel::Keeper;
use crate::stage::Stage;
use crate::unit::Event;

enum Command {
    Plan(Box<Plan>),
    Play,
    Stop,
    Seek(i64),
    Event(usize, Event),
}

/// Lives on the audio thread.
struct Feed {
    mixer: Mixer,
    inbox: Consumer<Command>,
    outbox: Producer<Box<Plan>>,
    left: Vec<f32>,
    right: Vec<f32>,
    channels: usize,
    rate: f32,
    /// This thread has asked for a fast core.
    settled: bool,
    /// For tests: plays without being heard.
    silent: bool,
}

impl Feed {
    fn new(rate: u32, channels: usize, cores: usize) -> (Self, Producer<Command>, Consumer<Box<Plan>>, Arc<Shared>) {
        let (commands, inbox) = RingBuffer::<Command>::new(1024);
        let (outbox, old) = RingBuffer::<Box<Plan>>::new(1024);
        let mut mixer = Mixer::new(rate);
        mixer.set_cores(cores, true);
        let shared = mixer.shared.clone();
        let feed = Self { mixer, inbox, outbox, left: vec![0.0; 16384], right: vec![0.0; 16384], channels, rate: rate as f32, settled: false, silent: std::env::var_os("KANADE_SILENT").is_some() };
        (feed, commands, old, shared)
    }
    fn fill<T: Copy>(&mut self, data: &mut [T], late: Duration, convert: impl Fn(f32) -> T) {
        crate::fast_floats();
        if !std::mem::replace(&mut self.settled, true) { crate::crew::prefer_fast() }
        let start = Instant::now();
        // Old plans must find room to go back, or dropping them here would cost time.
        while self.outbox.slots() > 0 {
            match self.inbox.pop() {
                Ok(Command::Plan(p)) => {
                    if let Some(old) = self.mixer.swap(p) {
                        let _ = self.outbox.push(old);
                    }
                }
                Ok(Command::Play) => self.mixer.play(),
                Ok(Command::Stop) => self.mixer.stop(),
                Ok(Command::Seek(s)) => self.mixer.seek(s),
                Ok(Command::Event(unit, e)) => self.mixer.event(unit, e),
                Err(_) => break,
            }
        }
        let frames = data.len() / self.channels;
        let begin = (self.mixer.position() as f64 / self.rate as f64 * 1e9) as i64;
        self.mixer.shared.origin.store(crate::devices::now() + late.as_nanos() as i64 - begin, Relaxed);
        for part in data.chunks_mut(self.left.len() * self.channels) {
            let n = part.len() / self.channels;
            self.mixer.process(&mut self.left[..n], &mut self.right[..n]);
            if self.silent {
                self.left[..n].fill(0.0);
                self.right[..n].fill(0.0);
            }
            for (i, frame) in part.chunks_exact_mut(self.channels).enumerate() {
                // Beyond this the sound card would distort harshly anyway.
                let (l, r) = (self.left[i].clamp(-1.0, 1.0), self.right[i].clamp(-1.0, 1.0));
                frame.fill(convert(0.0));
                if self.channels == 1 {
                    frame[0] = convert((l + r) * 0.5);
                } else {
                    frame[0] = convert(l);
                    frame[1] = convert(r);
                }
            }
        }
        let share = start.elapsed().as_secs_f32() * self.rate / frames.max(1) as f32 * 1000.0;
        let load = &self.mixer.shared.load;
        let old = load.load(Relaxed) as f32;
        load.store((old + (share - old) * 0.1) as u32, Relaxed);
    }
}

/// What asks for the next piece of sound. It ends when this is dropped.
enum Drive {
    Card { _stream: cpal::Stream },
    Clock { _stop: mpsc::Sender<()> },
}

type Started = (Drive, Producer<Command>, Consumer<Box<Plan>>, Arc<Shared>);

fn bad(e: &dyn std::fmt::Display) -> Error {
    Error(format!("The sound output could not be opened: {e}"))
}

/// Keeps a song playing while it is being edited.
pub struct Player {
    _drive: Drive,
    commands: Producer<Command>,
    old: Consumer<Box<Plan>>,
    pub builder: Builder,
    pub shared: Arc<Shared>,
    pub rate: u32,
    pub device: String,
    latency: usize,
    keeper: Keeper,
}

impl Player {
    pub fn open(host: Box<dyn Host>, wanted: &Wanted) -> Result<Self> {
        if std::env::var_os("KANADE_SILENT").is_some_and(|s| s == "clock") {
            let rate = wanted.rate.unwrap_or(48000);
            return Ok(Self::with(Self::by_clock(rate, wanted.cores), rate, "No sound card".into(), host, wanted));
        }
        let device = devices::output(wanted.output.as_deref())?;
        let config = device.default_output_config().map_err(|e| bad(&e))?;
        let range = *config.buffer_size();
        let (format, mut config) = (config.sample_format(), cpal::StreamConfig::from(config));
        if let (Some(n), cpal::SupportedBufferSize::Range { min, max }) = (wanted.block, range) {
            config.buffer_size = cpal::BufferSize::Fixed(n.clamp(min, max));
        }
        let own = config.sample_rate;
        config.sample_rate = wanted.rate.unwrap_or(own);
        let started = match Self::start(&device, format, config, wanted.cores) {
            // Better at the sound card's own rate than not at all.
            Err(e) if config.sample_rate != own => {
                eprintln!("Not at {} Hz: {e}", config.sample_rate);
                config.sample_rate = own;
                Self::start(&device, format, config, wanted.cores)
            }
            x => x,
        };
        let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Default output".into());
        Ok(Self::with(started?, config.sample_rate, name, host, wanted))
    }

    fn with((drive, commands, old, shared): Started, rate: u32, device: String, host: Box<dyn Host>, wanted: &Wanted) -> Self {
        let keeper = Keeper::new(&shared, rate);
        let mut builder = Builder::new(rate, host, false);
        builder.library.cores = wanted.cores;
        Self { _drive: drive, commands, old, keeper, builder, shared, rate, device, latency: 0 }
    }

    /// For tests on computers without a sound card: a hundred times a second, as much as the time that went by.
    fn by_clock(rate: u32, cores: usize) -> Started {
        let (mut feed, commands, old, shared) = Feed::new(rate, 2, cores);
        let (stop, stopped) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let (began, mut done, mut block) = (Instant::now(), 0, vec![0.0f32; rate as usize / 100 * 2]);
            while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(Duration::from_millis(done * 10).saturating_sub(began.elapsed())) {
                feed.fill(&mut block, Duration::ZERO, |x| x);
                done += 1;
            }
        });
        (Drive::Clock { _stop: stop }, commands, old, shared)
    }

    fn start(device: &cpal::Device, format: cpal::SampleFormat, config: cpal::StreamConfig, cores: usize) -> Result<Started> {
        let (mut feed, commands, old, shared) = Feed::new(config.sample_rate, config.channels as usize, cores);
        let late = |i: &cpal::OutputCallbackInfo| { let t = i.timestamp(); t.playback.saturating_duration_since(t.callback) };
        let trouble = |e: cpal::Error| eprintln!("Sound output: {e}");
        let stream = match format {
            cpal::SampleFormat::F32 => device.build_output_stream(config, move |data: &mut [f32], i: &cpal::OutputCallbackInfo| feed.fill(data, late(i), |x| x), trouble, None),
            cpal::SampleFormat::I16 => device.build_output_stream(config, move |data: &mut [i16], i: &cpal::OutputCallbackInfo| feed.fill(data, late(i), |x| (x * 32767.0) as i16), trouble, None),
            cpal::SampleFormat::I32 => device.build_output_stream(config, move |data: &mut [i32], i: &cpal::OutputCallbackInfo| feed.fill(data, late(i), |x| (x as f64 * 2147483647.0) as i32), trouble, None),
            f => return Err(Error(format!("The sound output uses a format Kanade does not know: {f}"))),
        }
        .map_err(|e| bad(&e))?;
        stream.play().map_err(|e| bad(&e))?;
        Ok((Drive::Card { _stream: stream }, commands, old, shared))
    }

    fn send(&mut self, c: Command) {
        while self.old.pop().is_ok() {}
        // Full only if sound has stopped entirely; waiting would not help then.
        let _ = self.commands.push(c);
    }

    /// Plays this version of the song from now on. `stage` lets scenes decide about the layers, or no longer (`Some(None)`).
    pub fn update(&mut self, project: &Project, stage: Option<Option<Stage>>) {
        self.update_with(project, stage, &Stands::default())
    }
    /// The same, with kept sounds in place of some tracks.
    pub fn update_with(&mut self, project: &Project, stage: Option<Option<Stage>>, stands: &Stands) {
        let mut plan = self.builder.plan_with(project, stands);
        self.keeper.play(plan.reels(), plan.loop_range, self.shared.position.load(Relaxed));
        plan.unstage = matches!(stage, Some(None));
        plan.stage = stage.flatten();
        self.latency = plan.latency;
        self.send(Command::Plan(plan));
    }
    pub fn play(&mut self) {
        self.send(Command::Play);
    }
    pub fn stop(&mut self) {
        self.send(Command::Stop);
    }
    pub fn seek(&mut self, project: &Project, beat: f64) {
        let to = (project.clock().seconds(beat) * self.rate as f64).round() as i64;
        self.keeper.seek(to);
        self.send(Command::Seek(to));
    }
    /// Plays or releases a key on a channel.
    pub fn key(&mut self, channel: Id, pitch: u8, velocity: Option<f32>) {
        if let Some(slot) = self.builder.slot(channel) {
            let id = crate::plan::BY_HAND | pitch as u32;
            self.send(Command::Event(slot, velocity.map_or(Event::Off { pitch, id }, |velocity| Event::On { pitch, velocity, id, bends: false })));
        }
    }
    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }
    /// The second of the song that was heard at a moment on the clock of `devices::now`. Below 0 before it began.
    pub fn second_at(&self, moment: i64) -> f64 {
        (moment - self.shared.origin.load(Relaxed)) as f64 / 1e9 - self.latency as f64 / self.rate as f64
    }
    /// What is being heard now, in beats.
    pub fn beat(&self, project: &Project) -> f64 {
        let sample = self.shared.position.load(Relaxed) - if self.is_playing() { self.latency as i64 } else { 0 };
        project.clock().beat(sample.max(0) as f64 / self.rate as f64)
    }
}
