//! Built-in instruments: a synth, a sampler and a SoundFont player.

use std::sync::Arc;

use kanade_core::{Envelope, Synth, Wave, Zone};

use crate::dsp::{Env, EnvelopeRates, Glide, Svf, SvfRates, cubic, pace};
use crate::sample::Sample;
use crate::unit::{Context, Event, Queue, Spec, Unit};

pub(crate) fn loudness(velocity: f32) -> f32 {
    velocity.clamp(0.0, 1.0).powf(1.4)
}

fn hz(pitch: f32) -> f32 {
    440.0 * 2f32.powf((pitch - 69.0) / 12.0)
}

const UNISON: usize = 8;

#[derive(Clone, Copy, Default)]
struct SynthVoice {
    id: u32,
    pitch: u8,
    velocity: f32,
    hz: f32,
    phases: [[f32; 2]; UNISON],
    amp: Env,
    filter: Env,
    svf: [Svf; 2],
    bend: Glide,
    age: u64,
}

pub struct SynthUnit {
    spec: Synth,
    rate: f32,
    amp: EnvelopeRates,
    filter: EnvelopeRates,
    voices: Vec<SynthVoice>,
    queue: Queue,
    clock: u64,
    last_hz: f32,
    noise: u32,
}

impl SynthUnit {
    pub fn new(spec: &Synth, rate: f32) -> Self {
        let mut s = Self { spec: spec.clone(), rate, amp: Default::default(), filter: Default::default(), voices: vec![SynthVoice::default(); 32], queue: Queue::default(), clock: 0, last_hz: 0.0, noise: 0x1234_5678 };
        s.configure(&mut Spec::Synth(spec.clone()));
        s
    }

    fn event_now(&mut self, e: Event) {
        match e {
            Event::On { pitch, velocity, id, .. } => {
                self.clock += 1;
                let i = self.voices.iter().position(|v| !v.amp.active()).unwrap_or_else(|| (0..self.voices.len()).min_by_key(|i| (!self.voices[*i].amp.releasing(), self.voices[*i].age)).unwrap_or(0));
                let target = hz(pitch as f32);
                let mut v = SynthVoice { id, pitch, velocity: loudness(velocity), hz: if self.spec.glide > 0.0 && self.last_hz > 0.0 { self.last_hz } else { target }, age: self.clock, ..Default::default() };
                for (k, p) in v.phases.iter_mut().enumerate().skip(1) {
                    *p = [(k as f32 * 0.618_034).fract(), (k as f32 * 0.381_966 + 0.2).fract()];
                }
                v.amp.start();
                v.filter.start();
                self.last_hz = target;
                self.voices[i] = v;
            }
            Event::Off { id, .. } => self.voices.iter_mut().filter(|v| v.id == id).for_each(|v| {
                v.amp.release();
                v.filter.release();
            }),
            Event::AllOff => self.voices.iter_mut().for_each(|v| {
                v.amp.release();
                v.filter.release();
            }),
            Event::Bend { id, by, gain } => self.voices.iter_mut().filter(|v| v.id == id && v.amp.active()).for_each(|v| v.bend.to(by, gain)),
            Event::Param { .. } => {}
        }
    }

    fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        let s = &self.spec;
        let n = (s.voices as usize).clamp(1, UNISON);
        let level = 0.32 / (n as f32).sqrt();
        let inverse = 1.0 / self.rate;
        let glide = if s.glide > 0.0 { pace(s.glide, self.rate) } else { 1.0 };
        let second = 2f32.powf(s.second_pitch / 12.0);
        let bend = Glide::pace(self.rate, 1);
        let mut tune = [(1.0, 0.0f32); UNISON];
        for (k, t) in tune.iter_mut().enumerate().take(n) {
            let x = if n > 1 { k as f32 / (n - 1) as f32 * 2.0 - 1.0 } else { 0.0 };
            *t = (2f32.powf(x * s.detune / 2400.0), x * 0.6);
        }
        for v in self.voices.iter_mut().filter(|v| v.amp.active()) {
            let target = hz(v.pitch as f32);
            let mut rates = SvfRates::default();
            for i in 0..l.len() {
                let open = v.filter.next(&self.filter);
                if i % 16 == 0 {
                    // Brighter when played harder, and a little brighter for higher notes.
                    let cutoff = s.cutoff_hz * 2f32.powf(s.filter_octaves * open * (0.4 + 0.6 * v.velocity) + (v.pitch as f32 - 60.0) / 36.0);
                    rates = SvfRates::new(cutoff, s.resonance, self.rate);
                }
                v.hz += (target - v.hz) * glide;
                let hz = v.hz * v.bend.step(bend);
                let mut out = [0.0f32; 2];
                for (k, (ratio, pan)) in tune.iter().enumerate().take(n) {
                    let step = (hz * ratio * inverse).min(0.5);
                    let a = wave(s.wave, v.phases[k][0], step);
                    let b = if s.blend > 0.0 { wave(s.second_wave, v.phases[k][1], step * second) } else { 0.0 };
                    v.phases[k][0] = wrap(v.phases[k][0] + step);
                    v.phases[k][1] = wrap(v.phases[k][1] + (step * second).min(0.5));
                    let x = a + (b - a) * s.blend;
                    out[0] += x * (1.0 - pan.max(0.0));
                    out[1] += x * (1.0 + pan.min(0.0));
                }
                if s.noise > 0.0 {
                    self.noise = self.noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let x = (self.noise as i32 as f32 / i32::MAX as f32) * s.noise;
                    out[0] += x;
                    out[1] += x;
                }
                let g = v.amp.next(&self.amp) * v.velocity * level * v.bend.gain;
                l[i] += v.svf[0].low(&rates, out[0]) * g;
                r[i] += v.svf[1].low(&rates, out[1]) * g;
            }
        }
    }
}

/// Brings a phase that has just passed 1 back into range.
#[inline]
fn wrap(p: f32) -> f32 {
    if p >= 1.0 { p - 1.0 } else { p }
}

/// One sample of a waveform, with its corners rounded so high notes stay clean.
#[inline(always)]
pub(crate) fn wave(w: Wave, p: f32, step: f32) -> f32 {
    let step = step.min(0.5);
    let blep = |t: f32| {
        if t < step {
            let x = t / step;
            x + x - x * x - 1.0
        } else if t > 1.0 - step {
            let x = (t - 1.0) / step;
            x * x + x + x + 1.0
        } else {
            0.0
        }
    };
    match w {
        Wave::Sine => crate::dsp::sin(p * std::f32::consts::TAU),
        Wave::Triangle => 1.0 - 4.0 * (p - 0.5).abs(),
        Wave::Saw => 2.0 * p - 1.0 - blep(p),
        Wave::Square => (if p < 0.5 { 1.0 } else { -1.0 }) + blep(p) - blep(wrap(p + 0.5)),
    }
}

impl Unit for SynthUnit {
    fn event(&mut self, offset: usize, e: Event) {
        self.queue.push(offset, e);
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        l.fill(0.0);
        r.fill(0.0);
        let mut queue = std::mem::replace(&mut self.queue, Queue::empty());
        queue.run(l.len(), |step| match step {
            Ok(e) => self.event_now(e),
            Err(part) => self.render(&mut l[part.clone()], &mut r[part]),
        });
        self.queue = queue;
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Synth(s) = spec {
            self.amp = EnvelopeRates::new(&s.amp, self.rate);
            self.filter = EnvelopeRates::new(&s.filter, self.rate);
            self.spec.clone_from(s);
        }
    }
}

pub struct SamplerData {
    pub zones: Vec<(Zone, Arc<Sample>)>,
    pub envelope: Envelope,
}

struct SamplerVoice {
    id: u32,
    sample: Arc<Sample>,
    at: f64,
    step: f64,
    gain: [f32; 2],
    looped: Option<(f64, f64)>,
    one_shot: bool,
    env: Env,
    bend: Glide,
    age: u64,
}

pub struct SamplerUnit {
    data: Arc<SamplerData>,
    rates: EnvelopeRates,
    rate: f32,
    voices: Vec<SamplerVoice>,
    queue: Queue,
    clock: u64,
}

const SAMPLER_VOICES: usize = 96;

