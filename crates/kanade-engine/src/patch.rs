//! Plays patches: small parts and formulas, worked out in short stretches rather than sample by sample.

use kanade_core::patch::{KNOBS, MOST_KNOBS, One, PartKind, Pass, Patch, Program, Step, Two};
use kanade_core::{EffectKind, Instrument, Result};

use crate::dsp::{Env, EnvelopeRates, Glide, Svf, SvfRates, cubic, pace};
use crate::instruments::{loudness, wave};
use crate::unit::{Context, Event, Queue, Spec, Unit};

/// Samples worked out at once.
const PIECE: usize = 32;
type Row = [f32; PIECE];

/// What a part remembers.
#[derive(Clone)]
enum State {
    Nothing,
    Phase(f32),
    Noise(u32),
    Random { phase: f32, now: f32, seed: u32 },
    Envelope(Env),
    Filter { svf: Svf, rates: SvfRates, at: (f32, f32) },
    Line { data: Vec<f32>, at: usize, low: f32 },
    One(f32),
}

/// What of a part does not change, worked out for the sample rate.
#[derive(Clone, Copy)]
enum Fixed {
    Nothing,
    Envelope(EnvelopeRates),
    Level(f32, f32),
}

struct Voice {
    state: Vec<State>,
    id: u32,
    pitch: u8,
    velocity: f32,
    bend: Glide,
    held: bool,
    active: bool,
    age: u64,
    /// Samples since the key was let go, and since anything was heard.
    free: usize,
    quiet: usize,
    time: f32,
    /// Fades out what has no envelope of its own.
    fade: f32,
}

pub struct PatchUnit {
    patch: Patch,
    program: Program,
    fixed: Vec<Fixed>,
    rows: Vec<Row>,
    /// Where the knobs stand, and where they are going.
    knobs: [(f32, f32); MOST_KNOBS],
    voices: Vec<Voice>,
    queue: Queue,
    clock: u64,
    rate: f32,
    effect: bool,
    shaped: bool,
}

fn noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *seed as i32 as f32 / i32::MAX as f32
}

impl PatchUnit {
    pub fn new(patch: &Patch, rate: f32, effect: bool) -> Result<Self> {
        let program = patch.program(effect)?;
        let fixed = patch.parts.iter().map(|p| match &p.kind {
            PartKind::Envelope(e) => Fixed::Envelope(EnvelopeRates::new(e, rate)),
            PartKind::Level { attack, release, .. } => Fixed::Level(pace(*attack, rate), pace(*release, rate)),
            _ => Fixed::Nothing,
        }).collect();
        let state = |voice: usize| patch.parts.iter().enumerate().map(|(i, p)| {
            let seed = 0x1234_5678u32.wrapping_add((voice * 977 + i * 7919) as u32);
            match &p.kind {
                PartKind::Wave { .. } => State::Phase(0.0),
                PartKind::Noise => State::Noise(seed),
                PartKind::Random { .. } => State::Random { phase: 1.0, now: 0.0, seed },
                PartKind::Envelope(_) => State::Envelope(Env::default()),
                PartKind::Filter { .. } => State::Filter { svf: Svf::default(), rates: SvfRates::default(), at: (f32::NAN, 0.0) },
                PartKind::Delay { longest, .. } => State::Line { data: vec![0.0; (longest * rate) as usize + 8], at: 0, low: 0.0 },
                PartKind::Slow { .. } => State::One(f32::NAN),
                PartKind::Level { .. } => State::One(0.0),
                PartKind::Value { .. } => State::Nothing,
            }
        }).collect::<Vec<_>>();
        let many = if effect { 1 } else { patch.voices.clamp(1, 32) as usize };
        let voices = (0..many).map(|i| Voice { state: state(i), id: 0, pitch: 60, velocity: 0.0, bend: Glide::default(), held: effect, active: effect, age: 0, free: 0, quiet: 0, time: 0.0, fade: 1.0 }).collect();
        let mut rows = vec![[0.0; PIECE]; program.registers];
        for (r, x) in &program.fixed { rows[*r] = [*x; PIECE] }
        let mut knobs = [(0.0, 0.0); MOST_KNOBS];
        for (k, n) in knobs.iter_mut().zip(&patch.knobs) { *k = (n.value, n.value) }
        Ok(Self { shaped: patch.has_envelope(), patch: patch.clone(), program, fixed, rows, knobs, voices, queue: Queue::default(), clock: 0, rate, effect })
    }

