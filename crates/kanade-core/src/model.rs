//! The song. Time is counted in beats (quarter notes).

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::theory::Key;
use crate::{Bend, Choice, Error, Order, Recipe, Role, Run, Scene, Result, fail};

pub type Id = u32;
/// The mixer track everything ends up in.
pub const MASTER: Id = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color(pub u8, pub u8, pub u8);

/// Track colours, chosen to stay apart on a dark background.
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
    /// What the part that begins here is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub start: f64,
    pub length: f64,
    /// MIDI number, 60 is middle C (C4).
    pub pitch: u8,
    /// 1 to 127.
    pub velocity: u8,
    #[serde(default, skip_serializing_if = "Bend::none")]
    pub bend: Bend,
}

impl Note {
    pub fn new(start: f64, length: f64, pitch: u8, velocity: u8) -> Self {
        Self { start, length, pitch, velocity, bend: Bend::default() }
    }
    pub fn end(&self) -> f64 {
        self.start + self.length
    }
}

/// Notes only. Each track it is placed on plays them with its own instrument.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub id: Id,
    pub name: String,
    pub length: f64,
    pub notes: Vec<Note>,
    /// How much louder (dB) it gets over its beats, in straight lines between points. It goes wherever the notes go.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub swell: Vec<(f64, f32)>,
    /// The theme of the collection it was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}

/// The value of a curve at a place, in straight lines between points that lie in order.
pub fn along(points: &[(f64, f32)], beat: f64) -> Option<f32> {
    let i = points.partition_point(|p| p.0 <= beat);
    match (i.checked_sub(1).map(|i| points[i]), points.get(i)) {
        (None, None) => None,
        (Some(a), None) => Some(a.1),
        (None, Some(b)) => Some(b.1),
        (Some(a), Some(b)) => Some(a.1 + (b.1 - a.1) * ((beat - a.0) / (b.0 - a.0)) as f32),
    }
}

impl Pattern {
    /// Gives it another swell, put in order and kept within reason.
    pub fn set_swell(&mut self, mut points: Vec<(f64, f32)>) -> Result<()> {
        if points.iter().any(|p| !p.0.is_finite() || !p.1.is_finite() || p.0 < 0.0) { return fail("A swell needs beats from 0 on, and levels in dB") }
        points.iter_mut().for_each(|p| p.1 = p.1.clamp(-60.0, 24.0));
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.swell = points;
        Ok(())
    }
    pub fn sort(&mut self) {
        self.notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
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
    /// Seconds of the recording to leave out at its beginning.
    #[serde(default, skip_serializing_if = "nothing")]
    pub skip: f32,
}

impl Default for Zone {
    fn default() -> Self {
        Self { path: PathBuf::new(), low_key: 0, high_key: 127, low_velocity: 0, high_velocity: 127, root: 60.0, gain_db: 0.0, pan: 0.0, loop_range: None, one_shot: false, skip: 0.0 }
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
    /// Semitones its pitch wheel reaches up and down. Slides and vibrato turn that wheel.
    #[serde(default = "two", skip_serializing_if = "is_two")]
    pub wheel: f32,
    #[serde(skip)]
    pub state: Arc<PluginBlob>,
}

fn nothing(x: &f32) -> bool {
    *x == 0.0
}

fn two() -> f32 {
    2.0
}
fn is_two(x: &f32) -> bool {
    *x == 2.0
}

impl PluginRef {
    pub fn new(path: PathBuf, class: impl Into<String>, name: impl Into<String>) -> Self {
        Self { path, class: class.into(), name: name.into(), wheel: two(), state: Arc::default() }
    }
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
    /// Put together from small parts.
    Patch(crate::Patch),
}

impl Instrument {
    /// Its keys are different sounds, or noises, rather than notes that make chords.
    pub fn is_drums(&self) -> bool {
        match self {
            Self::Sampler { zones, .. } => zones.len() > 1 && zones.iter().all(|z| z.low_key == z.high_key),
            Self::SoundFont { bank, .. } => *bank == 128,
            Self::Patch(x) => x.tags.iter().any(|t| t == "unpitched"),
            _ => false,
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Synth(_) => "Synth",
            Self::Sampler { .. } => "Sampler",
            Self::SoundFont { .. } => "SoundFont",
            Self::Plugin(_) => "Plugin",
            Self::Patch(_) => "Patch",
        }
    }
}

/// Where the sound of a track comes from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Plays the patterns placed on it.
    Instrument(Arc<Instrument>),
    /// Plays the recordings placed on it.
    Recordings,
    /// Only what other tracks send or play into it. The master is one of these.
    Bus,
}

/// One row of the song: one sound, one level, one mute, and its effects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub name: String,
    pub color: Color,
    pub source: Source,
    pub gain_db: f32,
    /// -1 left, 1 right.
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub effects: Vec<Effect>,
    pub sends: Vec<Send>,
    /// `None` only for the master, or for a track heard through its sends alone.
    pub output: Option<Id>,
    /// The group it belongs to. Shared tracks and the master belong to none.
    #[serde(default)]
    pub layer: Option<Id>,
    /// Its sound is kept ready, so that playing it costs nothing. Kept anew by itself after every change.
    #[serde(default)]
    pub frozen: bool,
}

