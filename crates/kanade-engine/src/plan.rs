//! Works out, away from the audio thread, everything it needs to play a song.

use std::collections::HashMap;
use std::sync::Arc;

use kanade_core::{Clip, Clock, Content, Curve, EffectKind, GAP, Id, Instrument, Note, PluginRef, Project, Result, Source, Target, Track, midi};

use crate::dsp::DelayLine;
use crate::effects;
use crate::gain;
use crate::instruments::{FontUnit, SamplerData, SamplerUnit, SynthUnit};
use crate::sample::{Library, Sample};
use crate::stage::Stage;
use crate::patch::PatchUnit;
use crate::scope::Scope;
use crate::unit::{Context, Spec, Unit};

/// How many instruments and effects a song may have.
pub const SLOTS: usize = 2048;
/// How many tracks.
pub const TRACKS: usize = 1024;

/// Brings external plugins into the engine.
pub trait Host {
    /// Starts a plugin and gives back its audio side.
    fn open(&mut self, owner: Id, plugin: &PluginRef, rate: u32, offline: bool) -> Result<Box<dyn Unit>>;
    /// The song now holds other settings for a running plugin (after undo, for example).
    fn restore(&mut self, _owner: Id, _plugin: &PluginRef) {}
    fn close(&mut self, _owner: Id) {}
}

/// For places where plugins are not available.
pub struct NoPlugins;

impl Host for NoPlugins {
    fn open(&mut self, _: Id, plugin: &PluginRef, _: u32, _: bool) -> Result<Box<dyn Unit>> {
        kanade_core::fail(format!("{} cannot be used here", plugin.name))
    }
}

/// Stands in for something that could not be loaded: silent as an instrument, transparent as an effect.
struct Missing {
    instrument: bool,
}

impl Unit for Missing {
    fn process(&mut self, l: &mut [f32], r: &mut [f32], _: &Context) {
        if self.instrument {
            l.fill(0.0);
            r.fill(0.0);
        }
    }
}

pub(crate) struct ChannelPlan {
    pub id: Id,
    pub unit: usize,
    pub target: [f32; 2],
    pub now: [f32; 2],
    pub delay: DelayLine,
}

pub(crate) struct FxPlan {
    pub id: Id,
    pub unit: usize,
    pub enabled: bool,
    pub mix: f32,
    pub now: f32,
    pub dry: DelayLine,
}

/// What a track gets from another one.
pub(crate) struct Input {
    pub from: usize,
    pub from_id: Id,
    pub target: f32,
    pub now: f32,
    pub delay: DelayLine,
}

pub(crate) struct TrackPlan {
    pub id: Id,
    /// Where its level is shown.
    pub meter: usize,
    /// Its instrument.
    pub channel: Option<ChannelPlan>,
    /// Its part of `Plan::audio`.
    pub audio: std::ops::Range<usize>,
    /// From the first track to the last. Each only touches its own, so that tracks can be played side by side.
    pub inputs: Vec<Input>,
    /// The tracks that wait for this one, once for each of their inputs.
    pub then: Vec<usize>,
    pub effects: Vec<FxPlan>,
    pub target: [f32; 2],
    pub now: [f32; 2],
    pub layer: Option<usize>,
    /// How its patterns swell: where that goes, and where it is.
    pub swell: (f32, f32),
}

/// The common level of a group of tracks.
pub(crate) struct LayerPlan {
    pub id: Id,
    pub target: f32,
    pub now: f32,
    /// Level at the start of this block, and how much it changes with each sample.
    pub from: f32,
    pub step: f32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct NotePlan {
    pub start: i64,
    pub end: i64,
    pub unit: u32,
    pub pitch: u8,
    pub velocity: f32,
    pub id: u32,
    /// Its part of `Plan::curves`.
    pub curves: (u32, u32),
}

/// How the pitch moves during one of the notes that sound as one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Moving {
    pub start: i64,
    pub curve: Curve,
}

