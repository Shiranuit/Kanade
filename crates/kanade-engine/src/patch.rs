//! Plays patches: small parts and formulas, worked out in short stretches rather than sample by sample.
//! All notes of a chord go through each step together; `chords.rs` has the parts that gain most from that.

use std::f32::consts::{FRAC_PI_4, TAU};
use std::sync::Arc;

use kanade_core::patch::{KNOBS, MOST_KNOBS, One, PartKind, Pass, Patch, Pipe, Program, Room, Step, Two};
use kanade_core::{EffectKind, Instrument, Result, Wave, extension};

#[path = "chords.rs"]
mod chords;

use crate::bodies::{self, BowBody, LadderBody, MetalBody, PipeBody, StringBody, ToneBody, VowelBody, WoodBody};
use crate::dsp::{self, Env, EnvelopeRates, FAR, Glide, Svf, SvfRates, cubic, exp2, pace};
use crate::extension::Runner;
use crate::instruments::{loudness, wave};
use crate::sample::Sample;
use crate::scope::Scope;
use crate::tables::{Waves, waves};
use crate::packs::{self, Pack};
use crate::unit::{Context, Event, Queue, Spec, Unit};

/// How much of a softer moment within a note is played as less strength, which nodes turn into tone.
const DARKER: f32 = 0.2;
/// Samples worked out at once.
pub(crate) const PIECE: usize = 32;
pub(crate) type Row = [f32; PIECE];

/// So many voices are worked out together.
const CHORD: usize = 8;

/// What a part remembers.
#[derive(Clone)]
enum State {
    Nothing,
    Phase(f32),
    Noise(Hiss),
    Random { phase: f32, now: f32, seed: u32 },
    /// With the times it had last, and what follows from them.
    Envelope(Env, [f32; 4], EnvelopeRates),
    Filter { svf: Svf, rates: SvfRates, at: (f32, f32) },
    Line { data: Vec<f32>, at: usize, low: f32 },
    One(f32),
    Stack([f32; 16]),
    /// Where in the recording it is.
    Recording(f64),
    /// Which recording of the instrument, once it is chosen, and where in it.
    Played { zone: Option<usize>, at: f64, seed: u32 },
    Grains(Box<Cloud>),
    String(Box<StringBody>),
    Bow(Box<BowBody>, u32),
    Pipe(Box<PipeBody>, u32),
    Metal(Box<MetalBody>),
    Wood(Box<WoodBody>),
    Tone(Box<ToneBody>),
    Drift { phase: f32, from: f32, to: f32, seed: u32 },
    Vowel(VowelBody),
    Ladder(LadderBody),
}

/// Noise. A strike is a very short piece of it, and by chance alone one could ring out ten times as strongly as the next.
/// So all notes begin nearly alike, as strikes of one player do, and go over to a noise of their own.
#[derive(Clone)]
struct Hiss {
    own: u32,
    /// What all notes begin with.
    first: u32,
    now: u32,
    /// Samples since the note began. Large in effects, which have no notes.
    age: u32,
}
impl Hiss {
    /// How much of its own a note has at once, in how many seconds it begins to go over, and when it has.
    const OWN: f32 = 0.07;
    const STAY: f32 = 0.015;
    const OVER: f32 = 0.05;
    fn new(first: u32, own: u32) -> Self {
        Self { own, first, now: first, age: u32::MAX }
    }
    #[inline(always)]
    fn fill(&mut self, own: &mut [f32], rate: f32) {
        own.fill_with(|| noise(&mut self.own));
        if self.age as f32 >= Self::OVER * rate { return }
        for x in own.iter_mut() {
            let gone = ((self.age as f32 / rate - Self::STAY) / (Self::OVER - Self::STAY)).clamp(0.0, 1.0);
            let a = Self::OWN + (1.0 - Self::OWN) * gone;
            // Together they are as strong as one alone.
            *x = *x * a + noise(&mut self.now) * (1.0 - a * a).max(0.0).sqrt();
            self.age += 1;
        }
    }
}

/// Pieces of a recording that sound at once.
const CLOUD: usize = 48;
#[derive(Clone)]
struct Cloud {
    grains: [Grain; CLOUD],
    /// Until the next one, as a part of the time between two.
    next: f32,
    seed: u32,
}
#[derive(Clone, Copy, Default)]
struct Grain {
    at: f64,
    speed: f32,
    /// How far it is, from 0 to 1, and how much with each sample. 0 for one that rests.
    done: f32,
    step: f32,
    side: [f32; 2],
}

/// What of a part does not change, worked out for the sample rate.
enum Fixed {
    Nothing,
    Level(f32, f32),
    Sample(Arc<Sample>),
    Waves(Arc<Waves>),
    Pack(Arc<Pack>),
    /// How far each voice of a stack lies from the pitch (-1 to 1), and how loud it is on both sides at full width.
    Stack(Box<[(f32, [f32; 2]); 16]>),
    /// Its place among the runners.
    Runner(usize),
}

struct Voice {
    state: Vec<State>,
    id: u32,
    pitch: u8,
    hz: f32,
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

/// The room around an instrument.
struct Around {
    hall: Box<dyn Unit>,
    amount: f32,
    /// How many samples it has been silent.
    quiet: usize,
}

impl Around {
    fn kind(r: &Room) -> Arc<EffectKind> {
        Arc::new(EffectKind::Reverb { size: r.seconds, damping: r.soft, predelay_ms: 9.0, low_cut_hz: 130.0, width: 1.0 })
    }
    fn new(r: Room, rate: f32) -> Option<Self> {
        let r = r.fit();
        Some(Self { hall: crate::effects::build(&Self::kind(&r), rate)?, amount: r.amount, quiet: usize::MAX / 2 })
    }
    fn add(&mut self, l: &mut [f32], r: &mut [f32], sounding: bool, rate: f32, context: &Context) {
        if sounding { self.quiet = 0 } else if self.quiet > (rate * 0.3) as usize { return }
        for (l, r) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
            let n = l.len();
            let (mut a, mut b) = ([0.0; 256], [0.0; 256]);
            a[..n].copy_from_slice(l);
            b[..n].copy_from_slice(r);
            self.hall.process(&mut a[..n], &mut b[..n], context);
            let mut most = 0f32;
            for i in 0..n {
                most = most.max(a[i].abs()).max(b[i].abs());
                l[i] += a[i] * self.amount;
                r[i] += b[i] * self.amount;
            }
            if !sounding { self.quiet = if most < 1e-5 { self.quiet + n } else { 0 } }
        }
    }
}

pub struct PatchUnit {
    patch: Patch,
    program: Program,
    /// Which parts are heard.
    used: Vec<bool>,
    /// Can the processor work out eight numbers at once?
    wide: bool,
    /// For tests: every voice by itself.
    apart: bool,
    fixed: Vec<Fixed>,
    rows: Vec<Row>,
    /// Which rows hold one and the same number throughout, in every voice that is being worked out.
    still: Vec<bool>,
    /// How fast bends go on, for one piece.
    glide: f32,
    /// Where the knobs stand, and where they are going.
    knobs: [(f32, f32); MOST_KNOBS],
    /// Numbers that are on their way to another one: where they are, and where they go.
    moving: Vec<(usize, f32, f32)>,
    runners: Vec<Runner>,
    voices: Vec<Voice>,
    queue: Queue,
    clock: u64,
    rate: f32,
    effect: bool,
    shaped: bool,
    /// See `Unit::memory`.
    memory: Option<usize>,
    /// Whether anything looks at the beat, the tempo and the time.
    clocks: [bool; 3],
    room: Option<Around>,
    pub scope: Arc<Scope>,
    /// What could not be found.
    pub problems: Vec<String>,
}