/// Tracks that belong together, to be heard, levelled and exported as one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: Id,
    pub name: String,
    pub color: Color,
    /// Works on what each of its tracks sends out, so shared echoes follow.
    pub gain_db: f32,
    pub mute: bool,
    pub solo: bool,
    /// The other layers rely on it, so it is never left out.
    pub needed: bool,
}

impl Track {
    pub fn instrument(&self) -> Option<&Arc<Instrument>> {
        match &self.source { Source::Instrument(i) => Some(i), _ => None }
    }
    pub fn is_bus(&self) -> bool {
        matches!(self.source, Source::Bus)
    }
    /// Can this be placed on it?
    pub fn takes(&self, c: &Content) -> bool {
        matches!((&self.source, c), (Source::Instrument(_), Content::Pattern { .. }) | (Source::Recordings, Content::Audio { .. }))
    }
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
        semitones: f32,
        /// Plays the file from its end to its beginning.
        #[serde(default)]
        reverse: bool,
        /// For this piece alone, before the effects of its track.
        #[serde(default)]
        effects: Vec<Effect>,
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

impl Content {
    /// A recording as it is. Its length in seconds is only needed for drawing.
    pub fn audio(path: PathBuf) -> Self {
        Self::Audio { path, seconds: 0.0, gain_db: 0.0, fade_in: 0.0, fade_out: 0.0, semitones: 0.0, reverse: false, effects: vec![] }
    }
}

impl Clip {
    pub fn end(&self) -> f64 {
        self.start + self.length
    }
    pub fn pattern(&self) -> Option<Id> {
        match self.content { Content::Pattern { pattern } => Some(pattern), _ => None }
    }
    pub fn effects(&self) -> &[Effect] {
        match &self.content { Content::Audio { effects, .. } => effects, _ => &[] }
    }
    pub fn effects_mut(&mut self) -> Option<&mut Vec<Effect>> {
        match &mut self.content { Content::Audio { effects, .. } => Some(effects), _ => None }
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
    /// Put together from small parts.
    Patch(crate::Patch),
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
            Self::Patch(p) => &p.name,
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

/// A remark about a place in the song, and the answers to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub id: Id,
    pub spot: Spot,
    pub thread: Vec<Remark>,
    #[serde(default)]
    pub done: bool,
}

/// What a comment is about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    /// The rows it covers. None means the whole song at that time.
    pub tracks: Vec<Id>,
    /// Set for notes in the piano roll. Beats then count from the start of the pattern.
    #[serde(default)]
    pub pattern: Option<Id>,
    pub from: f64,
    pub to: f64,
    /// Lowest and highest key, for notes in the piano roll.
    #[serde(default)]
    pub keys: Option<(u8, u8)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Remark {
    /// Name of the agent, or `None` for the person at the window.
    pub agent: Option<String>,
    pub text: String,
    /// Seconds since 1970.
    pub at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Target {
    TrackGain { track: Id },
    TrackPan { track: Id },
    LayerGain { layer: Id },
    SendGain { track: Id, to: Id },
    EffectMix { effect: Id },
    /// A plugin's parameter, on a track's instrument or an effect; values are 0 to 1.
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
        along(&self.points, beat)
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
    /// The master, then rows and shared tracks in the order they are shown.
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub layers: Vec<Layer>,
    pub patterns: Vec<Arc<Pattern>>,
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub comments: Vec<Comment>,
    #[serde(default)]
    pub automation: Vec<Automation>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Beats at which the music may be left for something else.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exits: Vec<f64>,
    /// Its sections in other orders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orders: Vec<Order>,
    /// Beats.
    pub loop_range: Option<(f64, f64)>,
    /// Ways to export this song.
    #[serde(default)]
    pub recipes: Vec<Recipe>,
    /// Who made the sounds in it, as far as someone wrote it down.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<crate::Origin>,
    /// The style sheet of its collection that it follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default)]
    pub scenes: Vec<Scene>,
    #[serde(default)]
    pub runs: Vec<Run>,
    /// Assistants do not change this song: they make proposals.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask: bool,
    /// Places with several alternatives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// How the song was at some time. Kept as files of their own beside it.
    #[serde(skip)]
    pub versions: Vec<Arc<Version>>,
    pub next_id: Id,
}

/// The song as it was at some time, under a name.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub id: Id,
    pub name: String,
    /// Seconds since 1970.
    pub at: u64,
    /// Has no versions itself.
    pub song: Arc<Project>,
}

/// The version of the song format written now.
pub const FORMAT: u32 = 2;

impl Default for Project {
    fn default() -> Self {
        let master = Track { id: MASTER, name: "Master".into(), color: Color(200, 200, 204), source: Source::Bus, gain_db: 0.0, pan: 0.0, mute: false, solo: false, effects: vec![], sends: vec![], output: None, layer: None, frozen: false };
        Self {
            format: FORMAT,
            name: "Untitled".into(),
            author: String::new(),
            notes: String::new(),
            tempo: vec![TempoPoint { beat: 0.0, bpm: 120.0 }],
            beats_per_bar: 4,
            key: None,
            tracks: vec![master],
            layers: vec![],
            recipes: vec![],
            origins: vec![], style: None, scenes: vec![], runs: vec![],
            patterns: vec![],
            clips: vec![],
            comments: vec![],
            automation: vec![],
            markers: vec![],
            exits: vec![],
            orders: vec![],
            ask: false,
            choices: vec![],
            versions: vec![],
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
    lookup!(track, track_mut, tracks, Track, "track");
    lookup!(clip, clip_mut, clips, Clip, "clip");
    lookup!(comment, comment_mut, comments, Comment, "comment");

    /// The tracks that things can be placed on, from top to bottom.
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &Track> {
        self.tracks.iter().filter(|t| !t.is_bus())
    }
    /// The sound of a track, if it plays notes.
    pub fn sound_mut(&mut self, track: Id) -> Result<&mut Instrument> {
        let t = self.track_mut(track)?;
        match &mut t.source {
            Source::Instrument(i) => Ok(Arc::make_mut(i)),
            _ => fail(format!("{} has no instrument", t.name)),
        }
    }

    pub fn pattern(&self, id: Id) -> Result<&Arc<Pattern>> {
        self.patterns.iter().find(|x| x.id == id).ok_or_else(|| crate::Error(format!("There is no pattern with id {id}")))
    }
    pub fn pattern_mut(&mut self, id: Id) -> Result<&mut Pattern> {
        match self.patterns.iter_mut().find(|x| x.id == id) {
            Some(x) => Ok(Arc::make_mut(x)),
            None => fail(format!("There is no pattern with id {id}")),
        }
    }
    /// All effects, on tracks and on single recordings.
    pub fn effects(&self) -> impl Iterator<Item = &Effect> {
        self.tracks.iter().flat_map(|t| &t.effects).chain(self.clips.iter().flat_map(|c| c.effects()))
    }
    pub fn effects_mut(&mut self) -> impl Iterator<Item = &mut Effect> {
        self.tracks.iter_mut().flat_map(|t| &mut t.effects).chain(self.clips.iter_mut().flat_map(|c| c.effects_mut().into_iter().flatten()))
    }
    /// The effects of a track, or of one recording.
    pub fn chain_mut(&mut self, owner: Id) -> Result<&mut Vec<Effect>> {
        if self.clips.iter().any(|c| c.id == owner) {
            return self.clip_mut(owner)?.effects_mut().ok_or_else(|| crate::Error("Only recordings have effects of their own. Put it on the track instead".into()));
        }
        Ok(&mut self.track_mut(owner)?.effects)
    }
    /// The chain an effect stands in.
    pub fn chain_with(&mut self, effect: Id) -> Result<&mut Vec<Effect>> {
        self.effect_mut(effect)?;
        let mut chains = self.tracks.iter_mut().map(|t| &mut t.effects).chain(self.clips.iter_mut().filter_map(|c| c.effects_mut()));
        Ok(chains.find(|l| l.iter().any(|e| e.id == effect)).expect("it was found above"))
    }
    pub fn remove_effect(&mut self, id: Id) -> Result<()> {
        self.chain_with(id)?.retain(|e| e.id != id);
        self.tidy();
        Ok(())
    }
    pub fn effect_mut(&mut self, id: Id) -> Result<&mut Effect> {
        self.effects_mut().find(|e| e.id == id).ok_or_else(|| crate::Error(format!("There is no effect with id {id}")))
    }

    pub fn new_id(&mut self) -> Id {
        self.next_id += 1;
        self.next_id - 1
    }

    fn color(&self, n: usize) -> Color {
        PALETTE[n % PALETTE.len()]
    }

    /// Adds a track. Shared ones go last, others below the last row.
    pub fn add_track(&mut self, name: &str, source: Source) -> Id {
        let (id, color) = (self.new_id(), self.color(self.tracks.len() - 1));
        let at = if source == Source::Bus { self.tracks.len() } else { self.tracks.iter().rposition(|t| !t.is_bus()).unwrap_or(0) + 1 };
        self.tracks.insert(at, Track { id, name: name.into(), color, source, gain_db: 0.0, pan: 0.0, mute: false, solo: false, effects: vec![], sends: vec![], output: Some(MASTER), layer: None, frozen: false });
        id
    }
    pub fn add_instrument(&mut self, name: &str, instrument: Instrument) -> Id {
        self.add_track(name, Source::Instrument(Arc::new(instrument)))
    }

    pub fn layer(&self, id: Id) -> Result<&Layer> {
        self.layers.iter().find(|l| l.id == id).ok_or_else(|| Error(format!("There is no layer {id}")))
    }
    pub fn layer_mut(&mut self, id: Id) -> Result<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id).ok_or_else(|| Error(format!("There is no layer {id}")))
    }
    pub fn add_layer(&mut self, name: &str) -> Id {
        // Not the colours that the first tracks have.
        let (id, color) = (self.new_id(), self.color(self.layers.len() * 3 + 4));
        self.layers.push(Layer { id, name: name.into(), color, gain_db: 0.0, mute: false, solo: false, needed: false });
        id
    }
    pub fn remove_layer(&mut self, id: Id) -> Result<()> {
        self.layer(id)?;
        self.layers.retain(|l| l.id != id);
        self.tidy();
        Ok(())
    }
    /// Puts a track into a layer, or into none.
    pub fn set_layer(&mut self, track: Id, layer: Option<Id>) -> Result<()> {
        if let Some(l) = layer { self.layer(l)?; }
        let t = self.track_mut(track)?;
        if t.is_bus() {
            return fail(format!("{} is shared: it belongs to every layer that sends sound to it", t.name));
        }
        t.layer = layer;
        Ok(())
    }