pub(crate) struct AudioPlan {
    pub start: i64,
    pub end: i64,
    pub sample: Arc<Sample>,
    /// Samples skipped at the beginning of the recording.
    pub offset: f64,
    pub step: f64,
    pub gain: f32,
    /// Samples. At least a tiny fade where a clip cuts through a sound, so that nothing clicks.
    pub fade_in: f32,
    pub fade_out: f32,
    pub track: usize,
    /// The finished sound of a track, with its own ending.
    pub kept: bool,
}

pub(crate) enum AutoTarget {
    TrackGain(usize),
    Swell(usize),
    TrackPan(usize),
    Layer(usize),
    Input(usize, usize),
    Mix(usize, usize),
    Param(usize, u32),
}

pub(crate) struct AutoPlan {
    pub target: AutoTarget,
    pub points: Vec<(i64, f32)>,
    pub last: f32,
}

/// Everything the audio thread needs, ready to swap in at once.
pub struct Plan {
    /// Sorted so that sound only ever flows forward; the master is last.
    pub(crate) tracks: Vec<TrackPlan>,
    pub(crate) layers: Vec<LayerPlan>,
    /// Levels that scenes decide about. One that is on stays on when the next plan has none.
    pub(crate) stage: Option<Stage>,
    /// The scenes are over: the layers decide again.
    pub(crate) unstage: bool,
    pub(crate) notes: Vec<NotePlan>,
    pub(crate) curves: Vec<Moving>,
    /// Sorted by track.
    pub(crate) audio: Vec<AudioPlan>,
    pub(crate) automation: Vec<AutoPlan>,
    pub(crate) specs: Vec<(usize, Spec)>,
    pub(crate) fresh: Vec<(usize, Option<Box<dyn Unit>>)>,
    pub(crate) gone: Vec<usize>,
    /// Filled by the audio thread; dropped here.
    pub(crate) trash: Vec<Box<dyn Unit>>,
    pub(crate) clock: Clock,
    pub(crate) beats_per_bar: u32,
    pub(crate) loop_range: Option<(i64, i64)>,
    pub(crate) end: i64,
    pub latency: usize,
}

struct Known {
    slot: usize,
    kind: String,
    latency: usize,
    /// Address of the settings last sent.
    settings: Settings,
}

enum Settings {
    Instrument(Arc<Instrument>),
    Effect(Arc<EffectKind>),
}

pub struct Builder {
    pub library: Library,
    host: Box<dyn Host>,
    offline: bool,
    known: HashMap<Id, Known>,
    free: Vec<usize>,
    meters: HashMap<Id, usize>,
    free_meters: Vec<usize>,
    /// What the boxes of patches give, by the track or effect they belong to.
    pub scopes: HashMap<Id, Arc<Scope>>,
    /// What went wrong while preparing the last plan, for the user.
    pub problems: Vec<String>,
}

impl Builder {
    pub fn new(rate: u32, host: Box<dyn Host>, offline: bool) -> Self {
        Self { library: Library::new(rate), host, offline, known: HashMap::new(), free: (0..SLOTS).rev().collect(), meters: HashMap::new(), free_meters: (0..SLOTS).rev().collect(), scopes: HashMap::new(), problems: vec![] }
    }

    pub fn host(&mut self) -> &mut dyn Host {
        &mut *self.host
    }

    /// The unit that plays a track's instrument or an effect.
    pub fn slot(&self, id: Id) -> Option<usize> {
        self.known.get(&id).map(|k| k.slot)
    }

    pub fn meter(&self, track: Id) -> Option<usize> {
        self.meters.get(&track).copied()
    }

    /// Notes a unit's delay. True when it changed, and a new plan should even it out.
    pub fn set_latency(&mut self, owner: Id, samples: usize) -> bool {
        match self.known.get_mut(&owner) {
            Some(k) if k.latency != samples => {
                k.latency = samples;
                true
            }
            _ => false,
        }
    }

    /// Makes the next plan reopen this plugin, for example after it crashed.
    pub fn reopen(&mut self, owner: Id) {
        if let Some(k) = self.known.get_mut(&owner) {
            k.kind.clear();
        }
    }