/// Where a wave is at each sample, from 0 to 1, going on by `steps`.
#[inline(always)]
fn places(at: &mut f32, steps: &Row, n: usize) -> Row {
    #[cold]
    #[inline(never)]
    fn around(p: f32) -> f32 {
        p - p.floor()
    }
    let mut out = [0.0; PIECE];
    for (o, step) in out[..n].iter_mut().zip(steps) {
        *o = *at;
        let p = *at + step;
        // It seldom comes round, and the processor learns to go ahead without waiting for this.
        *at = if (0.0..1.0).contains(&p) { p } else { around(p) };
    }
    out
}

#[inline(always)]
/// Where the waves of a stack begin.
fn scattered<const N: usize>(seed: u32) -> [f32; N] {
    std::array::from_fn(|k| (seed.wrapping_mul(2_654_435_761).wrapping_add((k as u32).wrapping_mul(1_640_531_527)) >> 8) as f32 / (1 << 24) as f32)
}

pub(crate) fn noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *seed as i32 as f32 / i32::MAX as f32
}

/// A delay whose settings stand still, and that is longer than a piece.
#[derive(Clone, Copy)]
struct Echo {
    back: f32,
    feedback: f32,
    bright: f32,
}
impl Echo {
    #[inline(always)]
    fn new(still: [bool; extension::INPUTS], [seconds, feedback, dark]: [f32; 3], len: usize, rate: f32) -> Option<Self> {
        if !(still[1] && still[2] && still[3]) { return None }
        let dark = dark.clamp(0.0, 0.99);
        // Darkening delays a little by itself. Without this, high strings would be flat.
        let own = if feedback == 0.0 { 0.0 } else { dark / (1.0 - dark) };
        let back = (seconds * rate - own).max(3.0).min((len - 4) as f32);
        (back as usize > PIECE).then_some(Self { back, feedback: feedback.clamp(-0.9999, 0.9999), bright: 1.0 - dark })
    }
}

/// What a node gives that has come to rest: its input stands still, and nothing moves in it any more.
#[inline(always)]
fn rested(state: &State, input: f32) -> Option<f32> {
    match state {
        State::Filter { svf, .. } if input == 0.0 && svf.s == [0.0; 2] => Some(0.0),
        _ => None,
    }
}