impl SamplerUnit {
    pub fn new(data: Arc<SamplerData>, rate: f32) -> Self {
        Self { rates: EnvelopeRates::new(&data.envelope, rate), data, rate, voices: Vec::with_capacity(SAMPLER_VOICES), queue: Queue::default(), clock: 0 }
    }
    fn event_now(&mut self, e: Event) {
        match e {
            Event::On { pitch, velocity, id, .. } => {
                let v = (velocity * 127.0).round() as u8;
                for (z, s) in self.data.zones.iter().filter(|(z, _)| (z.low_key..=z.high_key).contains(&pitch) && (z.low_velocity..=z.high_velocity).contains(&v)) {
                    self.clock += 1;
                    let g = loudness(velocity) * crate::gain(z.gain_db);
                    let mut env = Env::default();
                    env.start();
                    let voice = SamplerVoice {
                        id,
                        sample: s.clone(),
                        at: (z.skip.max(0.0) * self.rate) as f64,
                        step: 2f64.powf((pitch as f64 - z.root as f64) / 12.0),
                        gain: [g * (1.0 - z.pan.max(0.0)), g * (1.0 + z.pan.min(0.0))],
                        looped: z.loop_range.map(|(a, b)| ((a * self.rate) as f64, (b * self.rate) as f64)).filter(|(a, b)| *b > *a + 8.0),
                        one_shot: z.one_shot,
                        env,
                        bend: Glide::default(),
                        age: self.clock,
                    };
                    if self.voices.len() < SAMPLER_VOICES {
                        self.voices.push(voice);
                    } else if let Some(old) = self.voices.iter_mut().min_by_key(|v| (!v.env.releasing(), v.age)) {
                        *old = voice;
                    }
                }
            }
            Event::Off { id, .. } => self.voices.iter_mut().filter(|v| v.id == id && !v.one_shot).for_each(|v| v.env.release()),
            Event::AllOff => self.voices.iter_mut().for_each(|v| v.env.release()),
            Event::Bend { id, by, gain } => self.voices.iter_mut().filter(|v| v.id == id).for_each(|v| v.bend.to(by, gain)),
            Event::Param { .. } => {}
        }
    }
    fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        let bend = Glide::pace(self.rate, 1);
        for v in &mut self.voices {
            let (a, b) = (&v.sample.left, &v.sample.right);
            let end = a.len() as f64;
            let mono = Arc::ptr_eq(a, b);
            for i in 0..l.len() {
                if v.at >= end || !v.env.active() {
                    v.at = end;
                    break;
                }
                let k = v.at as usize;
                let t = (v.at - k as f64) as f32;
                let read = |x: &[f32]| {
                    let g = |i: usize| x.get(i).copied().unwrap_or(0.0);
                    cubic(if k > 0 { x[k - 1] } else { 0.0 }, x[k], g(k + 1), g(k + 2), t)
                };
                let e = v.env.next(&self.rates) * v.bend.gain;
                let x = read(a);
                l[i] += x * e * v.gain[0];
                r[i] += if mono { x } else { read(b) } * e * v.gain[1];
                v.at += v.step * v.bend.step(bend) as f64;
                if let Some((from, to)) = v.looped {
                    while v.at >= to {
                        v.at -= to - from;
                    }
                }
            }
        }
        self.voices.retain(|v| v.env.active() && v.at < v.sample.len() as f64);
    }
}

impl Unit for SamplerUnit {
    fn event(&mut self, offset: usize, e: Event) {
        self.queue.push(offset, e);
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        l.fill(0.0);
        r.fill(0.0);
        let mut queue = std::mem::replace(&mut self.queue, Queue::empty());
        queue.run(l.len(), |step| match step {
            Ok(e) => self.event_now(e),
            Err(part) => self.render(&mut l[part.clone()], &mut r[part]),
        });
        self.queue = queue;
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::Sampler(d) = spec {
            self.rates = EnvelopeRates::new(&d.envelope, self.rate);
            self.data = d.clone();
        }
    }
}

/// Reads a SoundFont.
pub fn load_font(file: std::fs::File) -> kanade_core::Result<rustysynth::SoundFont> {
    rustysynth::SoundFont::new(&mut std::io::BufReader::new(file)).map_err(|e| kanade_core::Error(format!("This is not a usable SoundFont: {e:?}")))
}