    /// All notes in time, with those that are joined made into one that moves.
    fn notes(&self, p: &Project, at: &dyn Fn(f64) -> i64, plan: &mut Plan) {
        struct One {
            note: NotePlan,
            /// The last of its notes, and how far its pitch and its end lie from the first.
            last: Note,
            base: f32,
            left: f32,
            curves: Vec<Moving>,
        }
        let rate = self.library.rate as f64;
        let units: HashMap<Id, (usize, Option<f32>)> = plan.tracks.iter().filter_map(|t| t.channel.as_ref()).map(|c| {
            let wheel = p.track(c.id).ok().and_then(|t| t.instrument()).and_then(|i| if let Instrument::Plugin(r) = &**i { Some(r.wheel.max(0.1)) } else { None });
            (c.id, (c.unit, wheel))
        }).collect();
        let mut all: Vec<One> = vec![];
        // The latest notes of each track, for others to go on from.
        let mut recent: HashMap<Id, Vec<usize>> = HashMap::new();
        for (track, n) in midi::song_notes(p) {
            let Some(&(unit, wheel)) = units.get(&track) else { continue };
            let (start, end) = (at(n.start), at(n.end()).max(at(n.start) + 1));
            let beat = (end - start) as f64 / n.length.max(1e-6);
            let near = recent.entry(track).or_default();
            near.retain(|i| all[*i].last.end() > n.start - GAP);
            if n.bend.joined && let Some(i) = kanade_core::before(&n, near.iter().map(|i| &all[*i].last)).and_then(|b| near.iter().copied().find(|i| std::ptr::eq(&all[*i].last, b))) {
                let o = &mut all[i];
                let base = n.pitch as f32 - o.note.pitch as f32;
                // A plugin's wheel goes only so far. Beyond it, the note begins anew.
                if wheel.is_none_or(|w| base.abs() <= w) {
                    if o.curves.is_empty() { o.curves.push(Moving { start: o.note.start, curve: Curve::default() }) }
                    let mut curve = n.bend.curve(n.length, Some(o.base + o.left - base), beat, rate);
                    curve.base = base;
                    o.curves.push(Moving { start, curve });
                    (o.note.end, o.last, o.base, o.left) = (end, n, base, n.bend.to);
                    continue;
                }
            }
            let curves = if n.bend.none() { vec![] } else { vec![Moving { start, curve: n.bend.curve(n.length, None, beat, rate) }] };
            near.push(all.len());
            let note = NotePlan { start, end, unit: unit as u32, pitch: n.pitch, velocity: n.velocity as f32 / 127.0, id: 0, curves: (0, 0) };
            all.push(One { note, last: n, base: 0.0, left: n.bend.to, curves });
        }
        all.sort_by_key(|o| o.note.start);
        let wheels: HashMap<u32, f32> = units.values().filter_map(|(u, w)| Some((*u as u32, (*w)?))).collect();
        for (i, mut o) in all.into_iter().enumerate() {
            let from = plan.curves.len() as u32;
            let by = wheels.get(&o.note.unit).map_or(1.0, |w| 1.0 / w);
            plan.curves.extend(o.curves.iter().map(|m| Moving { curve: m.curve.scaled(by), ..*m }));
            (o.note.id, o.note.curves) = (i as u32 & 0x3fff_ffff, (from, plan.curves.len() as u32));
            plan.notes.push(o.note);
        }
    }

    fn sampler(&mut self, zones: &[kanade_core::Zone], envelope: &kanade_core::Envelope) -> Arc<SamplerData> {
        let mut out = vec![];
        for z in zones {
            match self.library.sample(&z.path) {
                Ok(s) => out.push((z.clone(), s)),
                Err(e) => self.problems.push(e.0),
            }
        }
        Arc::new(SamplerData { zones: out, envelope: *envelope })
    }