    fn turn(&mut self, new: &Patch) {
        for (k, n) in self.knobs.iter_mut().zip(&new.knobs) { k.1 = n.value }
    }

    fn event_now(&mut self, e: Event) {
        match e {
            Event::On { pitch, velocity, id, .. } => {
                self.clock += 1;
                let Some(i) = self.voices.iter().position(|v| !v.active).or_else(|| (0..self.voices.len()).min_by_key(|i| (self.voices[*i].held, self.voices[*i].age))) else { return };
                let v = &mut self.voices[i];
                for s in &mut v.state {
                    match s {
                        State::Phase(p) => *p = 0.0,
                        State::Random { phase, .. } => *phase = 1.0,
                        State::Envelope(e) => { *e = Env::default(); e.start() }
                        State::Filter { svf, at, .. } => (*svf, at.0) = (Svf::default(), f32::NAN),
                        State::Line { data, low, .. } => { data.fill(0.0); *low = 0.0 }
                        State::One(x) => *x = f32::NAN,
                        State::Nothing | State::Noise(_) => {}
                    }
                }
                (v.id, v.pitch, v.velocity, v.age) = (id, pitch, loudness(velocity), self.clock);
                v.bend = Glide::default();
                (v.held, v.active, v.free, v.quiet, v.time, v.fade) = (true, true, 0, 0, 0.0, 1.0);
            }
            Event::Off { id, .. } => self.voices.iter_mut().filter(|v| v.id == id).for_each(release),
            Event::AllOff => self.voices.iter_mut().for_each(release),
            Event::Bend { id, by } => self.voices.iter_mut().filter(|v| v.id == id && v.active).for_each(|v| v.bend.to(by)),
            Event::Param { .. } => {}
        }
    }