/// What one node gives for one voice. True when that is one and the same number throughout.
#[inline(always)]
fn alone(state: &mut State, kind: &PartKind, fixed: &Fixed, input: [&Row; extension::INPUTS], still: [bool; extension::INPUTS], after: &mut [Row], n: usize, rate: f32) -> bool {
    let [a, b, c, d, e, f, ..] = input;
    if let State::Stack(_) | State::Recording(_) | State::Played { .. } | State::Grains(_) = &state {
        let [both, left, right, ..] = after else { return false };
        (*left, *right) = ([0.0; PIECE], [0.0; PIECE]);
        match (state, kind, fixed) {
            (State::Stack(at), PartKind::Stack { shape, .. }, Fixed::Stack(places)) => {
                let (spread, wide) = (b[0].clamp(0.0, 1200.0), c[0].clamp(0.0, 1.0));
                let (mut apart, mut gl, mut gr) = ([0.0f32; 16], [0.0f32; 16], [0.0f32; 16]);
                for (k, (off, side)) in places.iter().enumerate() {
                    apart[k] = exp2(spread * off / 1200.0) / rate;
                    let middle = ((side[0] * side[0] + side[1] * side[1]) * 0.5).sqrt();
                    (gl[k], gr[k]) = (middle + (side[0] - middle) * wide, middle + (side[1] - middle) * wide);
                }
                // All waves of the stack at once: those that are not there are silent.
                macro_rules! all { ($shape:expr) => { for i in 0..n {
                    let mut y = [0.0f32; 16];
                    for k in 0..16 {
                        let step = a[i] * apart[k];
                        y[k] = wave($shape, at[k], step.abs().max(1e-7));
                        let on = at[k] + step;
                        at[k] = on - on.floor();
                    }
                    let (mut l, mut r) = ([0.0f32; 8], [0.0f32; 8]);
                    for k in 0..16 { l[k % 8] += y[k] * gl[k]; r[k % 8] += y[k] * gr[k] }
                    (left[i], right[i]) = (l.iter().sum(), r.iter().sum());
                } } }
                match shape {
                    Wave::Sine => all!(Wave::Sine),
                    Wave::Triangle => all!(Wave::Triangle),
                    Wave::Saw => all!(Wave::Saw),
                    Wave::Square => all!(Wave::Square),
                }
            }
            (State::Recording(at), PartKind::Recording { again, .. }, Fixed::Sample(s)) => {
                let len = s.len();
                for i in 0..n {
                    if *at >= len as f64 { if *again && len > 64 { *at %= len as f64 } else { break } }
                    [left[i], right[i]] = read(s, *at);
                    *at = (*at + a[i].clamp(0.0, 32.0) as f64).max(0.0);
                }
            }
            (State::Played { zone, at, seed }, _, Fixed::Pack(p)) => {
                // The note keeps the recording it began with, however far it slides.
                let i = *zone.get_or_insert_with(|| p.zone(69.0 + 12.0 * (a[0].max(1.0) / 440.0).log2(), b[0], (noise(seed) + 1.0) * 0.5));
                if let Some(z) = p.zones.get(i) {
                    let len = z.sample.len() as f64;
                    for i in 0..n {
                        if let Some((from, to)) = z.round { if *at >= to { *at = from + (*at - to) % (to - from) } } else if *at >= len { break }
                        let [l, r] = read(&z.sample, *at);
                        (left[i], right[i]) = (l * z.gain, r * z.gain);
                        *at += (a[i] / z.hz).clamp(0.0, 32.0) as f64;
                    }
                }
            }
            (State::Grains(cloud), _, Fixed::Sample(s)) => {
                let len = s.len() as f64;
                let (size, many) = (c[0].clamp(0.003, 4.0) * rate, d[0].clamp(0.0, 400.0));
                // So many of them would otherwise only be louder.
                let loud = 1.0 / (size / rate * many * 0.375).max(1.0).sqrt();
                let mut at = 0;
                while at < n {
                    if cloud.next <= 0.0 {
                        let mut r = || noise(&mut cloud.seed);
                        let (off, side, late) = (r(), r() * f[0].clamp(0.0, 1.0), r());
                        cloud.next += (1.0 + late * 0.45 * e[0].clamp(0.0, 1.0)).max(0.1);
                        if let Some(g) = cloud.grains.iter_mut().find(|g| g.step == 0.0) {
                            let speed = b[at].clamp(0.0, 32.0);
                            let from = (a[at].clamp(0.0, 1.0) as f64 + off as f64 * e[0].clamp(0.0, 1.0) as f64 * 0.25).clamp(0.0, 1.0) * (len - (size * speed) as f64).max(0.0);
                            let angle = (side + 1.0) * FRAC_PI_4;
                            *g = Grain { at: from, speed, done: 0.0, step: 1.0 / size, side: [angle.cos() * loud * 1.41, angle.sin() * loud * 1.41] };
                        }
                    }
                    let pace = many / rate;
                    let stretch = if pace > 0.0 { ((cloud.next / pace).ceil().max(1.0) as usize).min(n - at) } else { n - at };
                    for g in cloud.grains.iter_mut().filter(|g| g.step > 0.0) {
                        for i in at..at + stretch {
                            if g.done >= 1.0 || g.at >= len { g.step = 0.0; break }
                            let shape = 0.5 - 0.5 * (g.done * TAU).cos();
                            let [x, y] = read(s, g.at);
                            left[i] += x * shape * g.side[0];
                            right[i] += y * shape * g.side[1];
                            g.at += g.speed as f64;
                            g.done += g.step;
                        }
                    }
                    cloud.next -= pace * stretch as f32;
                    at += stretch;
                }
            }
            _ => {}
        }
        for i in 0..PIECE { both[i] = (left[i] + right[i]) * 0.5 }
        return false;
    }
    let o = &mut after[0][..n];
    match (state, kind, fixed) {
        (State::Phase(at), _, Fixed::Waves(w)) => {
            let steps = a.map(|x| x / rate);
            let place = places(at, &steps, n);
            let mut last = (f32::NAN, 0);
            for i in 0..n {
                if steps[i] != last.0 { last = (steps[i], Waves::level(steps[i].abs())) }
                o[i] = w.at(b[i], place[i], last.1);
            }
        }
        (State::String(s), ..) => s.run([a, b, c, d, e, f], o, rate),
        (State::Bow(s, seed), ..) => s.run([a, b, c, d], o, rate, seed),
        (State::Pipe(s, seed), PartKind::Pipe { shape, .. }, _) => s.run(*shape == Pipe::Closed, [a, b, c, d], o, rate, seed),
        (State::Metal(s), PartKind::Metal { shape, .. }, _) => s.run(*shape, [a, b, c, d], o, rate),
        (State::Wood(s), ..) => s.run([a, b], o, rate),
        (State::Tone(s), ..) => s.run([a, b, c, d, e, f], o, rate),
        (State::Drift { phase, from, to, seed }, ..) => for i in 0..n {
            if *phase >= 1.0 { *phase -= phase.floor(); *from = *to; *to = noise(seed) }
            let t = *phase * *phase * (3.0 - 2.0 * *phase);
            o[i] = *from + (*to - *from) * t;
            *phase += (a[i] / rate).clamp(0.0, 1.0);
        },
        (State::Vowel(s), ..) => s.run([a, b, c], o, rate),
        (State::Ladder(s), ..) => s.run([a, b, c, d], o, rate),
        (State::Phase(at), PartKind::Wave { shape, .. }, _) => {
            let steps = a.map(|x| x / rate);
            let place = places(at, &steps, n);
            macro_rules! each { ($shape:expr) => { for i in 0..n {
                let x = place[i] + b[i];
                o[i] = wave($shape, x - x.floor(), steps[i].abs().max(1e-7));
            } } }
            match shape {
                Wave::Sine => each!(Wave::Sine),
                Wave::Triangle => each!(Wave::Triangle),
                Wave::Saw => each!(Wave::Saw),
                Wave::Square => each!(Wave::Square),
            }
        }
        (State::Noise(hiss), ..) => hiss.fill(o, rate),
        (State::Random { phase, now, seed }, ..) => for i in 0..n {
            if *phase >= 1.0 { *phase -= phase.floor(); *now = noise(seed) }
            o[i] = *now;
            *phase += (a[i] / rate).clamp(0.0, 1.0);
        },
        (State::Envelope(e, set, rates), ..) => {
            let now = [a[0], b[0], c[0], d[0]];
            if *set != now {
                let ok = |x: f32, or: f32| if x.is_finite() { x.clamp(0.0, 60.0) } else { or };
                *set = now;
                *rates = EnvelopeRates::new(&kanade_core::Envelope { attack: ok(now[0], 0.002), decay: ok(now[1], 0.1), sustain: ok(now[2], 1.0), release: ok(now[3], 0.15) }, rate);
            }
            if let Some(x) = e.rested(rates) {
                o.fill(x);
                return true;
            }
            o.fill_with(|| e.next(rates))
        }
        (State::Filter { svf, rates, at }, PartKind::Filter { shape, .. }, _) => for i in 0..n {
            if i % 8 == 0 && *at != (b[i], c[i]) {
                *at = (b[i], c[i]);
                *rates = SvfRates::new(b[i], c[i], rate);
            }
            let [low, band, high] = svf.all(rates, a[i]);
            o[i] = match shape { Pass::Low => low, Pass::Band => band, Pass::High => high };
        },
        // An echo that is always equally late: all of the piece can be read before any of it is written.
        (State::Line { data, at, low }, ..) if let Some(e) = Echo::new(still, [b[0], c[0], d[0]], data.len(), rate) => {
            bodies::read_row(data, *at, &[e.back; PIECE][..n], &mut o[..n]);
            if e.feedback == 0.0 { bodies::write_row(data, at, &a[..n]) } else {
                let mut new = [0.0; PIECE];
                for i in 0..n {
                    *low += (o[i] - *low) * e.bright;
                    new[i] = a[i] + *low * e.feedback;
                }
                bodies::write_row(data, at, &new[..n]);
            }
        }
        (State::Line { data, at, low }, ..) => {
            let mut back = [0.0; PIECE];
            for i in 0..n {
                let dark = d[i].clamp(0.0, 0.99);
                // Darkening delays a little by itself. Without this, high strings would be flat.
                let own = if c[i] == 0.0 { 0.0 } else { dark / (1.0 - dark) };
                back[i] = (b[i] * rate - own).max(3.0).min((data.len() - 4) as f32);
            }
            let mut done = 0;
            while done < n {
                let m = bodies::ahead(&back[done..n]);
                let mut new = [0.0; PIECE];
                bodies::read_row(data, *at, &back[done..done + m], &mut o[done..done + m]);
                for i in 0..m {
                    let k = done + i;
                    *low += (o[k] - *low) * (1.0 - d[k].clamp(0.0, 0.99));
                    new[i] = a[k] + *low * c[k].clamp(-0.9999, 0.9999);
                }
                bodies::write_row(data, at, &new[..m]);
                done += m;
            }
        }
        (State::One(x), PartKind::Slow { .. }, _) => {
            if !x.is_finite() { *x = a[0] }
            if still[0] && *x == a[0] {
                o.fill(*x);
                return true;
            }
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
    false
}

impl PatchUnit {
    /// `sample` brings recordings, at the same rate.
    pub fn new(patch: &Patch, rate: f32, effect: bool, scope: Arc<Scope>, mut sample: impl FnMut(&std::path::Path) -> Result<Arc<Sample>>) -> Result<Self> {
        let program = patch.program(effect)?;
        let (mut problems, mut runners) = (vec![], vec![]);
        let many = if effect { 1 } else { patch.voices.clamp(1, 32) as usize };
        let fixed = patch.parts.iter().map(|p| {
            let made = match &p.kind {
                PartKind::Level { attack, release, .. } => Ok(Fixed::Level(pace(*attack, rate), pace(*release, rate))),
                PartKind::Recording { file, .. } | PartKind::Grains { file, .. } => if file.as_os_str().is_empty() { kanade_core::fail(format!("{}: choose a recording for \"{}\"", patch.name, p.name)) } else { sample(file).map(Fixed::Sample) },
                PartKind::Table { table, file, .. } => waves(table, file.as_ref()).map(Fixed::Waves),
                PartKind::Played { set, .. } => packs::load(set, rate as u32, 3).map(Fixed::Pack),
                PartKind::Stack { voices, .. } => Ok(Fixed::Stack(Box::new(spread(*voices as usize)))),
                PartKind::Extension { extension: name, .. } => match extension::find_node(name) {
                    Some(e) => Runner::new(&e, rate, 32).map(|r| { runners.push(r); Fixed::Runner(runners.len() - 1) }),
                    None => kanade_core::fail(format!("{} needs the extension \"{name}\", which is not installed", patch.name)),
                },
                _ => Ok(Fixed::Nothing),
            };
            made.unwrap_or_else(|e| { problems.push(e.0); Fixed::Nothing })
        }).collect();
        let state = |voice: usize| patch.parts.iter().enumerate().map(|(i, p)| {
            let seed = 0x1234_5678u32.wrapping_add((voice * 977 + i * 7919) as u32);
            match &p.kind {
                PartKind::Wave { .. } | PartKind::Table { .. } => State::Phase(0.0),
                PartKind::Noise => State::Noise(Hiss::new(0x1234_5678u32.wrapping_add(i as u32 * 7919), seed ^ 0x5bd1_e995)),
                PartKind::Random { .. } => State::Random { phase: 1.0, now: 0.0, seed },
                PartKind::Envelope(_) => State::Envelope(Env::default(), [f32::NAN; 4], EnvelopeRates::default()),
                PartKind::Filter { .. } => State::Filter { svf: Svf::default(), rates: SvfRates::default(), at: (f32::NAN, 0.0) },
                PartKind::Delay { longest, .. } => State::Line { data: vec![0.0; (longest * rate) as usize + 8], at: 0, low: 0.0 },
                PartKind::Slow { .. } => State::One(f32::NAN),
                PartKind::Level { .. } => State::One(0.0),
                PartKind::Value { .. } | PartKind::Extension { .. } => State::Nothing,
                PartKind::Stack { .. } => State::Stack(scattered(seed)),
                PartKind::Recording { .. } => State::Recording(0.0),
                PartKind::Played { .. } => State::Played { zone: None, at: 0.0, seed },
                PartKind::Grains { .. } => State::Grains(Box::new(Cloud { grains: [Grain::default(); CLOUD], next: 0.0, seed })),
                PartKind::String { .. } => State::String(Box::new(StringBody::new(rate))),
                PartKind::Bow { .. } => State::Bow(Box::new(BowBody::new(rate)), seed),
                PartKind::Pipe { .. } => State::Pipe(Box::new(PipeBody::new(rate)), seed),
                PartKind::Metal { .. } => State::Metal(Box::new(MetalBody::new())),
                PartKind::Body { shape, .. } => State::Wood(Box::new(WoodBody::new(*shape))),
                PartKind::Tone { .. } => State::Tone(Box::default()),
                PartKind::Drift { .. } => State::Drift { phase: 1.0, from: 0.0, to: 0.0, seed },
                PartKind::Vowel { .. } => State::Vowel(VowelBody::default()),
                PartKind::Ladder { .. } => State::Ladder(LadderBody::new()),
            }
        }).collect::<Vec<_>>();
        let voices = (0..many).map(|i| Voice { state: state(i), id: 0, pitch: 60, hz: 261.625_58, velocity: 0.0, bend: Glide::default(), held: effect, active: effect, age: 0, free: 0, quiet: 0, time: 0.0, fade: 1.0 }).collect();
        // One set for each voice of a chord. What all of them share stands in each.
        let mut rows = vec![[0.0; PIECE]; program.registers * many.min(CHORD)];
        for rows in rows.chunks_exact_mut(program.registers) { for (r, x) in &program.fixed { rows[*r] = [*x; PIECE] } }
        let mut still = vec![false; program.registers];
        for (r, _) in &program.fixed { still[*r] = true }
        let mut used = vec![false; patch.parts.len()];
        for i in program.used() { used[i] = true }
        #[cfg(target_arch = "x86_64")]
        let wide = is_x86_feature_detected!("avx2");
        #[cfg(not(target_arch = "x86_64"))]
        let wide = false;
        // Waves and chance go on by themselves, and so does what looks at the time.
        let quiet = patch.parts.iter().all(|p| matches!(p.kind, PartKind::Filter { .. } | PartKind::Delay { .. } | PartKind::Slow { .. } | PartKind::Level { .. } | PartKind::Value { .. } | PartKind::Body { .. } | PartKind::Vowel { .. } | PartKind::Tone { .. }));
        let read = |r: usize| program.out.contains(&r) || program.parts.contains(&r) || program.steps.iter().any(|s| match s { Step::One(_, a, _) => *a == r, Step::Two(_, a, b, _) => *a == r || *b == r, Step::Part(_, i, _) => i.contains(&r) });
        let clocks = [read(7), read(8), read(9)];
        let timed = clocks[0] || clocks[2];
        let longest = patch.parts.iter().map(|p| if let PartKind::Delay { longest, .. } = p.kind { longest } else { 0.0 }).sum::<f32>();
        let memory = (effect && quiet && !timed).then_some(((longest + 0.5) * rate) as usize);
        let mut knobs = [(0.0, 0.0); MOST_KNOBS];
        for (k, n) in knobs.iter_mut().zip(&patch.knobs) { *k = (n.value, n.value) }
        Ok(Self { room: patch.room.filter(|_| !effect).and_then(|r| Around::new(r, rate)), shaped: patch.has_envelope(), memory, clocks, patch: patch.clone(), moving: Vec::with_capacity(program.fixed.len()), program, used, wide, apart: false, fixed, rows, still, glide: Glide::pace(rate, PIECE), knobs, runners, voices, queue: Queue::default(), clock: 0, rate, effect, scope, problems })
    }

    /// Goes on where another one is, so that notes sound through a change. What the other one had is left with it.
    fn adopt(&mut self, old: &mut Self) {
        if old.rate != self.rate || old.effect != self.effect { return }
        std::mem::swap(&mut self.queue, &mut old.queue);
        self.clock = old.clock;
        if let (Some(a), Some(b), Some(r)) = (&mut self.room, &mut old.room, self.patch.room) {
            std::mem::swap(&mut a.hall, &mut b.hall);
            a.quiet = b.quiet;
            a.hall.configure(&mut Spec::Effect(Around::kind(&r.fit())));
        }
        for (i, k) in self.patch.knobs.iter().enumerate() {
            if let Some(j) = old.patch.knobs.iter().position(|o| o.name == k.name) { self.knobs[i].0 = old.knobs[j].0 }
        }
        // The same calculation with other numbers: they glide. Any other one begins at once.
        if self.program.steps == old.program.steps && self.program.registers == old.program.registers {
            for &(r, x) in &self.program.fixed {
                let from = old.rows[r][PIECE - 1];
                if from != x {
                    for rows in self.rows.chunks_exact_mut(self.program.registers) { rows[r] = [from; PIECE] }
                    self.moving.push((r, from, x));
                }
            }
        }
        for (i, p) in self.patch.parts.iter().enumerate() {
            let Some(j) = old.patch.parts.iter().position(|o| o.name == p.name && std::mem::discriminant(&o.kind) == std::mem::discriminant(&p.kind)) else {
                // An envelope that comes to a sounding note begins there.
                for (v, o) in self.voices.iter_mut().zip(&old.voices) { if let (State::Envelope(e, ..), true) = (&mut v.state[i], o.active && o.held) { e.start() } }
                continue;
            };
            if let (Fixed::Runner(a), Fixed::Runner(b)) = (&self.fixed[i], &old.fixed[j])
                && self.runners[*a].same(&old.runners[*b]) { std::mem::swap(&mut self.runners[*a], &mut old.runners[*b]) }
            for (v, o) in self.voices.iter_mut().zip(&mut old.voices) {
                let (a, b) = (&mut v.state[i], &mut o.state[j]);
                let fits = match (&*a, &*b) { (State::Line { data: x, .. }, State::Line { data: y, .. }) => x.len() == y.len(), _ => true };
                if fits { std::mem::swap(a, b) }
                // A filter works out its new cut by itself, whatever stood there.
                if let State::Filter { at, .. } = a { at.0 = f32::NAN }
            }
        }
        for (v, o) in self.voices.iter_mut().zip(&old.voices) {
            (v.id, v.pitch, v.hz, v.velocity, v.bend, v.held, v.active, v.age, v.free, v.quiet, v.time, v.fade) = (o.id, o.pitch, o.hz, o.velocity, o.bend, o.held, o.active, o.age, o.free, o.quiet, o.time, o.fade);
        }
    }

    fn turn(&mut self, new: &Patch) {
        for (k, n) in self.knobs.iter_mut().zip(&new.knobs) { k.1 = n.value }
    }

    fn event_now(&mut self, e: Event) {
        match e {
            Event::On { pitch, velocity, id, .. } => {
                self.clock += 1;
                let Some(i) = self.voices.iter().position(|v| !v.active).or_else(|| (0..self.voices.len()).min_by_key(|i| (self.voices[*i].held, self.voices[*i].age))) else { return };
                for r in &mut self.runners { r.start(i) }
                let v = &mut self.voices[i];
                // Chance belongs to the note, so that it sounds the same whatever was played before it.
                // Keys pressed by hand all have the same numbers, and go on with what chance has come to.
                if id < crate::plan::BY_HAND {
                    let of = (id ^ (id >> 15)).wrapping_mul(0x2c1b_3c6d);
                    for (i, s) in v.state.iter_mut().enumerate() {
                        let own = (of ^ (of >> 12)).wrapping_add(i as u32 * 7919);
                        match s {
                            State::Noise(Hiss { own: seed, .. }) | State::Bow(_, seed) | State::Pipe(_, seed) | State::Random { seed, .. } | State::Drift { seed, .. } => *seed = own,
                            State::Grains(c) => c.seed = own,
                            State::Played { seed, .. } => *seed = own,
                            State::Stack(x) => *x = scattered(own),
                            _ => {}
                        }
                    }
                }
                for (s, p) in v.state.iter_mut().zip(&self.patch.parts) {
                    match s {
                        State::Phase(p) => *p = 0.0,
                        State::Random { phase, .. } => *phase = 1.0,
                        State::Envelope(e, ..) => { *e = Env::default(); e.start() }
                        State::Filter { svf, at, .. } => (*svf, at.0) = (Svf::default(), f32::NAN),
                        State::Line { data, low, .. } => { data.fill(0.0); *low = 0.0 }
                        State::One(x) => *x = f32::NAN,
                        State::Recording(at) => *at = if let PartKind::Recording { begin, .. } = p.kind { (begin * self.rate) as f64 } else { 0.0 },
                        State::Played { zone, at, .. } => (*zone, *at) = (None, 0.0),
                        State::Grains(c) => { c.grains = [Grain::default(); CLOUD]; c.next = 0.0 }
                        State::String(b) => b.start(),
                        State::Bow(b, _) => b.start(),
                        State::Pipe(b, _) => b.start(),
                        State::Metal(b) => b.start(),
                        State::Wood(b) => b.start(),
                        State::Tone(b) => **b = ToneBody::default(),
                        // Each note wanders from another place.
                        State::Drift { phase, from, to, seed } => (*phase, *from, *to) = ((noise(seed) + 1.0) * 0.5, noise(seed), noise(seed)),
                        State::Vowel(b) => b.start(),
                        State::Ladder(b) => b.start(),
                        // Waves of a stack begin anywhere, so no two notes begin alike.
                        State::Nothing | State::Stack(_) => {}
                        State::Noise(h) => (h.now, h.age) = (h.first, 0),
                    }
                }
                (v.id, v.pitch, v.velocity, v.age) = (id, pitch, loudness(velocity), self.clock);
                v.hz = 440.0 * 2f32.powf((pitch as f32 - 69.0) / 12.0);
                v.bend = Glide::default();
                (v.held, v.active, v.free, v.quiet, v.time, v.fade) = (true, true, 0, 0, 0.0, 1.0);
            }
            Event::Off { id, .. } => self.voices.iter_mut().filter(|v| v.id == id).for_each(release),
            Event::AllOff => self.voices.iter_mut().for_each(release),
            Event::Bend { id, by, gain } => self.voices.iter_mut().filter(|v| v.id == id && v.active).for_each(|v| v.bend.to(by, gain)),
            Event::Param { .. } => {}
        }
    }

    /// Works out some voices for up to a piece: each step for all of them, then the next one. That is quicker than one voice
    /// after the other, as many nodes can be worked out for eight at once. The effects' only voice hears `l` and `r`.
    #[inline(always)]
    fn piece(&mut self, who: &[usize], l: &mut [f32], r: &mut [f32], from: usize, context: &Context) {
        let (n, rate, size) = (l.len(), self.rate, self.program.registers);
        let mut left = self.voices.iter_mut().enumerate().filter(|(v, _)| who.contains(v)).map(|v| v.1);
        let mut chord: [Option<&mut Voice>; CHORD] = std::array::from_fn(|_| left.next());
        let mut before = [1.0f32; CHORD];
        // What each voice is told stands still, unless one of them moves.
        for (r, still) in self.still[..7].iter_mut().enumerate() { *still = !self.effect && r < 4 }
        (self.still[7], self.still[8], self.still[9]) = (false, true, false);
        for ((voice, soft), rows) in chord.iter_mut().flatten().zip(&mut before).zip(self.rows.chunks_exact_mut(size)) {
            *soft = voice.bend.gain;
            let soft = *soft;
            if self.effect {
                rows[4][..n].copy_from_slice(l);
                rows[5][..n].copy_from_slice(r);
                for i in 0..n { rows[6][i] = (l[i] + r[i]) * 0.5 }
            } else {
                let hz = voice.hz;
                let old = voice.bend.ratio;
                let step = (voice.bend.step(self.glide) - old) / n as f32;
                if step == 0.0 { rows[0] = [hz * old; PIECE] } else {
                    for i in 0..n { rows[0][i] = hz * (old + step * (i + 1) as f32) }
                    self.still[0] = false;
                }
                rows[1] = [voice.pitch as f32 + voice.bend.semitones(); PIECE];
                // A softer moment is not only quieter but also darker, as when it is played more softly. Only a small part goes
                // this way: how much louder strength makes a sound, if at all, is up to its nodes.
                let (from, to) = if soft == 1.0 && voice.bend.gain == 1.0 { (1.0, 1.0) } else { (soft.powf(DARKER), voice.bend.gain.powf(DARKER)) };
                if from == to { rows[2] = [voice.velocity * from; PIECE] } else {
                    for i in 0..n { rows[2][i] = voice.velocity * (from + (to - from) * (i + 1) as f32 / n as f32) }
                    self.still[2] = false;
                }
                rows[3] = [if voice.held { 1.0 } else { 0.0 }; PIECE];
            }
            if self.clocks[0] {
                let step = context.bpm / 60.0 / rate as f64;
                for i in 0..n { rows[7][i] = if context.playing { context.beat + (from + i) as f64 * step } else { context.beat } as f32 }
            }
            if self.clocks[1] { rows[8] = [context.bpm as f32; PIECE] }
            if self.clocks[2] { for i in 0..n { rows[9][i] = voice.time + i as f32 / rate } }
            voice.time += n as f32 / rate;
        }

        // What nobody hears is only worked out while somebody looks.
        let heard = if self.scope.wanted() { self.program.steps.len() } else { self.program.heard };
        // Each step writes behind everything it reads. Plain ones always go through the whole row, which is quicker than counting.
        for s in &self.program.steps[..heard] {
            match *s {
                Step::One(f, a, o) => {
                    let still = self.still[a];
                    self.still[o] = still;
                    macro_rules! each { ($f:expr) => { each!($f, $f, |_: f32| true) }; ($f:expr, $far:expr, $near:expr) => { for rows in self.rows.chunks_exact_mut(size).take(who.len()) {
                        let (before, after) = rows.split_at_mut(o);
                        let (a, o) = (&before[a], &mut after[0]);
                        if still { *o = [if $near(a[0]) { $f(a[0]) } else { $far(a[0]) }; PIECE] }
                        else if a.iter().all(|x| $near(*x)) { for i in 0..PIECE { o[i] = $f(a[i]) } } else { for i in 0..PIECE { o[i] = $far(a[i]) } }
                    } } }
                    match f {
                        One::Minus => each!(|x: f32| -x),
                        One::Sin => each!(dsp::sin, f32::sin, |x: f32| x.abs() < FAR),
                        One::Cos => each!(dsp::cos, f32::cos, |x: f32| x.abs() < FAR),
                        One::Tanh => each!(dsp::tanh),
                        One::Abs => each!(f32::abs),
                        One::Sqrt => each!(|x: f32| x.max(0.0).sqrt()),
                        One::Floor => each!(f32::floor),
                        One::Fract => each!(|x: f32| x - x.floor()),
                        One::Db => each!(|x: f32| exp2(x * 0.166_096_4)),
                        One::Up => each!(exp2),
                        One::Note => each!(|x: f32| 440.0 * exp2((x - 69.0) / 12.0)),
                    }
                }
                Step::Two(f, a, b, o) => {
                    let still = self.still[a] && self.still[b];
                    self.still[o] = still;
                    macro_rules! each { ($f:expr) => { for rows in self.rows.chunks_exact_mut(size).take(who.len()) {
                        let (before, after) = rows.split_at_mut(o);
                        let (a, b, o) = (&before[a], &before[b], &mut after[0]);
                        if still { *o = [$f(a[0], b[0]); PIECE] } else { for i in 0..PIECE { o[i] = $f(a[i], b[i]) } }
                    } } }
                    match f {
                        Two::Add => each!(|x, y| x + y),
                        Two::Sub => each!(|x, y| x - y),
                        Two::Mul => each!(|x, y| x * y),
                        Two::Div => each!(|x, y: f32| if y.abs() < 1e-9 { 0.0 } else { x / y }),
                        Two::Pow => for rows in self.rows.chunks_exact_mut(size).take(who.len()) {
                            let (before, after) = rows.split_at_mut(o);
                            let (a, b, o) = (&before[a], &before[b], &mut after[0]);
                            if still {
                                let (x, y) = (a[0], b[0]);
                                *o = [if y == 2.0 { x * x } else if (0.0..1e7).contains(&x) && y > 0.0 && y <= 4.0 { dsp::pow(x, y) } else { let z = x.powf(y); if z.is_finite() { z } else { 0.0 } }; PIECE];
                            } else if b.iter().all(|y| *y == 2.0) { for i in 0..PIECE { o[i] = a[i] * a[i] } }
                            else if a.iter().zip(b).all(|(x, y)| (0.0..1e7).contains(x) && *y > 0.0 && *y <= 4.0) { for i in 0..PIECE { o[i] = dsp::pow(a[i], b[i]) } }
                            else { for i in 0..PIECE { let z = a[i].powf(b[i]); o[i] = if z.is_finite() { z } else { 0.0 } } }
                        }
                        Two::Min => each!(f32::min),
                        Two::Max => each!(f32::max),
                        Two::Less => each!(|x, y| if x < y { 1.0 } else { 0.0 }),
                        Two::More => each!(|x, y| if x > y { 1.0 } else { 0.0 }),
                    }
                }
                Step::Part(p, input, o) => {
                    let kind = &self.patch.parts[p].kind;
                    self.still[o] = false;
                    if kind.stereo() { (self.still[o + 1], self.still[o + 2]) = (false, false) }
                    if let Fixed::Runner(k) = self.fixed[p] {
                        for (v, rows) in who.iter().zip(self.rows.chunks_exact_mut(size)) {
                            let (before, after) = rows.split_at_mut(o);
                            let mut out = [[0.0; PIECE]; 3];
                            self.runners[k].run(*v, &std::array::from_fn(|i| &before[input[i]]), &mut out, n);
                            after[0] = out[0];
                            if kind.stereo() { (after[1], after[2]) = (out[1], out[2]) }
                        }
                        continue;
                    }
                    let mut states = chord.each_mut().map(|v| v.as_mut().map(|v| &mut v.state[p]));
                    let still = input.map(|r| self.still[r]);
                    if still[0] && states.iter().flatten().zip(self.rows.chunks_exact(size)).all(|(s, rows)| rested(s, rows[input[0]][0]).is_some()) {
                        for (s, rows) in states.iter().flatten().zip(self.rows.chunks_exact_mut(size)) { rows[o] = [rested(s, rows[input[0]][0]).unwrap_or(0.0); PIECE] }
                        self.still[o] = true;
                        continue;
                    }
                    let mut all = true;
                    if who.len() > 1 && !self.apart && chords::run(kind, &mut states, &mut chords::Rows { all: &mut self.rows, size, input, still, out: o }, n, rate) { continue }
                    for (state, rows) in states.into_iter().flatten().zip(self.rows.chunks_exact_mut(size)) {
                        let (before, after) = rows.split_at_mut(o);
                        all &= alone(state, kind, &self.fixed[p], input.map(|r| &before[r]), still, after, n, rate);
                    }
                    self.still[o] = all;
                }
            }
        }

        for ((voice, soft), rows) in chord.iter_mut().flatten().zip(before).zip(self.rows.chunks_exact(size)) {
            let [a, b] = self.program.out.map(|r| &rows[r]);
            if self.scope.wanted() && (self.effect || voice.age == self.clock) {
                for (i, r) in self.program.parts.iter().enumerate() { self.scope.write(i, &rows[*r][..n], None) }
                self.scope.write(self.program.parts.len(), &a[..n], Some(&b[..n]));
                self.scope.step(n);
            }
            let good = |x: f32| if x.is_finite() { x.clamp(-8.0, 8.0) } else { 0.0 };
            if self.effect {
                for i in 0..n { (l[i], r[i]) = (good(a[i]), good(b[i])) }
                continue;
            }
            // What has no envelope ends quickly with the key, and what still sounds long after is ended too.
            let (from, to) = if soft == 1.0 && voice.bend.gain == 1.0 { (1.0, 1.0) } else { (soft.powf(1.0 - DARKER / 2.0), voice.bend.gain.powf(1.0 - DARKER / 2.0)) };
            let ends = !voice.held && (!self.shaped || voice.free > (rate * 12.0) as usize);
            let mut fade = [voice.fade; PIECE];
            if ends {
                let down = 1.0 / (rate * 0.03);
                for f in &mut fade[..n] { voice.fade = (voice.fade - down).max(0.0); *f = voice.fade }
            }
            let (mut x, mut y) = ([0.0; PIECE], [0.0; PIECE]);
            for i in 0..PIECE {
                let g = fade[i] * (from + (to - from) * (i + 1) as f32 / n as f32);
                (x[i], y[i]) = (good(a[i]) * g, good(b[i]) * g);
            }
            for (l, x) in l.iter_mut().zip(&x) { *l += x * 0.32 }
            for (r, y) in r.iter_mut().zip(&y) { *r += y * 0.32 }
            let mut most = [0f32; 8];
            for row in [&x[..n], &y[..n]] { for part in row.chunks(8) { for (m, v) in most.iter_mut().zip(part) { *m = if v.abs() > *m { v.abs() } else { *m } } } }
            let loudest = most.into_iter().fold(0.0, f32::max);
            voice.quiet = if loudest < 2e-5 { voice.quiet + n } else { 0 };
            if !voice.held { voice.free += n }
            let over = voice.state.iter().zip(&self.used).all(|(s, used)| !matches!(s, State::Envelope(e, ..) if *used && e.active()));
            // A sound may begin late, so silence counts only once the key is up or all envelopes have ended.
            if voice.fade == 0.0 || (voice.quiet > (rate * 0.15) as usize && over && (self.shaped || !voice.held)) { voice.active = false }
        }
    }

    fn stretch(&mut self, l: &mut [f32], r: &mut [f32], from: usize, context: &Context) {
        #[cfg(target_arch = "x86_64")]
        if self.wide {
            // SAFETY: the processor was asked whether it can.
            return unsafe { self.stretch_wide(l, r, from, context) };
        }
        self.stretch_all(l, r, from, context)
    }
    /// The same, translated for processors since about 2013. What it calls becomes part of it.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn stretch_wide(&mut self, l: &mut [f32], r: &mut [f32], from: usize, context: &Context) {
        self.stretch_all(l, r, from, context)
    }
    #[inline(always)]
    fn stretch_all(&mut self, l: &mut [f32], r: &mut [f32], from: usize, context: &Context) {
        let slow = pace(0.03, self.rate / PIECE as f32);
        let mut at = 0;
        while at < l.len() {
            let n = (l.len() - at).min(PIECE);
            for (i, k) in self.knobs.iter_mut().enumerate().take(self.patch.knobs.len()) {
                let row = &mut self.rows[KNOBS + i];
                self.still[KNOBS + i] = k.0 == k.1 && row[0] == k.0 && row[PIECE - 1] == k.0;
                if self.still[KNOBS + i] { continue }
                let new = if (k.1 - k.0).abs() < 1e-6 { k.1 } else { k.0 + (k.1 - k.0) * slow };
                for (j, x) in row.iter_mut().enumerate() { *x = k.0 + (new - k.0) * j as f32 / PIECE as f32 }
                everywhere(&mut self.rows, self.program.registers, KNOBS + i);
                k.0 = new;
            }
            self.moving.retain_mut(|(r, now, goal)| {
                let new = if (*goal - *now).abs() <= goal.abs() * 1e-4 + 1e-7 { *goal } else { *now + (*goal - *now) * slow };
                for (j, x) in self.rows[*r].iter_mut().enumerate() { *x = *now + (new - *now) * (j + 1) as f32 / PIECE as f32 }
                everywhere(&mut self.rows, self.program.registers, *r);
                let there = *now == new;
                // Equal from one end to the other only in the piece after the last step.
                self.still[*r] = there;
                *now = new;
                !there
            });
            let mut next = 0;
            while next < self.voices.len() {
                let (mut who, mut many) = ([0; CHORD], 0);
                while next < self.voices.len() && many < CHORD {
                    if self.voices[next].active { who[many] = next; many += 1 }
                    next += 1;
                }
                if many > 0 { self.piece(&who[..many], &mut l[at..at + n], &mut r[at..at + n], from + at, context) }
            }
            at += n;
        }
    }
}

/// Copies a row of the first voice to all others.
fn everywhere(rows: &mut [Row], size: usize, r: usize) {
    let row = rows[r];
    for rows in rows.chunks_exact_mut(size).skip(1) { rows[r] = row }
}

fn release(v: &mut Voice) {
    v.held = false;
    for s in &mut v.state { if let State::Envelope(e, ..) = s { e.release() } }
}

impl Unit for PatchUnit {
    fn memory(&self) -> Option<usize> {
        self.memory
    }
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
        let sounding = self.voices.iter().any(|v| v.active) || l.iter().any(|x| *x != 0.0);
        if let Some(x) = &mut self.room { x.add(l, r, sounding, self.rate, context) }
    }
    fn configure(&mut self, spec: &mut Spec) {
        match spec {
            Spec::Patch(i) => if let Instrument::Patch(p) = &**i { self.turn(p) },
            Spec::Effect(k) => if let EffectKind::Patch(p) = &**k { self.turn(p) },
            Spec::Rebuilt(new) => {
                new.adopt(self);
                // What was there goes back with the plan, to be cleared away elsewhere.
                std::mem::swap(self, new);
            }
            _ => {}
        }
    }
}