    /// Builds a patch. What it lacks is noted, and stays silent.
    fn patch(&mut self, id: Id, x: &kanade_core::Patch, effect: bool) -> Option<PatchUnit> {
        let scope = if self.offline { Scope::none() } else { Scope::new(x.parts.len() + 1, false) };
        match PatchUnit::new(x, self.library.rate as f32, effect, scope.clone(), |f| self.library.sample(f)) {
            Ok(mut u) => {
                self.problems.append(&mut u.problems);
                if !self.offline { self.scopes.insert(id, scope); }
                Some(u)
            }
            Err(e) => { self.problems.push(e.0); None }
        }
    }

    fn unit(&mut self, id: Id, settings: Settings, plan: &mut Plan) -> (usize, usize) {
        let kind = match &settings {
            Settings::Instrument(i) => match &**i {
                Instrument::Plugin(p) => format!("plugin {} {}", p.path.display(), p.class),
                // The player keeps a hold of its font, so another font needs another player.
                Instrument::SoundFont { path, .. } => format!("font {}", path.display()),
                Instrument::Patch(_) => "patch".into(),
                i => i.kind().into(),
            },
            Settings::Effect(e) => match &**e {
                EffectKind::Plugin(p) => format!("plugin {} {}", p.path.display(), p.class),
                EffectKind::Patch(_) => "patch".into(),
                e => format!("effect {}", e.name()),
            },
        };
        if self.known.get(&id).is_some_and(|k| k.kind == kind) && let Some(k) = self.known.remove(&id) {
            let (slot, latency) = (k.slot, k.latency);
            let spec = match (&settings, &k.settings) {
                (Settings::Instrument(new), Settings::Instrument(old)) if !Arc::ptr_eq(new, old) && new != old => match &**new {
                    Instrument::Synth(s) => Some(Spec::Synth(s.clone())),
                    Instrument::Sampler { zones, envelope } => Some(Spec::Sampler(self.sampler(zones, envelope))),
                    Instrument::SoundFont { bank, program, .. } => Some(Spec::SoundFont { bank: *bank, program: *program }),
                    Instrument::Patch(x) if matches!(&**old, Instrument::Patch(o) if x.same_build(o)) => Some(Spec::Patch(new.clone())),
                    Instrument::Patch(x) => self.patch(id, x, false).map(|u| Spec::Rebuilt(Box::new(u))),
                    Instrument::Plugin(p) => {
                        self.host.restore(id, p);
                        None
                    }
                },
                (Settings::Effect(new), Settings::Effect(old)) if !Arc::ptr_eq(new, old) && new != old => match &**new {
                    EffectKind::Plugin(p) => {
                        self.host.restore(id, p);
                        None
                    }
                    EffectKind::Patch(x) if !matches!(&**old, EffectKind::Patch(o) if x.same_build(o)) => self.patch(id, x, true).map(|u| Spec::Rebuilt(Box::new(u))),
                    _ => Some(Spec::Effect(new.clone())),
                },
                _ => None,
            };
            if let Some(spec) = spec {
                plan.specs.push((slot, spec));
            }
            self.known.insert(id, Known { settings, ..k });
            return (slot, latency);
        }
        self.forget(id, plan);
        let rate = self.library.rate;
        let instrument = matches!(settings, Settings::Instrument(_));
        let made: Result<Box<dyn Unit>> = match &settings {
            Settings::Instrument(i) => match &**i {
                Instrument::Synth(s) => Ok(Box::new(SynthUnit::new(s, rate as f32))),
                Instrument::Sampler { zones, envelope } => Ok(Box::new(SamplerUnit::new(self.sampler(zones, envelope), rate as f32))),
                Instrument::SoundFont { path, bank, program } => self.library.font(path).and_then(|f| Ok(Box::new(FontUnit::new(&f, *bank, *program, rate)?) as Box<dyn Unit>)),
                Instrument::Plugin(p) => self.host.open(id, p, rate, self.offline),
                Instrument::Patch(x) => Ok(self.patch(id, x, false).map_or_else(|| Box::new(Missing { instrument }) as Box<dyn Unit>, |u| Box::new(u))),
            },
            Settings::Effect(e) => match &**e {
                EffectKind::Plugin(p) => self.host.open(id, p, rate, self.offline),
                EffectKind::Patch(x) => Ok(self.patch(id, x, true).map_or_else(|| Box::new(Missing { instrument }) as Box<dyn Unit>, |u| Box::new(u))),
                _ => Ok(effects::build(e, rate as f32).unwrap_or(Box::new(Missing { instrument }))),
            },
        };
        let unit = made.unwrap_or_else(|e| {
            self.problems.push(e.0);
            Box::new(Missing { instrument })
        });
        let latency = unit.latency();
        let Some(slot) = self.free.pop() else {
            self.problems.push("The song has too many instruments and effects".into());
            return (SLOTS, 0);
        };
        plan.fresh.push((slot, Some(unit)));
        self.known.insert(id, Known { slot, kind, latency, settings });
        (slot, latency)
    }

