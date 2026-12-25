//! The song. Time is counted in beats (quarter notes).

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::theory::Key;
use crate::{Result, fail};

pub type Id = u32;
/// The mixer track everything ends up in.
pub const MASTER: Id = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color(pub u8, pub u8, pub u8);

/// Clip and channel colours, chosen to stay apart on a dark background.
pub const PALETTE: [Color; 12] = [
    Color(232, 132, 92),
    Color(104, 168, 232),
    Color(126, 196, 128),
    Color(226, 182, 88),
    Color(176, 138, 226),
    Color(224, 118, 150),
    Color(92, 194, 190),
    Color(196, 164, 132),
    Color(150, 176, 96),
    Color(136, 146, 236),
    Color(214, 146, 206),
    Color(148, 166, 186),
];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TempoPoint {
    pub beat: f64,
    pub bpm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub beat: f64,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub channel: Id,
    pub start: f64,
    pub length: f64,
    /// MIDI number, 60 is middle C (C4).
    pub pitch: u8,
    /// 1 to 127.
    pub velocity: u8,
}

impl Note {
    pub fn end(&self) -> f64 {
        self.start + self.length
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub id: Id,
    pub name: String,
    pub color: Color,
    pub length: f64,
    pub notes: Vec<Note>,
}

impl Pattern {
    pub fn sort(&mut self) {
        self.notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.channel.cmp(&b.channel)).then(a.pitch.cmp(&b.pitch)));
    }
}

/// Attack, decay and release in seconds, sustain from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Envelope {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