    /// Works out one voice for up to a piece. `sound` holds what comes in for effects.
    fn piece(&mut self, v: usize, l: &mut [f32], r: &mut [f32], from: usize, context: &Context) {
        let n = l.len();
        let voice = &mut self.voices[v];
        let rows = &mut self.rows;
        let rate = self.rate;
        if self.effect {
            rows[4][..n].copy_from_slice(l);
            rows[5][..n].copy_from_slice(r);
            for i in 0..n { rows[6][i] = (l[i] + r[i]) * 0.5 }
        } else {
            let hz = 440.0 * 2f32.powf((voice.pitch as f32 - 69.0) / 12.0);
            let old = voice.bend.ratio;
            let step = (voice.bend.step(Glide::pace(rate, PIECE)) - old) / n as f32;
            for i in 0..n { rows[0][i] = hz * (old + step * (i + 1) as f32) }
            rows[1] = [voice.pitch as f32 + voice.bend.semitones(); PIECE];
            rows[2] = [voice.velocity; PIECE];
            rows[3] = [if voice.held { 1.0 } else { 0.0 }; PIECE];
        }
        let step = context.bpm / 60.0 / rate as f64;
        for i in 0..n {
            rows[7][i] = if context.playing { context.beat + (from + i) as f64 * step } else { context.beat } as f32;
            rows[9][i] = voice.time + i as f32 / rate;
        }
        rows[8] = [context.bpm as f32; PIECE];
        voice.time += n as f32 / rate;

        for s in &self.program.steps {
            match *s {
                Step::One(f, a, o) => {
                    let a = rows[a];
                    let o = &mut rows[o][..n];
                    macro_rules! each { ($f:expr) => { for i in 0..n { o[i] = $f(a[i]) } } }
                    match f {
                        One::Minus => each!(|x: f32| -x),
                        One::Sin => each!(f32::sin),
                        One::Cos => each!(f32::cos),
                        One::Tanh => each!(f32::tanh),
                        One::Abs => each!(f32::abs),
                        One::Sqrt => each!(|x: f32| x.max(0.0).sqrt()),
                        One::Floor => each!(f32::floor),
                        One::Fract => each!(|x: f32| x - x.floor()),
                        One::Db => each!(|x: f32| crate::dsp::exp2(x * 0.166_096_4)),
                        One::Up => each!(crate::dsp::exp2),
                        One::Note => each!(|x: f32| 440.0 * crate::dsp::exp2((x - 69.0) / 12.0)),
                    }
                }
                Step::Two(f, a, b, o) => {
                    let (a, b) = (rows[a], rows[b]);
                    let o = &mut rows[o][..n];
                    macro_rules! each { ($f:expr) => { for i in 0..n { o[i] = $f(a[i], b[i]) } } }
                    match f {
                        Two::Add => each!(|x, y| x + y),
                        Two::Sub => each!(|x, y| x - y),
                        Two::Mul => each!(|x, y| x * y),
                        Two::Div => each!(|x, y: f32| if y.abs() < 1e-9 { 0.0 } else { x / y }),
                        Two::Pow => each!(|x: f32, y: f32| { let z = x.powf(y); if z.is_finite() { z } else { 0.0 } }),
                        Two::Min => each!(f32::min),
                        Two::Max => each!(f32::max),
                        Two::Less => each!(|x, y| if x < y { 1.0 } else { 0.0 }),
                        Two::More => each!(|x, y| if x > y { 1.0 } else { 0.0 }),
                    }
                }
                Step::Part(p, input, o) => {
                    let [a, b, c, d] = input.map(|r| rows[r]);
                    let o = &mut rows[o][..n];
                    match (&mut voice.state[p], &self.patch.parts[p].kind, &self.fixed[p]) {
                        (State::Phase(at), PartKind::Wave { shape, .. }, _) => for i in 0..n {
                            let step = a[i] / rate;
                            let x = *at + b[i];
                            o[i] = wave(*shape, x - x.floor(), step.abs().max(1e-7));
                            *at += step;
                            *at -= at.floor();
                        },
                        (State::Noise(seed), ..) => o.fill_with(|| noise(seed)),
                        (State::Random { phase, now, seed }, ..) => for i in 0..n {
                            if *phase >= 1.0 { *phase -= phase.floor(); *now = noise(seed) }
                            o[i] = *now;
                            *phase += (a[i] / rate).clamp(0.0, 1.0);
                        },
                        (State::Envelope(e), _, Fixed::Envelope(rates)) => o.fill_with(|| e.next(rates)),
                        (State::Filter { svf, rates, at }, PartKind::Filter { shape, .. }, _) => for i in 0..n {
                            if i % 8 == 0 && *at != (b[i], c[i]) {
                                *at = (b[i], c[i]);
                                *rates = SvfRates::new(b[i], c[i], rate);
                            }
                            let [low, band, high] = svf.all(rates, a[i]);
                            o[i] = match shape { Pass::Low => low, Pass::Band => band, Pass::High => high };
                        },
                        (State::Line { data, at, low }, ..) => {
                            let len = data.len();
                            for i in 0..n {
                                let dark = d[i].clamp(0.0, 0.99);
                                // Darkening delays a little by itself. Without this, high strings would be flat.
                                let own = if c[i] == 0.0 { 0.0 } else { dark / (1.0 - dark) };
                                let back = (b[i] * rate - own).clamp(3.0, (len - 4) as f32);
                                let k = back as usize;
                                let read = |j: usize| data[(*at + len - j) % len];
                                let y = cubic(read(k - 1), read(k), read(k + 1), read(k + 2), back - k as f32);
                                *low += (y - *low) * (1.0 - dark);
                                let x = a[i] + *low * c[i].clamp(-0.9999, 0.9999);
                                data[*at] = if x.is_finite() { x.clamp(-16.0, 16.0) } else { 0.0 };
                                *at = (*at + 1) % len;
                                o[i] = y;
                            }
                        }
                        (State::One(x), PartKind::Slow { .. }, _) => {
                            if !x.is_finite() { *x = a[0] }
                            let p = pace(b[0], rate);
                            for i in 0..n { *x += (a[i] - *x) * p; o[i] = *x }
                        }
                        (State::One(x), _, Fixed::Level(up, down)) => {
                            if !x.is_finite() { *x = 0.0 }
                            for i in 0..n {
                                let y = a[i].abs();
                                *x += (y - *x) * if y > *x { *up } else { *down };
                                o[i] = *x;
                            }
                        }
                        _ => o.fill(0.0),
                    }
                }
            }
        }

        let [a, b] = self.program.out.map(|r| rows[r]);
        let good = |x: f32| if x.is_finite() { x.clamp(-8.0, 8.0) } else { 0.0 };
        if self.effect {
            for i in 0..n { (l[i], r[i]) = (good(a[i]), good(b[i])) }
            return;
        }
        let mut loudest = 0f32;
        // What has no envelope ends quickly with the key, and what still sounds long after is ended too.
        let ends = !voice.held && (!self.shaped || voice.free > (rate * 12.0) as usize);
        let down = 1.0 / (rate * 0.03);
        for i in 0..n {
            if ends { voice.fade = (voice.fade - down).max(0.0) }
            let (x, y) = (good(a[i]) * voice.fade, good(b[i]) * voice.fade);
            loudest = loudest.max(x.abs()).max(y.abs());
            l[i] += x * 0.32;
            r[i] += y * 0.32;
        }
        voice.quiet = if loudest < 2e-5 { voice.quiet + n } else { 0 };
        if !voice.held { voice.free += n }
        let over = voice.state.iter().all(|s| !matches!(s, State::Envelope(e) if e.active()));
        // A sound may begin late, so silence counts only once the key is up or all envelopes have ended.
        if voice.fade == 0.0 || (voice.quiet > (rate * 0.15) as usize && over && (self.shaped || !voice.held)) { voice.active = false }
    }