    /// Is this track silenced, by itself or through its layer? Says nothing about others being soloed.
    pub fn is_muted(&self, t: &Track) -> bool {
        t.mute || t.layer.and_then(|l| self.layer(l).ok()).is_some_and(|l| l.mute)
    }

    /// Is it soloed, by itself or through its layer?
    pub fn is_solo(&self, t: &Track) -> bool {
        t.solo || t.layer.and_then(|l| self.layer(l).ok()).is_some_and(|l| l.solo)
    }

    /// The song with nothing but these rows, and everything they pass through. Listening switches (solo, and the
    /// mute of layers) are off. The effects of the master stay only when wanted.
    pub fn only(&self, rows: &[Id], master: bool) -> Self {
        let mut p = self.clone();
        p.tracks.retain(|t| t.is_bus() || rows.contains(&t.id));
        p.tracks.iter_mut().for_each(|t| t.solo = false);
        p.layers.iter_mut().for_each(|l| (l.mute, l.solo) = (false, false));
        p.clips.retain(|c| rows.contains(&c.track));
        if let Some(m) = p.tracks.iter_mut().find(|t| t.id == MASTER && !master) { m.effects.clear() }
        // Shared tracks that nothing reaches would only cost time.
        loop {
            let used: Vec<Id> = p.tracks.iter().flat_map(|t| t.sends.iter().map(|s| s.to).chain(t.output)).chain([MASTER]).collect();
            let n = p.tracks.len();
            p.tracks.retain(|t| !t.is_bus() || used.contains(&t.id));
            if p.tracks.len() == n { break }
        }
        p.tidy();
        p
    }