    fn forget(&mut self, id: Id, plan: &mut Plan) {
        self.scopes.remove(&id);
        if let Some(k) = self.known.remove(&id) {
            plan.gone.push(k.slot);
            self.free.push(k.slot);
            if k.kind.starts_with("plugin") || k.kind.is_empty() {
                self.host.close(id);
            }
        }
    }

    pub fn plan(&mut self, p: &Project) -> Box<Plan> {
        self.problems.clear();
        let p = &unfold(p);
        let rate = self.library.rate as f64;
        let clock = p.clock();
        let at = |beat: f64| (clock.seconds(beat) * rate).round() as i64;
        let mut plan = Box::new(Plan {
            tracks: vec![],
            layers: vec![],
            stage: None,
            unstage: false,
            notes: vec![],
            curves: vec![],
            audio: vec![],
            automation: vec![],
            specs: vec![],
            fresh: vec![],
            gone: vec![],
            trash: vec![],
            beats_per_bar: p.beats_per_bar,
            loop_range: p.loop_range.map(|(a, b)| (at(a), at(b))).filter(|(a, b)| b - a >= 64),
            end: at(p.end()),
            latency: 0,
            clock: clock.clone(),
        });

        // Units of removed instruments and effects go first, so their places can be used again.
        let mut used: std::collections::HashSet<Id> = p.tracks.iter().filter(|t| t.instrument().is_some()).map(|t| t.id).collect();
        used.extend(p.tracks.iter().flat_map(|t| t.effects.iter().map(|e| e.id)));
        let old: Vec<Id> = self.known.keys().copied().filter(|k| !used.contains(k)).collect();
        old.into_iter().for_each(|id| self.forget(id, &mut plan));
        let old: Vec<Id> = self.meters.keys().copied().filter(|k| !p.tracks.iter().any(|t| t.id == *k)).collect();
        for id in old {
            self.free_meters.extend(self.meters.remove(&id));
        }

        let order = order(p);
        let index: HashMap<Id, usize> = order.iter().enumerate().map(|(i, t)| (p.tracks[*t].id, i)).collect();
        let (audible, direct) = audible(p);
        let direct = |track: Id| direct.as_ref().is_none_or(|d| d.contains(&track));

        // Instruments.
        let mut arrival = vec![0usize; order.len()];
        let mut late = vec![0usize; order.len()];
        let mut channels: Vec<Option<(ChannelPlan, usize)>> = order.iter().map(|_| None).collect();
        for t in &p.tracks {
            let Some(i) = t.instrument() else { continue };
            let (unit, latency) = self.unit(t.id, Settings::Instrument(i.clone()), &mut plan);
            let track = index[&t.id];
            let target = if direct(t.id) { [1.0; 2] } else { [0.0; 2] };
            arrival[track] = arrival[track].max(latency);
            channels[track] = Some((ChannelPlan { id: t.id, unit, target, now: target, delay: DelayLine::default() }, latency));
        }

        // Tracks, in the order sound flows through them.
        if order.len() > TRACKS { self.problems.push(format!("The song has more than {TRACKS} tracks")) }
        let mut inputs: Vec<Vec<Input>> = order.iter().map(|_| vec![]).collect();
        for (i, &t) in order.iter().enumerate() {
            let t = &p.tracks[t];
            let mut latency = arrival[i];
            let mut fx = vec![];
            for e in &t.effects {
                let (unit, l) = self.unit(e.id, Settings::Effect(e.kind.clone()), &mut plan);
                fx.push(FxPlan { id: e.id, unit, enabled: e.enabled, mix: e.mix, now: e.mix, dry: DelayLine::new(if e.enabled { l } else { 0 }) });
                latency += if e.enabled { l } else { 0 };
            }
            let mut then = vec![];
            let outs = t.output.iter().map(|o| (*o, 0.0)).chain(t.sends.iter().map(|s| (s.to, s.gain_db)));
            for (to, level) in outs {
                let Some(&k) = index.get(&to).filter(|k| **k > i && **k < TRACKS) else { continue };
                let open = audible.contains(&(t.id, to));
                let target = if open { gain(level) } else { 0.0 };
                arrival[k] = arrival[k].max(latency);
                inputs[k].push(Input { from: i, from_id: t.id, target, now: target, delay: DelayLine::default() });
                then.push(k);
            }
            let target = if t.mute { [0.0; 2] } else { balance(gain(t.gain_db), t.pan) };
            let meter = match self.meters.get(&t.id) {
                Some(m) => *m,
                None => {
                    let m = self.free_meters.pop().unwrap_or(0);
                    self.meters.insert(t.id, m);
                    m
                }
            };
            plan.tracks.push(TrackPlan { id: t.id, meter, channel: None, audio: 0..0, inputs: vec![], then, effects: fx, target, now: target, layer: t.layer.and_then(|l| p.layers.iter().position(|x| x.id == l)), swell: (1.0, 1.0) });
            late[i] = latency;
        }
        plan.layers = p.layers.iter().map(|l| LayerPlan { id: l.id, target: gain(l.gain_db), now: gain(l.gain_db), from: 0.0, step: 0.0 }).collect();
        plan.latency = *late.last().unwrap_or(&0);

        // Everything that meets somewhere is delayed to the slowest arrival there.
        for (i, (t, (channel, mut inputs))) in plan.tracks.iter_mut().zip(channels.into_iter().zip(inputs)).enumerate() {
            t.channel = channel.map(|(c, l)| ChannelPlan { delay: DelayLine::new(arrival[i] - l), ..c });
            for e in &mut inputs { e.delay = DelayLine::new(arrival[i] - late[e.from]) }
            t.inputs = inputs;
        }

        // Notes and recordings.
        self.notes(p, &at, &mut plan);
        for c in p.clips.iter().filter(|c| !c.mute) {
            let Content::Audio { path, gain_db, fade_in, fade_out, semitones, reverse, .. } = &c.content else { continue };
            let Some(&track) = index.get(&c.track).filter(|_| direct(c.track)) else { continue };
            match self.library.turned(path, *reverse) {
                Ok(sample) => {
                    let (start, end) = (at(c.start), at(c.end()));
                    let step = 2f64.powf(*semitones as f64 / 12.0);
                    let offset = (clock.seconds(c.start + c.offset) - clock.seconds(c.start)) * rate * step;
                    let shift = arrival[track] as i64;
                    let fade = |from: f64, beats: f64| ((clock.seconds(from + beats) - clock.seconds(from)) * rate) as f32;
                    plan.audio.push(AudioPlan { start: start + shift, end: end + shift, sample, offset, step, gain: gain(*gain_db), fade_in: fade(c.start, *fade_in).max(if offset > 0.0 && !goes_on(p, c, true) { 96.0 } else { 1.0 }), fade_out: fade(c.end() - fade_out, *fade_out).max(if goes_on(p, c, false) { 1.0 } else { 96.0 }), track, kept: path.extension().is_some_and(|e| e == "sound") });
                }
                Err(e) => self.problems.push(e.0),
            }
        }

        plan.audio.sort_by_key(|a| a.track);
        for (i, t) in plan.tracks.iter_mut().enumerate() { t.audio = plan.audio.partition_point(|a| a.track < i)..plan.audio.partition_point(|a| a.track <= i) }

        // Automation.
        for a in &p.automation {
            let track = |id: Id| index.get(&id).copied();
            let target = match a.target {
                Target::TrackGain { track: t } => track(t).filter(|_| p.track(t).is_ok_and(|t| !t.mute)).map(AutoTarget::TrackGain),
                Target::TrackPan { track: t } => track(t).map(AutoTarget::TrackPan),
                Target::LayerGain { layer } => p.layers.iter().position(|l| l.id == layer).map(AutoTarget::Layer),
                Target::SendGain { track: t, to } => track(to).and_then(|i| plan.tracks[i].inputs.iter().position(|e| e.from_id == t && e.target > 0.0).map(|e| AutoTarget::Input(i, e))),
                Target::EffectMix { effect } => plan.tracks.iter().enumerate().find_map(|(i, t)| t.effects.iter().position(|e| e.id == effect).map(|e| AutoTarget::Mix(i, e))),
                Target::PluginParam { owner, param } => self.slot(owner).map(|s| AutoTarget::Param(s, param)),
            };
            if let Some(target) = target.filter(|_| !a.points.is_empty()) {
                let mut points: Vec<(i64, f32)> = a.points.iter().map(|(b, v)| (at(*b), *v)).collect();
                points.sort_by_key(|p| p.0);
                plan.automation.push(AutoPlan { target, points, last: f32::NAN });
            }
        }
        for t in &p.tracks {
            let points: Vec<(i64, f32)> = swell(p, t.id).into_iter().map(|(b, v)| (at(b), v)).collect();
            if let (false, Some(&i)) = (points.is_empty(), index.get(&t.id)) { plan.automation.push(AutoPlan { target: AutoTarget::Swell(i), points, last: f32::NAN }) }
        }
        plan.trash = Vec::with_capacity(plan.gone.len());
        self.problems.sort();
        self.problems.dedup();
        plan
    }
}