pub struct FontUnit {
    synth: rustysynth::Synthesizer,
    queue: Queue,
    /// Which note each channel plays. The first is for all that keep their pitch, and the others for one each, because
    /// here a whole channel bends at once.
    bent: [Option<(u32, u8)>; LANES.len()],
    lane: usize,
}

/// Channels for notes that bend; the tenth would be drums.
const LANES: [i32; 14] = [1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15];
/// Semitones a channel can bend.
const REACH: f32 = 48.0;

/// At most 1. The player squares what it gets.
fn loud(synth: &mut rustysynth::Synthesizer, channel: i32, gain: f32) {
    let x = (gain.clamp(0.0, 1.0).sqrt() * 16256.0).round() as i32;
    synth.process_midi_message(channel, 0xB0, 11, x >> 7);
    synth.process_midi_message(channel, 0xB0, 43, x & 127);
}

fn turn(synth: &mut rustysynth::Synthesizer, channel: i32, semitones: f32) {
    let x = ((semitones / REACH * 8192.0).round() as i32 + 8192).clamp(0, 16383);
    synth.process_midi_message(channel, 0xE0, x & 127, x >> 7);
}

impl FontUnit {
    pub fn new(font: &Arc<rustysynth::SoundFont>, bank: u8, program: u8, rate: u32) -> kanade_core::Result<Self> {
        let mut settings = rustysynth::SynthesizerSettings::new(rate as i32);
        settings.enable_reverb_and_chorus = false;
        settings.maximum_polyphony = 128;
        let synth = rustysynth::Synthesizer::new(font, &settings).map_err(|e| kanade_core::Error(format!("The SoundFont player could not start: {e:?}")))?;
        let mut s = Self { synth, queue: Queue::default(), bent: [None; LANES.len()], lane: 0 };
        for c in LANES {
            for (control, value) in [(101, 0), (100, 0), (6, REACH as i32), (38, 0)] { s.synth.process_midi_message(c, 0xB0, control, value) }
        }
        s.configure(&mut Spec::SoundFont { bank, program });
        Ok(s)
    }
}

impl Unit for FontUnit {
    fn event(&mut self, offset: usize, e: Event) {
        self.queue.push(offset, e);
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        let (synth, bent, lane) = (&mut self.synth, &mut self.bent, &mut self.lane);
        self.queue.run(l.len(), |step| match step {
            Ok(Event::On { pitch, velocity, id, bends }) => {
                let mut channel = 0;
                if bends {
                    // The one unused for longest, so that what rings on elsewhere keeps its pitch.
                    let i = (0..LANES.len()).map(|k| (*lane + k) % LANES.len()).find(|i| bent[*i].is_none()).unwrap_or(*lane);
                    if let Some((_, old)) = bent[i].replace((id, pitch)) { synth.note_off(LANES[i], old as i32) }
                    *lane = (i + 1) % LANES.len();
                    channel = LANES[i];
                    turn(synth, channel, 0.0);
                    loud(synth, channel, 1.0);
                }
                synth.note_on(channel, pitch as i32, (velocity * 127.0).round().clamp(1.0, 127.0) as i32)
            }
            Ok(Event::Off { pitch, id }) => match bent.iter().position(|b| b.is_some_and(|b| b.0 == id)) {
                Some(i) => {
                    bent[i] = None;
                    synth.note_off(LANES[i], pitch as i32)
                }
                None => synth.note_off(0, pitch as i32),
            },
            Ok(Event::AllOff) => {
                bent.fill(None);
                synth.note_off_all(false)
            }
            Ok(Event::Bend { id, by, gain }) => {
                if let Some(i) = bent.iter().position(|b| b.is_some_and(|b| b.0 == id)) { turn(synth, LANES[i], by); loud(synth, LANES[i], gain) }
            }
            Ok(Event::Param { .. }) => {}
            Err(part) => synth.render(&mut l[part.clone()], &mut r[part]),
        });
    }
    fn configure(&mut self, spec: &mut Spec) {
        if let Spec::SoundFont { bank, program } = spec {
            for c in std::iter::once(0).chain(LANES) {
                self.synth.process_midi_message(c, 0xB0, 0, *bank as i32);
                self.synth.process_midi_message(c, 0xC0, *program as i32, 0);
            }
        }
    }
}