    /// Sets the level of a track. A curve that moves the level goes along, so that it is heard.
    pub fn set_level(&mut self, track: Id, db: f32) -> Result<()> {
        let db = db.min(24.0);
        let by = db - std::mem::replace(&mut self.track_mut(track)?.gain_db, db);
        self.shift(Target::TrackGain { track }, by);
        Ok(())
    }
    /// The same for a layer.
    pub fn set_layer_level(&mut self, layer: Id, db: f32) -> Result<()> {
        let db = db.min(24.0);
        let by = db - std::mem::replace(&mut self.layer_mut(layer)?.gain_db, db);
        self.shift(Target::LayerGain { layer }, by);
        Ok(())
    }
    fn shift(&mut self, target: Target, by: f32) {
        if by.is_finite() { self.automation.iter_mut().filter(|a| a.target == target).flat_map(|a| &mut a.points).for_each(|p| p.1 += by) }
    }

    /// Gives a track another instrument. Its notes, level and effects stay.
    pub fn set_sound(&mut self, track: Id, instrument: Instrument) -> Result<()> {
        *self.sound_mut(track)? = instrument;
        self.automation.retain(|a| !matches!(a.target, Target::PluginParam { owner, .. } if owner == track));
        Ok(())
    }
    /// `to` counts from 0 among the rows, or among the shared tracks for one of those.
    pub fn move_track(&mut self, id: Id, to: usize) -> Result<()> {
        let bus = self.track(id)?.is_bus();
        if id == MASTER {
            return fail("The master track stays where it is");
        }
        let at = self.tracks.iter().position(|t| t.id == id).unwrap_or(0);
        let t = self.tracks.remove(at);
        let same: Vec<usize> = (1..self.tracks.len()).filter(|i| self.tracks[*i].is_bus() == bus).collect();
        let place = same.get(to).copied().or(same.last().map(|l| l + 1)).unwrap_or(if bus { self.tracks.len() } else { 1 });
        self.tracks.insert(place, t);
        Ok(())
    }