/// How the patterns on a track swell over the song, or nothing when none does.
fn swell(p: &Project, track: Id) -> Vec<(f64, f32)> {
    let mut clips: Vec<(&Clip, &kanade_core::Pattern)> = p.clips.iter().filter(|c| c.track == track && !c.mute).filter_map(|c| Some((c, &**p.pattern(c.pattern()?).ok()?))).collect();
    if clips.iter().all(|c| c.1.swell.is_empty()) { return vec![] }
    clips.sort_by(|a, b| a.0.start.total_cmp(&b.0.start));
    let mut out: Vec<(f64, f32)> = vec![(0.0, 0.0)];
    for (c, q) in clips {
        // Until the next clip begins, notes ring on at the level they ended with.
        let from = c.start.max(out.last().map_or(0.0, |l| l.0));
        out.push((from, out.last().map_or(0.0, |l| l.1)));
        if q.swell.is_empty() { out.push((from, 0.0)); continue }
        let mut turn = (c.offset / q.length.max(1e-6)).floor();
        while q.length > 0.0 {
            let zero = c.start - c.offset + turn * q.length;
            if zero >= c.end() - 1e-9 { break }
            let (a, b) = (zero.max(from), (zero + q.length).min(c.end()));
            if b > a {
                let y = |x: f64| kanade_core::along(&q.swell, x - zero).unwrap_or(0.0);
                out.push((a, y(a)));
                out.extend(q.swell.iter().map(|s| (s.0 + zero, s.1)).filter(|s| s.0 > a && s.0 < b));
                out.push((b, y(b - 1e-9)));
            }
            turn += 1.0;
        }
    }
    out
}