/// Where the voices of a stack stand: evenly from side to side, but not quite, so that they never fall into step.
fn spread(n: usize) -> [(f32, [f32; 2]); 16] {
    let n = n.clamp(1, 16);
    let loud = 1.0 / (n as f32).sqrt();
    std::array::from_fn(|i| {
        if i >= n { return (0.0, [0.0; 2]) }
        if n == 1 { return (0.0, [1.0; 2]) }
        let even = i as f32 / (n - 1) as f32 * 2.0 - 1.0;
        let off = even + if i == 0 || i == n - 1 { 0.0 } else { 0.35 / n as f32 * (i as f32 * 2.4).sin() };
        // Neighbours in pitch stand on opposite sides.
        let side = even.abs() * if i % 2 == 0 { 1.0 } else { -1.0 } * if even < 0.0 { 1.0 } else { -1.0 };
        let angle = (side + 1.0) * FRAC_PI_4;
        (off, [angle.cos() * loud * 1.41, angle.sin() * loud * 1.41])
    })
}

#[inline(always)]
fn read(s: &Sample, at: f64) -> [f32; 2] {
    let (len, i) = (s.len(), at as usize);
    if i >= len { return [0.0; 2] }
    let t = (at - i as f64) as f32;
    let g = |x: &[f32], j: usize| x.get(j).copied().unwrap_or(0.0);
    let one = |x: &[f32]| cubic(x[i.saturating_sub(1)], x[i], g(x, i + 1), g(x, i + 2), t);
    [one(&s.left), one(&s.right)]
}