    /// To a track, or to a single recording.
    pub fn add_effect(&mut self, owner: Id, kind: EffectKind, at: Option<usize>) -> Result<Id> {
        let id = self.new_id();
        let effects = self.chain_mut(owner)?;
        let at = at.unwrap_or(effects.len()).min(effects.len());
        effects.insert(at, Effect { id, enabled: true, mix: 1.0, kind: Arc::new(kind) });
        Ok(id)
    }

    pub fn add_pattern(&mut self, name: &str, length: f64) -> Id {
        let id = self.new_id();
        self.patterns.push(Arc::new(Pattern { id, name: name.into(), length, notes: vec![], swell: vec![], theme: None }));
        id
    }
    /// `name`, or `name 2` and so on when that is taken.
    pub fn free_name(&self, name: &str) -> String {
        std::iter::once(name.to_owned()).chain((2..).map(|n| format!("{name} {n}"))).find(|n| !self.patterns.iter().any(|q| q.name == *n)).unwrap_or_default()
    }

    /// A second track beside the first, with the same sound, effects, curves and levels. With `parts`, everything placed on it too.
    pub fn copy_track(&mut self, id: Id, parts: bool) -> Result<Id> {
        if id == MASTER { return fail("There is only one master track") }
        let at = self.tracks.iter().position(|t| t.id == id).ok_or_else(|| Error(format!("There is no track {id}")))?;
        let mut t = self.tracks[at].clone();
        let mut ids = vec![];
        let new = self.new_id();
        (t.id, t.name, t.color) = (new, self.free_track_name(&t.name), self.color(self.tracks.len() - 1));
        for e in &mut t.effects { let n = self.new_id(); ids.push((e.id, n)); e.id = n; }
        self.tracks.insert(at + 1, t);
        for a in self.automation.clone() {
            let effect = |e: Id| ids.iter().find(|x| x.0 == e).map(|x| x.1);
            let target = match a.target {
                Target::TrackGain { track } if track == id => Target::TrackGain { track: new },
                Target::TrackPan { track } if track == id => Target::TrackPan { track: new },
                Target::SendGain { track, to } if track == id => Target::SendGain { track: new, to },
                Target::EffectMix { effect: e } => match effect(e) { Some(effect) => Target::EffectMix { effect }, None => continue },
                Target::PluginParam { owner, param } => match if owner == id { Some(new) } else { effect(owner) } { Some(owner) => Target::PluginParam { owner, param }, None => continue },
                _ => continue,
            };
            let id = self.new_id();
            self.automation.push(Automation { id, target, points: a.points });
        }
        if parts {
            let clips: Vec<Id> = self.clips.iter().filter(|c| c.track == id).map(|c| c.id).collect();
            for c in clips { let c = self.copy_clip(c)?; self.clip_mut(c)?.track = new; }
        }
        Ok(new)
    }