/// Recordings with effects of their own get a track of their own in front of the one they lie on,
/// and what is switched for a layer is switched for its tracks.
fn unfold(p: &Project) -> Project {
    let mut p = p.clone();
    for t in p.tracks.iter_mut() {
        let Some(l) = t.layer.and_then(|l| p.layers.iter().find(|x| x.id == l)) else { continue };
        (t.mute, t.solo) = (t.mute || l.mute, t.solo || l.solo);
    }
    for c in p.clips.iter_mut().filter(|c| !c.mute && !c.effects().is_empty()) {
        let effects = std::mem::take(c.effects_mut().expect("only recordings have effects"));
        let onto = std::mem::replace(&mut c.track, c.id);
        p.tracks.push(Track { id: c.id, name: String::new(), color: kanade_core::PALETTE[0], source: Source::Recordings, gain_db: 0.0, pan: 0.0, mute: false, solo: false, effects, sends: vec![], output: Some(onto), layer: None, frozen: false });
    }
    p
}

/// Does the same recording run on without a gap before (or after) this piece of it?
fn goes_on(p: &Project, c: &Clip, before: bool) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let Content::Audio { path, gain_db, semitones, reverse, .. } = &c.content else { return false };
    p.clips.iter().filter(|d| !d.mute && d.track == c.track).any(|d| {
        let (a, b) = if before { (d, c) } else { (c, d) };
        near(a.end(), b.start) && near(a.offset + a.length, b.offset)
            && matches!(&d.content, Content::Audio { path: f, gain_db: g, semitones: s, reverse: r, .. } if (f, g, s, r) == (path, gain_db, semitones, reverse))
    })
}