    fn stretch(&mut self, l: &mut [f32], r: &mut [f32], from: usize, context: &Context) {
        let slow = pace(0.03, self.rate / PIECE as f32);
        let mut at = 0;
        while at < l.len() {
            let n = (l.len() - at).min(PIECE);
            for (i, k) in self.knobs.iter_mut().enumerate().take(self.patch.knobs.len()) {
                let new = if (k.1 - k.0).abs() < 1e-6 { k.1 } else { k.0 + (k.1 - k.0) * slow };
                for (j, x) in self.rows[KNOBS + i].iter_mut().enumerate() { *x = k.0 + (new - k.0) * j as f32 / PIECE as f32 }
                k.0 = new;
            }
            for v in 0..self.voices.len() {
                if self.voices[v].active { self.piece(v, &mut l[at..at + n], &mut r[at..at + n], from + at, context) }
            }
            at += n;
        }
    }
}

fn release(v: &mut Voice) {
    v.held = false;
    for s in &mut v.state { if let State::Envelope(e) = s { e.release() } }
}

impl Unit for PatchUnit {
    fn event(&mut self, offset: usize, e: Event) {
        // From the lowest to the highest place of a knob, as with plugins.
        if let Event::Param { id, value } = e {
            if let Some(k) = self.patch.knobs.get(id as usize) { self.knobs[id as usize].1 = k.low + (k.high - k.low) * value.clamp(0.0, 1.0) }
            return;
        }
        if !self.effect { self.queue.push(offset, e) }
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32], context: &Context) {
        if self.effect { return self.stretch(l, r, 0, context) }
        l.fill(0.0);
        r.fill(0.0);
        let mut queue = std::mem::replace(&mut self.queue, Queue::empty());
        queue.run(l.len(), |step| match step {
            Ok(e) => self.event_now(e),
            Err(part) => { let from = part.start; self.stretch(&mut l[part.clone()], &mut r[part], from, context) }
        });
        self.queue = queue;
    }
    fn configure(&mut self, spec: &Spec) {
        match spec {
            Spec::Patch(i) => if let Instrument::Patch(p) = &**i { self.turn(p) },
            Spec::Effect(k) => if let EffectKind::Patch(p) = &**k { self.turn(p) },
            _ => {}
        }
    }
}