    /// The same for tracks.
    pub fn free_track_name(&self, name: &str) -> String {
        std::iter::once(name.to_owned()).chain((2..).map(|n| format!("{name} {n}"))).find(|n| !self.tracks.iter().any(|t| t.name == *n)).unwrap_or_default()
    }

    pub fn add_clip(&mut self, track: Id, start: f64, length: f64, content: Content) -> Result<Id> {
        if let Content::Pattern { pattern } = &content {
            self.pattern(*pattern)?;
        }
        self.fits(track, &content)?;
        let id = self.new_id();
        self.clips.push(Clip { id, track, start, length, offset: 0.0, mute: false, content });
        Ok(id)
    }
    /// Explains why something cannot be placed on a track.
    pub fn fits(&self, track: Id, content: &Content) -> Result<()> {
        let t = self.track(track)?;
        if t.takes(content) {
            return Ok(());
        }
        fail(match (&t.source, content) {
            (Source::Bus, _) => format!("{} only collects the sound of other tracks. Nothing can be placed on it", t.name),
            (_, Content::Pattern { .. }) => format!("{} plays recordings, not notes. Use a track with an instrument", t.name),
            _ => format!("{} plays notes. Put recordings on a track of their own", t.name),
        })
    }
    /// The same clip once more, with numbers of its own.
    pub fn copy_clip(&mut self, id: Id) -> Result<Id> {
        let mut c = self.clip(id)?.clone();
        c.id = self.new_id();
        for e in c.effects_mut().into_iter().flatten() {
            e.id = self.next_id;
            self.next_id += 1;
        }
        let id = c.id;
        self.clips.push(c);
        Ok(id)
    }
    /// Cuts a clip in two at a beat of the song. Gives back the second piece.
    pub fn cut_clip(&mut self, id: Id, beat: f64) -> Result<Id> {
        let c = self.clip(id)?;
        let first = beat - c.start;
        if !(first > 1e-6 && first < c.length - 1e-6) {
            return fail("The cut must lie inside the clip");
        }
        let new = self.copy_clip(id)?;
        for (id, tail) in [(id, false), (new, true)] {
            let c = self.clip_mut(id)?;
            if tail {
                (c.start, c.length, c.offset) = (beat, c.length - first, c.offset + first);
            } else {
                c.length = first;
            }
            // The sound goes on over the cut, so nothing fades there.
            if let Content::Audio { fade_in, fade_out, .. } = &mut c.content {
                if tail { *fade_in = 0.0 } else { *fade_out = 0.0 }
            }
        }
        Ok(new)
    }
    /// Removes clips, and patterns that were heard nowhere else.
    pub fn remove_clips(&mut self, ids: &[Id]) {
        let shown: Vec<Id> = self.clips.iter().filter(|c| ids.contains(&c.id)).filter_map(|c| c.pattern()).collect();
        self.clips.retain(|c| !ids.contains(&c.id));
        let gone: Vec<Id> = shown.into_iter().filter(|q| !self.is_used(*q)).collect();
        self.patterns.retain(|q| !gone.contains(&q.id));
        self.tidy();
    }