pub(crate) fn balance(g: f32, pan: f32) -> [f32; 2] {
    [g * (1.0 - pan.clamp(0.0, 1.0)), g * (1.0 + pan.clamp(-1.0, 0.0))]
}

fn outputs(t: &Track) -> impl Iterator<Item = Id> + '_ {
    t.output.into_iter().chain(t.sends.iter().map(|s| s.to))
}

/// Tracks sorted so that each comes before everything it feeds; the master is last.
fn order(p: &Project) -> Vec<usize> {
    fn visit(p: &Project, i: usize, state: &mut [u8], out: &mut Vec<usize>) {
        if state[i] != 0 {
            return;
        }
        state[i] = 1;
        for to in outputs(&p.tracks[i]) {
            if let Some(k) = p.tracks.iter().position(|t| t.id == to) {
                visit(p, k, state, out);
            }
        }
        out.push(i);
    }
    let (mut state, mut out) = (vec![0; p.tracks.len()], vec![]);
    let master = p.tracks.iter().position(|t| t.id == kanade_core::MASTER).unwrap_or(0);
    visit(p, master, &mut state, &mut out);
    (0..p.tracks.len()).for_each(|i| visit(p, i, &mut state, &mut out));
    out.reverse();
    out
}

type Set<T> = std::collections::HashSet<T>;

/// The connections that carry sound, given which tracks are soloed, and the tracks whose own
/// instruments may be heard (`None` means all).
fn audible(p: &Project) -> (Set<(Id, Id)>, Option<Set<Id>>) {
    let edges: Vec<(Id, Id)> = p.tracks.iter().flat_map(|t| outputs(t).map(move |o| (t.id, o))).collect();
    let solo: Vec<Id> = p.tracks.iter().filter(|t| t.solo).map(|t| t.id).collect();
    if solo.is_empty() {
        return (edges.into_iter().collect(), None);
    }
    let grow = |mut set: Vec<Id>, forward: bool| {
        loop {
            let more: Vec<Id> = edges.iter().map(|&(a, b)| if forward { (a, b) } else { (b, a) }).filter(|(a, b)| set.contains(a) && !set.contains(b)).map(|x| x.1).collect();
            if more.is_empty() {
                return set;
            }
            set.extend(more);
        }
    };
    // Sound may flow into a soloed track, and onward from it.
    let (into, onward) = (grow(solo.clone(), false), grow(solo, true));
    let open = edges.iter().copied().filter(|(a, b)| onward.contains(a) || into.contains(b)).collect();
    (open, Some(into.into_iter().collect()))
}