/// What the nodes of a patch give while a note is held for a while: how each looks, unheard.
/// For an effect, a short row of tones goes through it.
pub fn look(patch: &Patch, effect: bool, key: u8, held: f32, sample: impl FnMut(&std::path::Path) -> Result<Arc<Sample>>) -> Result<Arc<Scope>> {
    const RATE: f32 = 48000.0;
    crate::fast_floats();
    let scope = Scope::new(patch.parts.len() + 1, true);
    scope.want();
    let mut patch = patch.clone();
    patch.voices = 1;
    let mut u = PatchUnit::new(&patch, RATE, effect, scope.clone(), sample)?;
    let context = Context { rate: RATE, playing: true, bpm: 100.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
    let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
    if !effect { u.event(0, Event::On { pitch: key, velocity: 0.8, id: 1, bends: false }) }
    let hz = 440.0 * exp2((key as f32 - 69.0) / 12.0);
    let blocks = (held.clamp(0.05, 4.0) * RATE / 256.0) as usize;
    for b in 0..blocks {
        if effect {
            for i in 0..256 {
                let t = (b * 256 + i) as f32 / RATE;
                let x = wave(kanade_core::Wave::Saw, (t * hz).fract(), hz / RATE) * (-(t % 0.5) * 7.0).exp() * 0.5;
                (l[i], r[i]) = (x, x);
            }
        }
        u.process(&mut l, &mut r, &Context { beat: b as f64 * 256.0 / RATE as f64 * 100.0 / 60.0, ..context });
    }
    Ok(scope)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nodes that read what they wrote before, at every pitch, for so long that their memory begins again several times.
    #[test]
    fn every_pitch_can_be_played() {
        for part in [
            r#""part": "pipe", "hz": "hz", "breath": 0.8"#, r#""part": "pipe", "shape": "closed", "hz": "hz", "breath": 0.8"#, r#""part": "bow", "hz": "hz", "speed": 0.6"#,
            r#""part": "string", "input": "time < 0.01", "hz": "hz * up(sin(time * 40) / 20)", "at": 0.05"#, r#""part": "delay", "input": "sin(time * 900)", "seconds": "1 / hz", "feedback": 0.6, "damping": 0.3, "longest": 0.04"#,
        ] {
            let p: Patch = serde_json::from_str(&format!(r#"{{ "parts": [{{ "name": "x", {part} }}], "out": "x", "voices": 8 }}"#)).unwrap();
            for low in (12..=120).step_by(8) {
                let play = |apart: bool| {
                    let mut u = PatchUnit::new(&p, 48000.0, false, Scope::none(), |_| unreachable!()).unwrap();
                    u.apart = apart;
                    for i in 0..8 { u.event(i as usize * 5, Event::On { pitch: (low + i).min(127), velocity: 0.7, id: i as u32, bends: false }) }
                    (0..80).flat_map(|b| {
                        let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
                        u.process(&mut l, &mut r, &Context { rate: 48000.0, playing: true, bpm: 120.0, beat: 0.0, sample: b * 256, beats_per_bar: 4 });
                        l
                    }).collect::<Vec<f32>>()
                };
                assert!(play(true) == play(false), "{part} from {low}");
            }
        }
    }

    /// Whether the processor works out eight numbers at once or not, a song sounds the same.
    #[test]
    fn every_processor_plays_the_same() {
        let p: Patch = serde_json::from_value(serde_json::json!({
            "parts": [
                { "name": "env", "part": "envelope", "attack": 0.01, "decay": 0.3, "sustain": 0.4, "release": 0.1 }, { "name": "hiss", "part": "noise" },
                { "name": "waves", "part": "stack", "shape": "saw", "hz": "hz * up(sin(time * 30) / 90)", "voices": 9 }, { "name": "tone", "part": "wave", "shape": "sine", "hz": "hz", "turn": "tanh(waves)" },
                { "name": "warm", "part": "ladder", "input": "waves + tone", "cut": "hz * 4 * env", "resonance": 0.7 }, { "name": "bow", "part": "bow", "hz": "hz", "speed": "env ^ 1.4" },
                { "name": "wood", "part": "body", "shape": "cello", "input": "bow + hiss * 0.1" }, { "name": "bell", "part": "metal", "shape": "bell", "input": "hiss * (time < 0.01)", "hz": "hz * 2" },
                { "name": "wire", "part": "string", "input": "hiss * (time < 0.01)", "hz": "hz", "stiff": 0.3, "at": 0.2 }, { "name": "echo", "part": "delay", "input": "wire", "seconds": "3 / hz", "feedback": 0.5, "damping": 0.3 },
                { "name": "shade", "part": "tone", "input": "echo", "deep": 4, "clear": -6 }, { "name": "cut", "part": "filter", "input": "shade", "hz": "hz * (2 + 3 * env)", "resonance": 0.6 }
            ],
            "out": "(warm + wood + bell + cut + db(-6) * floor(tone * 8) / 8) * env"
        })).unwrap();
        let play = |wide: bool, apart: bool, pitches: &[u8]| {
            let mut u = PatchUnit::new(&p, 48000.0, false, Scope::none(), |_| unreachable!()).unwrap();
            u.wide &= wide;
            u.apart = apart;
            for (id, pitch) in pitches.iter().copied().enumerate() { u.event(id * 9, Event::On { pitch, velocity: 0.7, id: id as u32, bends: false }) }
            (0..60).flat_map(|b| {
                let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
                u.process(&mut l, &mut r, &Context { rate: 48000.0, playing: true, bpm: 120.0, beat: b as f64 * 0.01, sample: b * 256, beats_per_bar: 4 });
                l.into_iter().chain(r).collect::<Vec<f32>>()
            }).collect::<Vec<_>>()
        };
        // In fours and in eights, and with notes so high that little can be read ahead.
        for pitches in [&[50, 57, 62][..], &[38, 45, 50, 57, 76, 98]] {
            let one = play(false, true, pitches);
            assert!(one.iter().any(|x| x.abs() > 0.05) && one == play(true, true, pitches), "not the same with AVX2");
            assert!(one == play(false, false, pitches) && one == play(true, false, pitches), "a chord is not its notes");
        }
    }
}