impl Default for Envelope {
    fn default() -> Self {
        Self { attack: 0.002, decay: 0.1, sustain: 1.0, release: 0.15 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Zone {
    pub path: PathBuf,
    pub low_key: u8,
    pub high_key: u8,
    pub low_velocity: u8,
    pub high_velocity: u8,
    /// The key at which the recording sounds unchanged. Fractions tune it.
    pub root: f32,
    pub gain_db: f32,
    pub pan: f32,
    /// Seconds.
    pub loop_range: Option<(f32, f32)>,
    /// Plays to its end no matter when the key is released.
    pub one_shot: bool,
}

impl Default for Zone {
    fn default() -> Self {
        Self { path: PathBuf::new(), low_key: 0, high_key: 127, low_velocity: 0, high_velocity: 127, root: 60.0, gain_db: 0.0, pan: 0.0, loop_range: None, one_shot: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wave {
    Sine,
    Triangle,
    Saw,
    Square,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Synth {
    pub wave: Wave,
    pub second_wave: Wave,
    /// 0 is only the first wave, 1 only the second.
    pub blend: f32,
    /// Semitones between the two waves.
    pub second_pitch: f32,
    pub voices: u8,
    /// Cents between the outer voices.
    pub detune: f32,
    pub noise: f32,
    pub cutoff_hz: f32,
    /// 0 to 1.
    pub resonance: f32,
    /// How far the filter envelope opens the filter, in octaves.
    pub filter_octaves: f32,
    pub filter: Envelope,
    pub amp: Envelope,
    /// Seconds to slide from one note to the next.
    pub glide: f32,
}

impl Default for Synth {
    fn default() -> Self {
        Self {
            wave: Wave::Saw,
            second_wave: Wave::Square,
            blend: 0.25,
            second_pitch: 0.0,
            voices: 3,
            detune: 14.0,
            noise: 0.0,
            cutoff_hz: 1800.0,
            resonance: 0.15,
            filter_octaves: 1.5,
            filter: Envelope { attack: 0.005, decay: 0.35, sustain: 0.3, release: 0.3 },
            amp: Envelope { attack: 0.005, decay: 0.3, sustain: 0.75, release: 0.25 },
            glide: 0.0,
        }
    }
}

/// An external plugin and its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginRef {
    pub path: PathBuf,
    /// Which plugin inside the file, as hexadecimal.
    pub class: String,
    pub name: String,
    #[serde(skip)]
    pub state: Arc<PluginBlob>,
}

/// Saved plugin settings; stored next to the song rather than inside it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginBlob {
    pub component: Vec<u8>,
    pub controller: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Instrument {
    Synth(Synth),
    Sampler { zones: Vec<Zone>, #[serde(default)] envelope: Envelope },
    SoundFont { path: PathBuf, bank: u8, program: u8 },
    Plugin(PluginRef),
}

impl Instrument {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Synth(_) => "Synth",
            Self::Sampler { .. } => "Sampler",
            Self::SoundFont { .. } => "SoundFont",
            Self::Plugin(_) => "Plugin",
        }
    }
}

/// One instrument. Notes in every pattern point at a channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub id: Id,
    pub name: String,
    pub color: Color,
    pub instrument: Arc<Instrument>,
    /// The mixer track it plays into.
    pub output: Id,
    pub gain_db: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub name: String,
    pub color: Color,
    pub mute: bool,
    pub solo: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Pattern { pattern: Id },
    Audio {
        path: PathBuf,
        /// Seconds of the file, kept so that drawing needs no decoding.
        seconds: f64,
        gain_db: f32,
        /// Beats.
        fade_in: f64,
        fade_out: f64,
        /// Mixer track.
        output: Id,
        semitones: f32,
    },
}

/// Something placed on the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: Id,
    pub track: Id,
    pub start: f64,
    pub length: f64,
    /// Beats skipped at the beginning of the content.
    pub offset: f64,
    pub mute: bool,
    pub content: Content,
}

impl Clip {
    pub fn end(&self) -> f64 {
        self.start + self.length
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Bell,
    LowShelf,
    HighShelf,
    LowCut,
    HighCut,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub shape: Shape,
    pub hz: f32,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default = "Band::default_q")]
    pub q: f32,
}

impl Band {
    fn default_q() -> f32 {
        0.8
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EffectKind {
    Eq { bands: Vec<Band> },
    /// Times in milliseconds.
    Compressor { threshold_db: f32, ratio: f32, attack_ms: f32, release_ms: f32, knee_db: f32, makeup_db: f32 },
    /// Raises the level, then holds peaks under the ceiling.
    Limiter { gain_db: f32, ceiling_db: f32, release_ms: f32 },
    /// `size` is the decay in seconds, `damping` 0..1, `predelay_ms`, `low_cut_hz` keeps rumble out.
    Reverb { size: f32, damping: f32, predelay_ms: f32, low_cut_hz: f32, width: f32 },
    /// `beats` between echoes.
    Delay { beats: f32, feedback: f32, ping_pong: bool, high_cut_hz: f32 },
    Saturator { drive_db: f32 },
    Chorus { rate_hz: f32, depth: f32 },
    /// Width 0 is mono, 1 unchanged, 2 very wide.
    Stereo { width: f32, mono_below_hz: f32 },
    Plugin(PluginRef),
}

impl EffectKind {
    pub fn name(&self) -> &str {
        match self {
            Self::Eq { .. } => "EQ",
            Self::Compressor { .. } => "Compressor",
            Self::Limiter { .. } => "Limiter",
            Self::Reverb { .. } => "Reverb",
            Self::Delay { .. } => "Delay",
            Self::Saturator { .. } => "Saturator",
            Self::Chorus { .. } => "Chorus",
            Self::Stereo { .. } => "Stereo",
            Self::Plugin(p) => &p.name,
        }
    }

    /// A good starting point for each built-in effect.
    pub fn preset(kind: &str) -> Option<Self> {
        Some(match kind.to_ascii_lowercase().as_str() {
            "eq" => Self::Eq { bands: vec![Band { shape: Shape::LowCut, hz: 30.0, gain_db: 0.0, q: 0.7 }, Band { shape: Shape::Bell, hz: 400.0, gain_db: 0.0, q: 0.8 }, Band { shape: Shape::HighShelf, hz: 8000.0, gain_db: 0.0, q: 0.7 }] },
            "compressor" => Self::Compressor { threshold_db: -18.0, ratio: 3.0, attack_ms: 15.0, release_ms: 150.0, knee_db: 6.0, makeup_db: 0.0 },
            "limiter" => Self::Limiter { gain_db: 0.0, ceiling_db: -1.0, release_ms: 120.0 },
            "reverb" => Self::Reverb { size: 2.2, damping: 0.45, predelay_ms: 20.0, low_cut_hz: 180.0, width: 1.0 },
            "delay" => Self::Delay { beats: 0.75, feedback: 0.35, ping_pong: true, high_cut_hz: 6000.0 },
            "saturator" => Self::Saturator { drive_db: 6.0 },
            "chorus" => Self::Chorus { rate_hz: 0.6, depth: 0.4 },
            "stereo" => Self::Stereo { width: 1.2, mono_below_hz: 120.0 },
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub id: Id,
    pub enabled: bool,
    /// 0 keeps the sound untouched, 1 is only the effect.
    pub mix: f32,
    pub kind: Arc<EffectKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Send {
    pub to: Id,
    pub gain_db: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MixerTrack {
    pub id: Id,
    pub name: String,
    pub color: Color,
    pub gain_db: f32,
    /// -1 left, 1 right.
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub effects: Vec<Effect>,
    pub sends: Vec<Send>,
    /// `None` only for the master, or for a track heard through its sends alone.
    pub output: Option<Id>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Target {
    ChannelGain { channel: Id },
    ChannelPan { channel: Id },
    TrackGain { track: Id },
    TrackPan { track: Id },
    SendGain { track: Id, to: Id },
    EffectMix { effect: Id },
    /// A plugin's parameter, on a channel or an effect; values are 0 to 1.
    PluginParam { owner: Id, param: u32 },
}

/// A value that changes over the song, in straight lines between points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Automation {
    pub id: Id,
    pub target: Target,
    pub points: Vec<(f64, f32)>,
}

impl Automation {
    pub fn at(&self, beat: f64) -> Option<f32> {
        let i = self.points.partition_point(|p| p.0 <= beat);
        match (i.checked_sub(1).map(|i| self.points[i]), self.points.get(i)) {
            (None, None) => None,
            (Some(a), None) => Some(a.1),
            (None, Some(b)) => Some(b.1),
            (Some(a), Some(b)) => Some(a.1 + (b.1 - a.1) * ((beat - a.0) / (b.0 - a.0)) as f32),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format: u32,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub notes: String,
    pub tempo: Vec<TempoPoint>,
    pub beats_per_bar: u32,
    pub key: Option<Key>,
    pub channels: Vec<Channel>,
    pub patterns: Vec<Arc<Pattern>>,
    pub tracks: Vec<Track>,
    pub clips: Vec<Clip>,
    pub mixer: Vec<MixerTrack>,
    #[serde(default)]
    pub automation: Vec<Automation>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Beats.
    pub loop_range: Option<(f64, f64)>,
    pub next_id: Id,
}

impl Default for Project {
    fn default() -> Self {
        let master = MixerTrack { id: MASTER, name: "Master".into(), color: Color(200, 200, 204), gain_db: 0.0, pan: 0.0, mute: false, solo: false, effects: vec![], sends: vec![], output: None };
        Self {
            format: 1,
            name: "Untitled".into(),
            author: String::new(),
            notes: String::new(),
            tempo: vec![TempoPoint { beat: 0.0, bpm: 120.0 }],
            beats_per_bar: 4,
            key: None,
            channels: vec![],
            patterns: vec![],
            tracks: vec![],
            clips: vec![],
            mixer: vec![master],
            automation: vec![],
            markers: vec![],
            loop_range: None,
            next_id: MASTER + 1,
        }
    }
}

macro_rules! lookup {
    ($get:ident, $get_mut:ident, $list:ident, $type:ty, $word:literal) => {
        pub fn $get(&self, id: Id) -> Result<&$type> {
            match self.$list.iter().find(|x| x.id == id) {
                Some(x) => Ok(x),
                None => fail(format!(concat!("There is no ", $word, " with id {}"), id)),
            }
        }
        pub fn $get_mut(&mut self, id: Id) -> Result<&mut $type> {
            match self.$list.iter_mut().find(|x| x.id == id) {
                Some(x) => Ok(x),
                None => fail(format!(concat!("There is no ", $word, " with id {}"), id)),
            }
        }
    };
}

impl Project {
    lookup!(channel, channel_mut, channels, Channel, "channel");
    lookup!(track, track_mut, tracks, Track, "playlist track");
    lookup!(clip, clip_mut, clips, Clip, "clip");
    lookup!(mixer_track, mixer_track_mut, mixer, MixerTrack, "mixer track");

    pub fn pattern(&self, id: Id) -> Result<&Arc<Pattern>> {
        self.patterns.iter().find(|x| x.id == id).ok_or_else(|| crate::Error(format!("There is no pattern with id {id}")))
    }
    pub fn pattern_mut(&mut self, id: Id) -> Result<&mut Pattern> {
        match self.patterns.iter_mut().find(|x| x.id == id) {
            Some(x) => Ok(Arc::make_mut(x)),
            None => fail(format!("There is no pattern with id {id}")),
        }
    }
    pub fn effect_mut(&mut self, id: Id) -> Result<&mut Effect> {
        self.mixer.iter_mut().flat_map(|t| &mut t.effects).find(|e| e.id == id).ok_or_else(|| crate::Error(format!("There is no effect with id {id}")))
    }

    pub fn new_id(&mut self) -> Id {
        self.next_id += 1;
        self.next_id - 1
    }

    fn color(&self, n: usize) -> Color {
        PALETTE[n % PALETTE.len()]
    }

    /// Adds an instrument with its own mixer track.
    pub fn add_channel(&mut self, name: &str, instrument: Instrument) -> Id {
        let color = self.color(self.channels.len());
        let output = self.add_mixer_track(name);
        if let Ok(t) = self.mixer_track_mut(output) {
            t.color = color;
        }
        let id = self.new_id();
        self.channels.push(Channel { id, name: name.into(), color, instrument: Arc::new(instrument), output, gain_db: 0.0, pan: 0.0, mute: false, solo: false });
        id
    }

    pub fn add_mixer_track(&mut self, name: &str) -> Id {
        let (id, color) = (self.new_id(), self.color(self.mixer.len()));
        self.mixer.push(MixerTrack { id, name: name.into(), color, gain_db: 0.0, pan: 0.0, mute: false, solo: false, effects: vec![], sends: vec![], output: Some(MASTER) });
        id
    }

    pub fn add_effect(&mut self, track: Id, kind: EffectKind, at: Option<usize>) -> Result<Id> {
        let id = self.new_id();
        let effects = &mut self.mixer_track_mut(track)?.effects;
        let at = at.unwrap_or(effects.len()).min(effects.len());
        // Reverb and delay are mostly used beside the dry sound.
        effects.insert(at, Effect { id, enabled: true, mix: 1.0, kind: Arc::new(kind) });
        Ok(id)
    }

    pub fn add_pattern(&mut self, name: &str, length: f64) -> Id {
        let (id, color) = (self.new_id(), self.color(self.patterns.len() + 3));
        self.patterns.push(Arc::new(Pattern { id, name: name.into(), color, length, notes: vec![] }));
        id
    }

    pub fn add_track(&mut self, name: &str) -> Id {
        let (id, color) = (self.new_id(), self.color(self.tracks.len()));
        self.tracks.push(Track { id, name: name.into(), color, mute: false, solo: false });
        id
    }

    pub fn add_clip(&mut self, track: Id, start: f64, length: f64, content: Content) -> Result<Id> {
        self.track(track)?;
        match &content {
            Content::Pattern { pattern } => drop(self.pattern(*pattern)?.id),
            Content::Audio { output, .. } => drop(self.mixer_track(*output)?.id),
        }
        let id = self.new_id();
        self.clips.push(Clip { id, track, start, length, offset: 0.0, mute: false, content });
        Ok(id)
    }

    pub fn remove_channel(&mut self, id: Id) -> Result<()> {
        let output = self.channel(id)?.output;
        self.channels.retain(|c| c.id != id);
        for i in 0..self.patterns.len() {
            if self.patterns[i].notes.iter().any(|n| n.channel == id) {
                Arc::make_mut(&mut self.patterns[i]).notes.retain(|n| n.channel != id);
            }
        }
        let used = self.channels.iter().any(|c| c.output == output)
            || self.mixer.iter().any(|t| t.output == Some(output) || t.sends.iter().any(|s| s.to == output))
            || self.clips.iter().any(|c| matches!(c.content, Content::Audio { output: o, .. } if o == output));
        if !used && output != MASTER {
            self.remove_mixer_track(output)?;
        }
        self.tidy();
        Ok(())
    }

    pub fn remove_mixer_track(&mut self, id: Id) -> Result<()> {
        if id == MASTER {
            return fail("The master track cannot be removed");
        }
        let next = self.mixer_track(id)?.output.unwrap_or(MASTER);
        self.mixer.retain(|t| t.id != id);
        for t in &mut self.mixer {
            t.sends.retain(|s| s.to != id);
            if t.output == Some(id) {
                t.output = Some(next);
            }
        }
        for c in &mut self.channels {
            if c.output == id {
                c.output = next;
            }
        }
        for c in &mut self.clips {
            if let Content::Audio { output, .. } = &mut c.content {
                if *output == id {
                    *output = next;
                }
            }
        }
        self.tidy();
        Ok(())
    }

    pub fn remove_pattern(&mut self, id: Id) -> Result<()> {
        self.pattern(id)?;
        self.patterns.retain(|p| p.id != id);
        self.clips.retain(|c| !matches!(c.content, Content::Pattern { pattern } if pattern == id));
        Ok(())
    }

    pub fn remove_track(&mut self, id: Id) -> Result<()> {
        self.track(id)?;
        self.tracks.retain(|t| t.id != id);
        self.clips.retain(|c| c.track != id);
        Ok(())
    }

    /// Drops automation whose target is gone.
    pub fn tidy(&mut self) {
        let channels: Vec<Id> = self.channels.iter().map(|c| c.id).collect();
        let tracks: Vec<Id> = self.mixer.iter().map(|t| t.id).collect();
        let effects: Vec<Id> = self.mixer.iter().flat_map(|t| t.effects.iter().map(|e| e.id)).collect();
        self.automation.retain(|a| match a.target {
            Target::ChannelGain { channel } | Target::ChannelPan { channel } => channels.contains(&channel),
            Target::TrackGain { track } | Target::TrackPan { track } => tracks.contains(&track),
            Target::SendGain { track, to } => tracks.contains(&track) && tracks.contains(&to),
            Target::EffectMix { effect } => effects.contains(&effect),
            Target::PluginParam { owner, .. } => channels.contains(&owner) || effects.contains(&owner),
        });
    }

    /// Would sound going from `from` to `to` come back to `from`?
    pub fn would_loop(&self, from: Id, to: Id) -> bool {
        let (mut open, mut seen) = (vec![to], vec![]);
        while let Some(id) = open.pop() {
            if id == from {
                return true;
            }
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            if let Ok(t) = self.mixer_track(id) {
                open.extend(t.output);
                open.extend(t.sends.iter().map(|s| s.to));
            }
        }
        false
    }

    /// Where the last clip ends.
    pub fn end(&self) -> f64 {
        self.clips.iter().map(Clip::end).fold(0.0, f64::max)
    }

    pub fn bpm(&self) -> f64 {
        self.tempo.first().map_or(120.0, |t| t.bpm)
    }

    pub fn clock(&self) -> Clock {
        Clock::new(&self.tempo)
    }
}

/// Converts beats to seconds and back, following tempo changes (which are immediate steps).
#[derive(Debug, Clone, PartialEq)]
pub struct Clock {
    /// beat, second, seconds per beat
    parts: Vec<(f64, f64, f64)>,
}

impl Clock {
    pub fn new(tempo: &[TempoPoint]) -> Self {
        let mut points: Vec<TempoPoint> = tempo.iter().copied().filter(|t| t.bpm.is_finite() && t.bpm > 0.0).collect();
        points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let mut parts: Vec<(f64, f64, f64)> = vec![];
        for t in points {
            let pace = 60.0 / t.bpm;
            match parts.last() {
                None => parts.push((0.0, 0.0, pace)),
                Some(&(b, s, p)) if t.beat > b => parts.push((t.beat, s + (t.beat - b) * p, pace)),
                Some(_) => parts.last_mut().unwrap().2 = pace,
            }
        }
        if parts.is_empty() {
            parts.push((0.0, 0.0, 0.5));
        }
        Self { parts }
    }
    pub fn seconds(&self, beat: f64) -> f64 {
        let (b, s, p) = self.parts[self.parts.partition_point(|x| x.0 <= beat).max(1) - 1];
        s + (beat - b) * p
    }
    pub fn beat(&self, seconds: f64) -> f64 {
        let (b, s, p) = self.parts[self.parts.partition_point(|x| x.1 <= seconds).max(1) - 1];
        b + (seconds - s) / p
    }
    pub fn bpm_at(&self, beat: f64) -> f64 {
        60.0 / self.parts[self.parts.partition_point(|x| x.0 <= beat).max(1) - 1].2
    }
}