    /// Starts an empty thread.
    pub fn add_comment(&mut self, spot: Spot) -> Result<Id> {
        if !(spot.from >= 0.0 && spot.to > spot.from && spot.to.is_finite()) {
            return fail("A comment needs a stretch of time: `to` must come after `from`");
        }
        spot.tracks.iter().try_for_each(|t| self.track(*t).map(|_| ()))?;
        spot.pattern.map(|q| self.pattern(q).map(|_| ())).transpose()?;
        let id = self.new_id();
        self.comments.push(Comment { id, spot, thread: vec![], done: false });
        Ok(id)
    }
    /// Adds to a thread. A new word on something that was done opens it again.
    pub fn answer(&mut self, comment: Id, author: &crate::Author, text: &str) -> Result<()> {
        let agent = match author { crate::Author::User => None, crate::Author::Agent(n) => Some(n.to_string()) };
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let c = self.comment_mut(comment)?;
        c.done = false;
        c.thread.push(Remark { agent, text: text.trim().into(), at });
        Ok(())
    }

    pub fn remove_track(&mut self, id: Id) -> Result<()> {
        if id == MASTER {
            return fail("The master track cannot be removed");
        }
        let next = self.track(id)?.output.unwrap_or(MASTER);
        let clips: Vec<Id> = self.clips.iter().filter(|c| c.track == id).map(|c| c.id).collect();
        self.tracks.retain(|t| t.id != id);
        for t in &mut self.tracks {
            t.sends.retain(|s| s.to != id);
            if t.output == Some(id) {
                t.output = Some(next);
            }
        }
        self.remove_clips(&clips);
        Ok(())
    }

    pub fn remove_pattern(&mut self, id: Id) -> Result<()> {
        self.pattern(id)?;
        self.patterns.retain(|p| p.id != id);
        self.clips.retain(|c| c.pattern() != Some(id));
        self.tidy();
        Ok(())
    }

    /// Remembers the song as it is, under a name.
    pub fn keep_version(&mut self, name: &str) -> Id {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let song = Arc::new(Self { versions: vec![], ..self.clone() });
        let id = self.new_id();
        self.versions.push(Arc::new(Version { id, name: name.into(), at, song }));
        id
    }
    pub fn version(&self, id: Id) -> Result<&Arc<Version>> {
        self.versions.iter().find(|v| v.id == id).ok_or_else(|| Error(format!("There is no version {id}")))
    }
    /// Makes the song what it was. The versions stay.
    pub fn go_back(&mut self, id: Id) -> Result<()> {
        let song = self.version(id)?.song.clone();
        *self = Self { versions: std::mem::take(&mut self.versions), next_id: self.next_id.max(song.next_id), ask: self.ask, ..(*song).clone() };
        Ok(())
    }

    /// Drops automation and comments whose subject is gone.
    pub fn tidy(&mut self) {
        let tracks: Vec<Id> = self.tracks.iter().map(|t| t.id).collect();
        let effects: Vec<Id> = self.effects().map(|e| e.id).collect();
        let layers: Vec<Id> = self.layers.iter().map(|l| l.id).collect();
        for t in &mut self.tracks {
            if t.is_bus() || t.layer.is_some_and(|l| !layers.contains(&l)) { t.layer = None }
        }
        self.automation.retain(|a| match a.target {
            Target::TrackGain { track } | Target::TrackPan { track } => tracks.contains(&track),
            Target::LayerGain { layer } => layers.contains(&layer),
            Target::SendGain { track, to } => tracks.contains(&track) && tracks.contains(&to),
            Target::EffectMix { effect } => effects.contains(&effect),
            Target::PluginParam { owner, .. } => tracks.contains(&owner) || effects.contains(&owner),
        });
        self.scenes.iter_mut().for_each(|s| s.levels.retain(|l| layers.contains(&l.layer)));
        let scenes: Vec<Id> = self.scenes.iter().map(|s| s.id).collect();
        self.runs.iter_mut().for_each(|r| r.passages.retain(|x| scenes.contains(&x.scene)));
        let patterns: Vec<Id> = self.patterns.iter().map(|q| q.id).collect();
        for c in &mut self.choices {
            c.tracks.retain(|t| tracks.contains(t));
            for o in &mut c.options { o.clips.retain(|x| c.tracks.contains(&x.track) && x.pattern().is_none_or(|q| patterns.contains(&q))) }
        }
        self.choices.retain(|c| !c.tracks.is_empty());
        self.comments.retain_mut(|c| {
            let all = c.spot.tracks.is_empty();
            c.spot.tracks.retain(|t| tracks.contains(t));
            all && c.spot.pattern.is_none() || !c.spot.tracks.is_empty() && c.spot.pattern.is_none() || c.spot.pattern.is_some_and(|q| patterns.contains(&q))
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
            if let Ok(t) = self.track(id) {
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
