//! Instruments and effects put together from small parts, with formulas between them.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use crate::formula::Formula;
use crate::formula::Tree;
use crate::{Envelope, Result, Wave, extension, fail};

/// A sound of one's own. Each part has a name, and formulas use what it gives: `tone * env * velocity`.
///
/// Formulas know, for instruments, `hz`, `pitch`, `velocity` (0 to 1) and `gate` (1 while the key is held);
/// for effects `left`, `right` and `input` (both together); for all `beat`, `bpm`, `time` (seconds) and the names of knobs.
/// Parts with two sides also give `name.left` and `name.right`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Patch {
    pub name: String,
    /// Notes that sound at once.
    pub voices: u8,
    pub knobs: Vec<Knob>,
    pub parts: Vec<Part>,
    /// What is heard, or only on the left when `right` is given too.
    pub out: Formula,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<Formula>,
    /// The place it is played in. All notes share it. Only for instruments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<Room>,
    /// What it is good for.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Where nodes stand in the editor, by their names. What is not listed finds a place by itself.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<String, [f32; 2]>,
}

/// A room around an instrument: how much of it is heard, how long it rings and how dull it is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Room {
    /// 0 to 1.
    pub amount: f32,
    pub seconds: f32,
    /// 0 to 1: from bare stone to heavy curtains.
    pub soft: f32,
}
impl Default for Room {
    fn default() -> Self {
        Self { amount: 0.25, seconds: 1.0, soft: 0.45 }
    }
}
impl Room {
    pub fn fit(self) -> Self {
        let ok = |x: f32, low, high, or: f32| if x.is_finite() { x.clamp(low, high) } else { or };
        Self { amount: ok(self.amount, 0.0, 1.0, 0.0), seconds: ok(self.seconds, 0.1, 12.0, 1.0), soft: ok(self.soft, 0.0, 1.0, 0.45) }
    }
}

impl Patch {
    /// The recordings it uses.
    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        self.parts.iter().filter_map(|p| p.kind.file()).filter(|f| !f.as_os_str().is_empty())
    }
    pub fn files_mut(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        self.parts.iter_mut().filter_map(|p| p.kind.file_mut()).filter(|f| !f.as_os_str().is_empty())
    }
}

impl Default for Patch {
    fn default() -> Self {
        Self { name: "Patch".into(), voices: 12, knobs: vec![], parts: vec![], out: Formula::Number(0.0), right: None, room: None, about: String::new(), tags: vec![], places: BTreeMap::new() }
    }
}

/// A value to change while it sounds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Knob {
    pub name: String,
    pub value: f32,
    #[serde(default)]
    pub low: f32,
    #[serde(default = "one")]
    pub high: f32,
}

fn one() -> f32 { 1.0 }
fn many() -> u8 { 7 }
fn n(x: f32) -> Formula { Formula::Number(x) }
fn f_one() -> Formula { n(1.0) }
fn f_zero() -> Formula { n(0.0) }
fn f_three() -> Formula { n(3.0) }
fn f_half() -> Formula { n(0.5) }
fn f_spread() -> Formula { n(18.0) }
fn f_ring() -> Formula { n(3.0) }
fn f_size() -> Formula { n(0.12) }
fn f_many() -> Formula { n(24.0) }
fn f_few() -> Formula { n(0.2) }
fn f_cut() -> Formula { n(900.0) }
fn f_bite() -> Formula { n(0.4) }
fn f_strong() -> Formula { n(0.7) }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Written")]
pub struct Part {
    pub name: String,
    #[serde(flatten)]
    pub kind: PartKind,
}

/// A part as it stands in a file.
#[derive(Deserialize)]
struct Written {
    name: String,
    #[serde(flatten)]
    kind: PartKind,
}
impl From<Written> for Part {
    fn from(w: Written) -> Self {
        let kind = match w.kind {
            // It was an extension once.
            PartKind::Extension { extension, mut inputs } if extension == "ladder" => {
                let mut take = |name: &str, or: Formula| inputs.remove(name).unwrap_or(or);
                PartKind::Ladder { input: take("input", n(0.0)), cut: take("cut", f_cut()), resonance: take("resonance", f_bite()), drive: take("drive", n(1.0)) }
            }
            k => k,
        };
        Self { name: w.name, kind }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pass {
    #[default]
    Low,
    High,
    Band,
}

/// An envelope whose times may depend on the note, such as a softer beginning when it is played softly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Times {
    pub attack: Formula,
    pub decay: Formula,
    pub sustain: Formula,
    pub release: Formula,
}
impl Default for Times {
    fn default() -> Self { Envelope::default().into() }
}
impl From<Envelope> for Times {
    fn from(e: Envelope) -> Self { Self { attack: n(e.attack), decay: n(e.decay), sustain: n(e.sustain), release: n(e.release) } }
}

/// What a `table` moves through.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Table {
    /// One of [`TABLES`].
    Named(String),
    /// Waves of one's own, each as the strengths of its overtones.
    Waves(Vec<Vec<f32>>),
}
/// Ready-made rows of waves.
pub const TABLES: [&str; 6] = ["bright", "organ", "voice", "glass", "reed", "hollow"];

/// Which instrument's wood a `body` is.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wood {
    #[default]
    Violin,
    Cello,
    Guitar,
    /// A long hollow board, as of a koto.
    Koto,
    Harp,
    /// Skin over a small frame or bowl, as of a shamisen or erhu.
    Skin,
}

/// What rings in a `metal`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metal {
    #[default]
    Bar,
    Bell,
    Bowl,
    Plate,
    Gong,
    /// A bar cut so that its overtones fit, as in a marimba or vibraphone.
    Tuned,
    /// The same as in a xylophone.
    Xylo,
    Drum,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pipe {
    /// Open at both ends, blown across: flutes.
    #[default]
    Open,
    /// Closed at one end, with a reed: clarinets. Only every second overtone.
    Closed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "part", rename_all = "snake_case")]
pub enum PartKind {
    /// -1 to 1, `hz` times a second. `turn` moves its place, in whole turns.
    Wave { shape: Wave, hz: Formula, #[serde(default)] turn: Formula },
    Noise,
    /// A new random value from -1 to 1, `hz` times a second. With 0 it is another one for each note.
    Random { hz: Formula },
    /// 0 to 1, begins with each note. Times in seconds.
    Envelope(Times),
    /// `resonance` from 0 to 1.
    Filter { #[serde(default)] shape: Pass, input: Formula, hz: Formula, #[serde(default)] resonance: Formula },
    /// The filter of the first synthesizers: warm and steep. Above a `resonance` of 1 it whistles by itself; `drive` pushes it.
    Ladder { input: Formula, #[serde(default = "f_cut")] cut: Formula, #[serde(default = "f_bite")] resonance: Formula, #[serde(default = "f_one")] drive: Formula },
    /// `feedback` brings back what comes out, `damping` (0 to 1) makes that darker each time. `longest` is the most `seconds` can be.
    /// With `seconds` of `1 / hz` and much feedback it is a string.
    Delay { input: Formula, seconds: Formula, #[serde(default)] feedback: Formula, #[serde(default)] damping: Formula, #[serde(default = "one")] longest: f32 },
    /// Follows `input` with a delay of about `seconds`.
    Slow { input: Formula, seconds: Formula },
    /// How loud `input` is. Times in seconds.
    Level { input: Formula, attack: f32, release: f32 },
    /// A name for a calculation.
    Value { value: Formula },
    /// Many waves at once, up to `spread` hundredths of a semitone apart, from left to right by `width`.
    Stack { shape: Wave, hz: Formula, #[serde(default = "many")] voices: u8, #[serde(default = "f_spread")] spread: Formula, #[serde(default = "f_one")] width: Formula },
    /// A wave that changes its colour: `place` (0 to 1) moves through a row of waves, or through those in a recording
    /// that holds one after the other, 2048 samples each.
    Table { #[serde(default = "bright")] table: Table, #[serde(default, skip_serializing_if = "Option::is_none")] file: Option<PathBuf>, hz: Formula, #[serde(default)] place: Formula },
    /// Plays a recording once. `speed` 1 is as recorded: with `hz / note(60)` it follows the keys if it was recorded at C4.
    Recording { file: PathBuf, #[serde(default = "f_one")] speed: Formula, #[serde(default)] begin: f32, #[serde(default)] again: bool },
    /// A real instrument from recordings of all its notes: `set` is one that comes with Kanade or was fetched, such as "violin".
    /// `strength` (0 to 1) chooses how hard it was played when recorded. It does not make it louder.
    Played { set: String, #[serde(default = "f_hz")] hz: Formula, #[serde(default = "f_velocity")] strength: Formula },
    /// A cloud of tiny pieces from a recording, each `size` seconds long, `many` a second, cut out around `place` (0 to 1).
    Grains { file: PathBuf, place: Formula, #[serde(default = "f_one")] speed: Formula, #[serde(default = "f_size")] size: Formula, #[serde(default = "f_many")] many: Formula, #[serde(default = "f_few")] scatter: Formula, #[serde(default = "f_one")] width: Formula },
    /// A string that `input` sets in motion: a short noise plucks it. `ring` in seconds, `bright` and `stiff` from 0 to 1.
    String { input: Formula, hz: Formula, #[serde(default = "f_ring")] ring: Formula, #[serde(default = "f_half")] bright: Formula, #[serde(default)] stiff: Formula, #[serde(default)] at: Formula },
    /// A string under a bow. `speed` is how fast the bow moves, `force` how hard it presses, both 0 to 1.
    Bow { hz: Formula, speed: Formula, #[serde(default = "f_half")] force: Formula, #[serde(default = "f_half")] bright: Formula },
    /// A pipe with air blown into it. `breath` from 0 to 1, `air` is how much of the breath is heard.
    Pipe { #[serde(default)] shape: Pipe, hz: Formula, breath: Formula, #[serde(default = "f_half")] bright: Formula, #[serde(default = "f_few")] air: Formula },
    /// Metal, glass or skin that `input` strikes. `ring` in seconds.
    Metal { #[serde(default)] shape: Metal, input: Formula, hz: Formula, #[serde(default = "f_ring")] ring: Formula, #[serde(default = "f_half")] bright: Formula },
    /// Colours `input` like a mouth. `place` goes from a (0) over e, i and o to u (4), `size` 1 is a grown voice.
    /// The wood behind a string: many resonances that stay where they are, whatever is played. `size` 2 is twice as large.
    Body { #[serde(default)] shape: Wood, input: Formula, #[serde(default = "f_one")] size: Formula },
    /// Louder or quieter by dB around 150, 400, 1000, 2500 and 7000 Hz.
    Tone { input: Formula, #[serde(default = "f_zero")] deep: Formula, #[serde(default = "f_zero")] warm: Formula, #[serde(default = "f_zero")] middle: Formula, #[serde(default = "f_zero")] clear: Formula, #[serde(default = "f_zero")] air: Formula },
    /// Wanders between -1 and 1, to a new place about `hz` times a second.
    Drift { #[serde(default = "f_three")] hz: Formula },
    Vowel { input: Formula, #[serde(default)] place: Formula, #[serde(default = "f_one")] size: Formula },
    /// Sound maths from an extension.
    Extension { extension: String, #[serde(default)] inputs: BTreeMap<String, Formula> },
}

fn f_hz() -> Formula { "hz".into() }
fn f_velocity() -> Formula { "velocity".into() }
fn bright() -> Table { Table::Named("bright".into()) }

/// What a value is, to show and turn it sensibly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit { Sound, Hz, Seconds, Share, Plain }

/// A place where something can be connected.
#[derive(Debug, Clone, PartialEq)]
pub struct Socket {
    pub name: Cow<'static, str>,
    pub about: Cow<'static, str>,
    pub unit: Unit,
    /// What it is when nothing is connected.
    pub empty: f32,
    pub low: f32,
    pub high: f32,
}

fn socket(name: &'static str, unit: Unit, empty: f32, low: f32, high: f32, about: &'static str) -> Socket {
    Socket { name: name.into(), about: about.into(), unit, empty, low, high }
}

/// A kind of part, for menus and the documentation.
pub struct Sort {
    pub key: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub about: &'static str,
}
const fn sort(key: &'static str, group: &'static str, title: &'static str, about: &'static str) -> Sort { Sort { key, group, title, about } }

/// Every kind of part but those of extensions.
pub const SORTS: [Sort; 25] = [
    sort("wave", "Tones", "Wave", "A plain tone: sine, triangle, saw or square"),
    sort("stack", "Tones", "Stack of waves", "Many waves at once, slightly apart. Wide and rich"),
    sort("table", "Tones", "Changing wave", "A tone whose colour moves through a row of waves"),
    sort("noise", "Tones", "Noise", "Hiss, for breath, wind, drums and plucks"),
    sort("string", "Things that sound", "String", "A string to pluck or strike, calculated as in nature"),
    sort("bow", "Things that sound", "Bowed string", "A string under a bow"),
    sort("pipe", "Things that sound", "Pipe", "A flute or a clarinet that is blown"),
    sort("metal", "Things that sound", "Metal and skin", "Bars, bells, bowls, plates, gongs and drums to strike"),
    sort("played", "Recordings", "Real instrument", "An instrument that was recorded note by note, such as a violin or a flute"),
    sort("recording", "Recordings", "Recording", "Plays a sound file with each note"),
    sort("grains", "Recordings", "Grains", "A cloud of tiny pieces cut from a sound file"),
    sort("filter", "Change a sound", "Filter", "Keeps the low, high or middle part of a sound"),
    sort("ladder", "Change a sound", "Warm filter", "The steep, warm filter of the first synthesizers. It whistles when turned up"),
    sort("body", "Change a sound", "Wooden body", "The wood or skin that makes a string sound like a violin, a cello, a guitar, a koto or a harp"),
    sort("tone", "Change a sound", "Tone balance", "More or less of the deep, warm, middle, clear and airy parts of a sound"),
    sort("vowel", "Change a sound", "Vowel", "Colours a sound like a mouth: a, e, i, o, u"),
    sort("delay", "Change a sound", "Echo", "Brings a sound back later, again and again"),
    sort("envelope", "Movement", "Envelope", "How something begins, holds and ends with each note"),
    sort("random", "Movement", "Random", "A new value now and then, or another one for each note"),
    sort("drift", "Movement", "Drift", "Wanders without a plan and without jumps, as a hand or breath does"),
    sort("slow", "Movement", "Slow", "Follows something smoothly, without jumps"),
    sort("level", "Movement", "Loudness", "How loud something is, to steer something else"),
    sort("value", "Calculate", "Formula", "Any calculation with what the other nodes give"),
    sort("knob", "Calculate", "Knob", "A value to turn while it plays, by you, by curves or by an assistant"),
    sort("extension", "Extensions", "Extension", "Sound maths from a WebAssembly file"),
];

impl PartKind {
    /// A new part of this kind, ready to be heard. Not for knobs and extensions.
    pub fn new(key: &str) -> Option<Self> {
        use PartKind as K;
        let hz = || Formula::Text("hz".into());
        Some(match key {
            "wave" => K::Wave { shape: Wave::Sine, hz: hz(), turn: n(0.0) },
            "noise" => K::Noise,
            "random" => K::Random { hz: n(4.0) },
            "envelope" => K::Envelope(Envelope { attack: 0.01, decay: 0.4, sustain: 0.6, release: 0.3 }.into()),
            "filter" => K::Filter { shape: Pass::Low, input: n(0.0), hz: n(1200.0), resonance: n(0.2) },
            "ladder" => K::Ladder { input: n(0.0), cut: f_cut(), resonance: f_bite(), drive: n(1.0) },
            "delay" => K::Delay { input: n(0.0), seconds: n(0.3), feedback: n(0.4), damping: n(0.2), longest: 1.0 },
            "slow" => K::Slow { input: n(0.0), seconds: n(0.1) },
            "level" => K::Level { input: n(0.0), attack: 0.01, release: 0.2 },
            "value" => K::Value { value: n(0.0) },
            "stack" => K::Stack { shape: Wave::Saw, hz: hz(), voices: many(), spread: f_spread(), width: n(1.0) },
            "table" => K::Table { table: bright(), file: None, hz: hz(), place: n(0.3) },
            "recording" => K::Recording { file: PathBuf::new(), speed: "hz / note(60)".into(), begin: 0.0, again: false },
            "played" => K::Played { set: "violin".into(), hz: hz(), strength: f_velocity() },
            "grains" => K::Grains { file: PathBuf::new(), place: n(0.3), speed: "hz / note(60)".into(), size: f_size(), many: f_many(), scatter: f_few(), width: n(1.0) },
            "string" => K::String { input: n(0.0), hz: hz(), ring: f_ring(), bright: f_half(), stiff: n(0.0), at: n(0.0) },
            "bow" => K::Bow { hz: hz(), speed: f_strong(), force: f_half(), bright: f_half() },
            "pipe" => K::Pipe { shape: Pipe::Open, hz: hz(), breath: f_strong(), bright: f_half(), air: f_few() },
            "metal" => K::Metal { shape: Metal::Bar, input: n(0.0), hz: hz(), ring: f_ring(), bright: f_half() },
            "body" => K::Body { shape: Wood::Violin, input: n(0.0), size: n(1.0) },
            "tone" => K::Tone { input: n(0.0), deep: n(0.0), warm: n(0.0), middle: n(0.0), clear: n(0.0), air: n(0.0) },
            "drift" => K::Drift { hz: n(3.0) },
            "vowel" => K::Vowel { input: n(0.0), place: n(0.0), size: n(1.0) },
            _ => return None,
        })
    }
    /// Its name in [`SORTS`] and in files.
    pub fn key(&self) -> &'static str {
        use PartKind as K;
        match self {
            K::Wave { .. } => "wave", K::Noise => "noise", K::Random { .. } => "random", K::Envelope(_) => "envelope", K::Filter { .. } => "filter", K::Ladder { .. } => "ladder", K::Delay { .. } => "delay",
            K::Slow { .. } => "slow", K::Level { .. } => "level", K::Value { .. } => "value", K::Stack { .. } => "stack", K::Table { .. } => "table", K::Recording { .. } => "recording", K::Played { .. } => "played",
            K::Grains { .. } => "grains", K::String { .. } => "string", K::Bow { .. } => "bow", K::Pipe { .. } => "pipe", K::Metal { .. } => "metal", K::Body { .. } => "body", K::Tone { .. } => "tone", K::Drift { .. } => "drift", K::Vowel { .. } => "vowel", K::Extension { .. } => "extension",
        }
    }
    /// Does it give a left and a right side?
    pub fn stereo(&self) -> bool {
        match self {
            Self::Stack { .. } | Self::Recording { .. } | Self::Played { .. } | Self::Grains { .. } => true,
            Self::Extension { extension, .. } => extension::find_node(extension).is_some_and(|e| e.about.stereo),
            _ => false,
        }
    }
    pub fn file(&self) -> Option<&PathBuf> {
        match self { Self::Recording { file, .. } | Self::Grains { file, .. } => Some(file), Self::Table { file, .. } => file.as_ref(), _ => None }
    }
    /// The recorded instrument it plays, by name.
    pub fn set(&self) -> Option<&str> {
        if let Self::Played { set, .. } = self { Some(set) } else { None }
    }
    pub fn file_mut(&mut self) -> Option<&mut PathBuf> {
        match self { Self::Recording { file, .. } | Self::Grains { file, .. } => Some(file), Self::Table { file, .. } => file.as_mut(), _ => None }
    }
    /// What can be connected, in the order the engine takes it.
    pub fn sockets(&self) -> Vec<Socket> {
        use PartKind as K;
        use Unit::*;
        let sound = |about| socket("input", Sound, 0.0, -1.0, 1.0, about);
        let hz = |about| socket("hz", Hz, 220.0, 0.05, 20000.0, about);
        let bright = |about| socket("bright", Share, 0.5, 0.0, 1.0, about);
        let ring = || socket("ring", Seconds, 3.0, 0.02, 20.0, "How long it sounds, in seconds");
        match self {
            K::Noise => vec![],
            K::Envelope(_) => vec![socket("attack", Seconds, 0.002, 0.0, 10.0, "How long it rises. A calculation such as 0.1 - velocity * 0.08 makes soft notes begin softly"), socket("decay", Seconds, 0.1, 0.0, 10.0, "How long it sinks after that"), socket("sustain", Share, 1.0, 0.0, 1.0, "Where it stays while the key is down"), socket("release", Seconds, 0.15, 0.0, 10.0, "How long it fades once the key is let go")],
            K::Wave { .. } => vec![hz("How often it swings in a second: its pitch, or its pace"), socket("turn", Plain, 0.0, -1.0, 1.0, "Moves its place, in whole turns. With another wave it gives bell-like sounds")],
            K::Random { .. } => vec![hz("New values in a second. 0 gives each note its own")],
            K::Filter { .. } => vec![sound("The sound to change"), hz("Where it cuts, in Hz"), socket("resonance", Share, 0.0, 0.0, 1.0, "How much it whistles at the cut")],
            K::Ladder { .. } => vec![sound("The sound to change"), socket("cut", Hz, 900.0, 20.0, 18000.0, "Where it cuts, in Hz"), socket("resonance", Share, 0.4, 0.0, 1.2, "How much it whistles at the cut. Above 1 it does so by itself"), socket("drive", Plain, 1.0, 0.1, 8.0, "How hard it is pushed: warmer and rougher")],
            K::Delay { longest, .. } => vec![sound("The sound to bring back"), socket("seconds", Seconds, 0.3, 0.0001, *longest, "How much later"), socket("feedback", Share, 0.0, -1.0, 1.0, "How much of it goes round again"), socket("damping", Share, 0.0, 0.0, 1.0, "How much darker it gets with each round")],
            K::Slow { .. } => vec![socket("input", Plain, 0.0, -1.0, 1.0, "What to follow"), socket("seconds", Seconds, 0.1, 0.001, 10.0, "How long it takes")],
            K::Level { .. } => vec![sound("What to listen to")],
            K::Value { .. } => vec![socket("value", Plain, 0.0, -1.0, 1.0, "The calculation")],
            K::Stack { .. } => vec![hz("The pitch"), socket("spread", Plain, 18.0, 0.0, 100.0, "How far the waves lie apart, in hundredths of a semitone"), socket("width", Share, 1.0, 0.0, 1.0, "From the middle to far left and right")],
            K::Table { .. } => vec![hz("The pitch"), socket("place", Share, 0.0, 0.0, 1.0, "Which wave: 0 is the first, 1 the last")],
            K::Recording { .. } => vec![socket("speed", Plain, 1.0, 0.0, 4.0, "1 is as recorded, 2 an octave higher")],
            K::Played { .. } => vec![hz("The pitch"), socket("strength", Share, 0.7, 0.0, 1.0, "How hard it was played when recorded: from soft to strong. This is its tone, not how loud it is")],
            K::Grains { .. } => vec![socket("place", Share, 0.0, 0.0, 1.0, "Where in the recording: 0 is its beginning, 1 its end"), socket("speed", Plain, 1.0, 0.0, 4.0, "The pitch: 1 is as recorded, 2 an octave higher"), socket("size", Seconds, 0.12, 0.005, 1.0, "How long a piece is"), socket("many", Plain, 24.0, 0.5, 200.0, "Pieces in a second"), socket("scatter", Share, 0.2, 0.0, 1.0, "How far from `place` they may be cut"), socket("width", Share, 1.0, 0.0, 1.0, "From the middle to far left and right")],
            K::String { .. } => vec![sound("What sets it in motion, such as a short noise"), hz("The pitch"), ring(), bright("From dull to clear"), socket("stiff", Share, 0.0, 0.0, 1.0, "From a gut string to a piano wire"), socket("at", Share, 0.0, 0.0, 0.5, "Where it is plucked: 0.5 in the middle, round and hollow; 0.1 near the end, thin and bright. Overtones with a node there stay silent. 0 leaves all of them")],
            K::Bow { .. } => vec![hz("The pitch"), socket("speed", Share, 0.0, 0.0, 1.0, "How fast the bow moves: its loudness"), socket("force", Share, 0.5, 0.0, 1.0, "How hard it presses: from airy to rough"), bright("From dull to clear")],
            K::Pipe { .. } => vec![hz("The pitch"), socket("breath", Share, 0.0, 0.0, 1.0, "How strongly it is blown"), bright("From dull to clear"), socket("air", Share, 0.2, 0.0, 1.0, "How much of the breath is heard")],
            K::Metal { .. } => vec![sound("What strikes it, such as a short noise or a click"), hz("The pitch"), ring(), bright("From dull to clear")],
            K::Body { .. } => vec![sound("The string, or several of them"), socket("size", Plain, 1.0, 0.5, 2.0, "Below 1 a smaller instrument, above 1 a larger one")],
            K::Tone { .. } => {
                let db = |name, about| socket(name, Plain, 0.0, -24.0, 24.0, about);
                vec![sound("The sound to change"), db("deep", "Below 200 Hz, in dB"), db("warm", "Around 400 Hz, in dB"), db("middle", "Around 1000 Hz, in dB. Too much sounds nasal"), db("clear", "Around 2500 Hz, in dB. Too much sounds sharp"), db("air", "Above 6000 Hz, in dB")]
            }
            K::Drift { .. } => vec![socket("hz", Hz, 3.0, 0.05, 40.0, "How often it turns somewhere else, each second")],
            K::Vowel { .. } => vec![sound("The sound to colour. Rich ones suit best"), socket("place", Plain, 0.0, 0.0, 4.0, "a is 0, e 1, i 2, o 3, u 4, and everything between"), socket("size", Plain, 1.0, 0.5, 2.0, "Below 1 a giant, above 1 a child")],
            K::Extension { extension, inputs } => match extension::find_node(extension) {
                Some(e) => e.about.inputs.iter().map(|i| Socket { name: i.name.clone().into(), about: i.about.clone().into(), unit: match i.name.as_str() { "input" => Sound, "hz" => Hz, _ => Plain }, empty: i.value, low: i.low, high: i.high }).collect(),
                None => inputs.keys().take(extension::INPUTS).map(|k| Socket { name: k.clone().into(), about: "".into(), unit: Plain, empty: 0.0, low: -1.0, high: 1.0 }).collect(),
            },
        }
    }
    /// Its formulas with their names, in the same order. Those of an extension may be missing.
    fn all_mut(&mut self) -> Vec<(&'static str, &mut Formula)> {
        use PartKind as K;
        match self {
            K::Noise | K::Extension { .. } => vec![],
            K::Envelope(e) => vec![("attack", &mut e.attack), ("decay", &mut e.decay), ("sustain", &mut e.sustain), ("release", &mut e.release)],
            K::Wave { hz, turn, .. } => vec![("hz", hz), ("turn", turn)],
            K::Random { hz } => vec![("hz", hz)],
            K::Filter { input, hz, resonance, .. } => vec![("input", input), ("hz", hz), ("resonance", resonance)],
            K::Ladder { input, cut, resonance, drive } => vec![("input", input), ("cut", cut), ("resonance", resonance), ("drive", drive)],
            K::Delay { input, seconds, feedback, damping, .. } => vec![("input", input), ("seconds", seconds), ("feedback", feedback), ("damping", damping)],
            K::Slow { input, seconds } => vec![("input", input), ("seconds", seconds)],
            K::Level { input, .. } => vec![("input", input)],
            K::Value { value } => vec![("value", value)],
            K::Stack { hz, spread, width, .. } => vec![("hz", hz), ("spread", spread), ("width", width)],
            K::Table { hz, place, .. } => vec![("hz", hz), ("place", place)],
            K::Recording { speed, .. } => vec![("speed", speed)],
            K::Played { hz, strength, .. } => vec![("hz", hz), ("strength", strength)],
            K::Grains { place, speed, size, many, scatter, width, .. } => vec![("place", place), ("speed", speed), ("size", size), ("many", many), ("scatter", scatter), ("width", width)],
            K::String { input, hz, ring, bright, stiff, at } => vec![("input", input), ("hz", hz), ("ring", ring), ("bright", bright), ("stiff", stiff), ("at", at)],
            K::Bow { hz, speed, force, bright } => vec![("hz", hz), ("speed", speed), ("force", force), ("bright", bright)],
            K::Pipe { hz, breath, bright, air, .. } => vec![("hz", hz), ("breath", breath), ("bright", bright), ("air", air)],
            K::Metal { input, hz, ring, bright, .. } => vec![("input", input), ("hz", hz), ("ring", ring), ("bright", bright)],
            K::Body { input, size, .. } => vec![("input", input), ("size", size)],
            K::Tone { input, deep, warm, middle, clear, air } => vec![("input", input), ("deep", deep), ("warm", warm), ("middle", middle), ("clear", clear), ("air", air)],
            K::Drift { hz } => vec![("hz", hz)],
            K::Vowel { input, place, size } => vec![("input", input), ("place", place), ("size", size)],
        }
    }
    pub fn input_mut(&mut self, name: &str) -> Option<&mut Formula> {
        if let Self::Extension { extension, inputs } = self {
            if !inputs.contains_key(name) {
                let start = extension::find_node(extension)?.about.inputs.iter().find(|i| i.name == name)?.value;
                inputs.insert(name.to_owned(), n(start));
            }
            return inputs.get_mut(name);
        }
        self.all_mut().into_iter().find(|x| x.0 == name).map(|x| x.1)
    }
    pub fn input(&self, name: &str) -> Option<Formula> {
        self.clone().input_mut(name).cloned()
    }
    /// Runs `f` on every formula.
    pub fn each(&mut self, mut f: impl FnMut(&str, &mut Formula)) {
        if let Self::Extension { inputs, .. } = self { return inputs.iter_mut().for_each(|(k, v)| f(k, v)) }
        self.all_mut().into_iter().for_each(|(k, v)| f(k, v))
    }
}

/// What formulas know without being told, by place in the registers.
pub const KNOWN: [&str; 10] = ["hz", "pitch", "velocity", "gate", "left", "right", "input", "beat", "bpm", "time"];
/// Knobs come after them.
pub const KNOBS: usize = KNOWN.len();
pub const MOST_KNOBS: usize = 24;
pub const MOST_PARTS: usize = 64;
const MOST_STEPS: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum One {
    Minus, Sin, Cos, Tanh, Abs, Sqrt, Floor, Fract,
    /// dB to a factor.
    Db,
    /// Two to the power of it.
    Up,
    /// MIDI key to Hz.
    Note,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Two { Add, Sub, Mul, Div, Pow, Min, Max, Less, More }

/// One step of the finished calculation. Numbers are places in the registers.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    One(One, usize, usize),
    Two(Two, usize, usize, usize),
    /// Part number, what goes in, where it goes. Parts with two sides fill three registers: both together, left, right.
    Part(usize, [usize; extension::INPUTS], usize),
}

/// A patch, ready to be calculated from top to bottom.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub steps: Vec<Step>,
    pub registers: usize,
    /// Registers that never change.
    pub fixed: Vec<(usize, f32)>,
    pub out: [usize; 2],
    /// Where each part puts what it gives.
    pub parts: Vec<usize>,
    /// How many of the steps are heard. Those behind them belong to parts that nothing uses, and are only there to be looked at.
    pub heard: usize,
}

impl Program {
    /// Which parts are heard.
    pub fn used(&self) -> impl Iterator<Item = usize> {
        self.steps[..self.heard].iter().filter_map(|s| if let Step::Part(i, ..) = s { Some(*i) } else { None })
    }
}

impl One {
    fn of(self, x: f32) -> f32 {
        match self {
            Self::Minus => -x, Self::Sin => x.sin(), Self::Cos => x.cos(), Self::Tanh => x.tanh(), Self::Abs => x.abs(), Self::Sqrt => x.max(0.0).sqrt(), Self::Floor => x.floor(), Self::Fract => x - x.floor(),
            Self::Db => 10f32.powf(x / 20.0), Self::Up => 2f32.powf(x), Self::Note => 440.0 * 2f32.powf((x - 69.0) / 12.0),
        }
    }
}
impl Two {
    fn of(self, x: f32, y: f32) -> f32 {
        match self {
            Self::Add => x + y, Self::Sub => x - y, Self::Mul => x * y, Self::Div => if y.abs() < 1e-9 { 0.0 } else { x / y }, Self::Pow => x.powf(y),
            Self::Min => x.min(y), Self::Max => x.max(y), Self::Less => (x < y) as u8 as f32, Self::More => (x > y) as u8 as f32,
        }
    }
}

struct Maker<'a> {
    patch: &'a Patch,
    program: Program,
    /// 0 not looked at yet, 1 being worked on, 2 done.
    state: Vec<(u8, usize)>,
    effect: bool,
}

impl Patch {
    /// Checks everything and puts the calculation in order.
    pub fn program(&self, effect: bool) -> Result<Program> {
        if self.parts.len() > MOST_PARTS { return fail(format!("A patch can have {MOST_PARTS} parts at most")) }
        if self.knobs.len() > MOST_KNOBS { return fail(format!("A patch can have {MOST_KNOBS} knobs at most")) }
        let mut names: Vec<&str> = KNOWN.to_vec();
        for n in self.knobs.iter().map(|k| k.name.as_str()).chain(self.parts.iter().map(|p| p.name.as_str())) {
            let good = n.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !good { return fail(format!("\"{n}\" cannot be used as a name: use letters, digits and _")) }
            if names.contains(&n) { return fail(format!("The name \"{n}\" is used twice, or has a meaning of its own")) }
            names.push(n);
        }
        if self.knobs.iter().any(|k| ![k.value, k.low, k.high].iter().all(|x| x.is_finite()) || k.high <= k.low) { return fail("Each knob needs a `high` above its `low`") }
        let mut m = Maker { patch: self, program: Program { registers: KNOBS + MOST_KNOBS, ..Default::default() }, state: vec![(0, 0); self.parts.len()], effect };
        let left = m.formula(&self.out, "out")?;
        let right = self.right.as_ref().map(|r| m.formula(r, "right")).transpose()?.unwrap_or(left);
        let heard = m.program.steps.len();
        // Parts that nothing uses are still looked at, so that mistakes in them show.
        let parts = (0..self.parts.len()).map(|i| m.part(i)).collect::<Result<Vec<_>>>()?;
        let mut p = m.program;
        if p.steps.len() > MOST_STEPS { return fail("The patch is too large") }
        (p.out, p.parts, p.heard) = ([left, right], parts, heard);
        Ok(p)
    }
    /// Sets knobs by their names.
    pub fn turn(&mut self, name: &str, value: f32) -> Result<()> {
        let all = self.knobs.iter().map(|k| k.name.as_str()).collect::<Vec<_>>().join(", ");
        let Some(k) = self.knobs.iter_mut().find(|k| k.name.eq_ignore_ascii_case(name)) else { return fail(format!("{} has no knob \"{name}\". It has: {all}", self.name)) };
        if !(k.low..=k.high).contains(&value) { return fail(format!("{} goes from {} to {}", k.name, k.low, k.high)) }
        k.value = value;
        Ok(())
    }
    pub fn has_envelope(&self) -> bool {
        self.parts.iter().any(|p| matches!(p.kind, PartKind::Envelope(_)))
    }
    /// Sounds the same but for where its knobs stand, so a running one need not begin anew.
    pub fn same_build(&self, other: &Self) -> bool {
        self.voices == other.voices && self.room == other.room && self.parts == other.parts && self.out == other.out && self.right == other.right && self.knobs.len() == other.knobs.len() && self.knobs.iter().zip(&other.knobs).all(|(a, b)| a.name == b.name && a.low == b.low && a.high == b.high)
    }
    /// The extensions it needs.
    pub fn extensions(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().filter_map(|p| if let PartKind::Extension { extension, .. } = &p.kind { Some(extension.as_str()) } else { None })
    }
}

impl Maker<'_> {
    fn new_register(&mut self) -> usize {
        self.program.registers += 1;
        self.program.registers - 1
    }
    fn fixed(&mut self, x: f32) -> usize {
        // Equal numbers are kept apart, so that each can glide to another value by itself.
        let r = self.new_register();
        self.program.fixed.push((r, x));
        r
    }

    fn part(&mut self, i: usize) -> Result<usize> {
        let p = &self.patch.parts[i];
        match self.state[i] {
            (2, r) => return Ok(r),
            (1, _) => return fail(format!("\"{}\" depends on itself. Only the `feedback` of a delay can bring sound back", p.name)),
            _ => self.state[i].0 = 1,
        }
        let (n, effect) = (&p.name, self.effect);
        let times = |all: &[f32]| if all.iter().all(|x| x.is_finite() && *x >= 0.0) { Ok(()) } else { fail(format!("\"{n}\" needs times of 0 or more")) };
        match &p.kind {
            PartKind::Envelope(e) => {
                if effect { return fail(format!("\"{n}\": envelopes belong to instruments. In an effect, `level` follows how loud the sound is")) }
                times(&[&e.attack, &e.decay, &e.sustain, &e.release].iter().filter_map(|f| if let Formula::Number(x) = f { Some(*x) } else { None }).collect::<Vec<_>>())?;
            }
            PartKind::Level { attack, release, .. } => times(&[*attack, *release])?,
            PartKind::Recording { begin, .. } => times(&[*begin])?,
            PartKind::Delay { longest, .. } => {
                let most = if effect { 10.0 } else { 2.0 };
                if !(0.001..=most).contains(longest) { return fail(format!("\"{n}\": `longest` can be up to {most} seconds")) }
            }
            PartKind::Stack { voices, .. } if !(1..=16).contains(voices) => return fail(format!("\"{n}\" can have 1 to 16 voices")),
            PartKind::Table { table: Table::Named(t), .. } if !TABLES.contains(&t.as_str()) => return fail(format!("\"{n}\": there is no table \"{t}\". There are {}", TABLES.join(", "))),
            PartKind::Table { table: Table::Waves(w), .. } if w.is_empty() || w.len() > 64 || w.iter().any(|w| w.is_empty() || w.len() > 256 || w.iter().any(|x| !x.is_finite())) => return fail(format!("\"{n}\" needs 1 to 64 waves with 1 to 256 overtones each")),
            _ => {}
        }
        if let PartKind::Value { value } = &p.kind {
            let r = self.formula(value, &format!("{n}, value"))?;
            self.state[i] = (2, r);
            return Ok(r);
        }
        let mut input = [0; extension::INPUTS];
        for (at, s) in input.iter_mut().zip(p.kind.sockets()) {
            *at = self.formula(&p.kind.input(&s.name).unwrap_or(Formula::Number(s.empty)), &format!("{n}, {}", s.name))?;
        }
        let r = self.new_register();
        if p.kind.stereo() { self.new_register(); self.new_register(); }
        self.program.steps.push(Step::Part(i, input, r));
        self.state[i] = (2, r);
        Ok(r)
    }

    fn formula(&mut self, f: &Formula, place: &str) -> Result<usize> {
        let t = f.tree().map_err(|e| crate::Error(format!("In {place}: {e}")))?;
        self.tree(&t, place)
    }
    /// The number that is always there, if it is one.
    fn always(&self, r: usize) -> Option<f32> {
        self.program.fixed.iter().find(|f| f.0 == r).map(|f| f.1)
    }
    /// Where the same was worked out before. Equal numbers do not count: each can be changed by itself.
    fn before(&self, step: impl Fn(usize) -> Step) -> Option<usize> {
        self.program.steps.iter().find_map(|s| if let Step::One(.., r) | Step::Two(.., r) = s && *s == step(*r) { Some(*r) } else { None })
    }
    // What only numbers go into is a number itself, unless it is none that can be played.
    fn two(&mut self, t: Two, a: usize, b: usize) -> usize {
        if let (Some(a), Some(b)) = (self.always(a), self.always(b)) && let x = t.of(a, b) && x.is_finite() { return self.fixed(x) }
        if let Some(r) = self.before(|r| Step::Two(t, a, b, r)) { return r }
        let r = self.new_register();
        self.program.steps.push(Step::Two(t, a, b, r));
        r
    }
    fn one(&mut self, t: One, a: usize) -> usize {
        if let Some(x) = self.always(a).map(|a| t.of(a)) && x.is_finite() { return self.fixed(x) }
        if let Some(r) = self.before(|r| Step::One(t, a, r)) { return r }
        let r = self.new_register();
        self.program.steps.push(Step::One(t, a, r));
        r
    }
    fn tree(&mut self, t: &Tree, place: &str) -> Result<usize> {
        Ok(match t {
            Tree::Number(x, _) => self.fixed(*x),
            Tree::Name(n) => self.name(n, place)?,
            Tree::Minus(a) => { let a = self.tree(a, place)?; self.one(One::Minus, a) }
            Tree::Two(c, a, b) => {
                let (a, b) = (self.tree(a, place)?, self.tree(b, place)?);
                self.two(match c { '+' => Two::Add, '-' => Two::Sub, '*' => Two::Mul, '/' => Two::Div, '^' => Two::Pow, '<' => Two::Less, _ => Two::More }, a, b)
            }
            Tree::Call(n, a) => {
                let a = a.iter().map(|a| self.tree(a, place)).collect::<Result<Vec<_>>>()?;
                self.call(n, &a, place)?
            }
        })
    }
    fn name(&mut self, n: &str, place: &str) -> Result<usize> {
        if n == "pi" { return Ok(self.fixed(std::f32::consts::PI)) }
        if let Some(i) = KNOWN.iter().position(|k| *k == n) {
            if self.effect == (i < 4) && i < 7 { return fail(format!("In {place}: `{n}` is only known in {}", if self.effect { "instruments" } else { "effects" })) }
            return Ok(i);
        }
        if let Some(i) = self.patch.knobs.iter().position(|k| k.name == n) { return Ok(KNOBS + i) }
        let (part, side) = n.split_once('.').map_or((n, None), |(p, s)| (p, Some(s)));
        let Some(i) = self.patch.parts.iter().position(|k| k.name == part) else { return fail(format!("In {place}: there is nothing named \"{n}\"")) };
        let r = self.part(i)?;
        match (side, self.patch.parts[i].kind.stereo()) {
            (None, _) => Ok(r),
            (Some("left"), true) => Ok(r + 1),
            (Some("right"), true) => Ok(r + 2),
            // An extension that is missing, or gives one side only, gives the same on both.
            (Some("left" | "right"), false) => Ok(r),
            _ => fail(format!("In {place}: a part has the sides `{part}.left` and `{part}.right`")),
        }
    }
    fn call(&mut self, n: &str, a: &[usize], place: &str) -> Result<usize> {
        let one = match n {
            "sin" => Some(One::Sin), "cos" => Some(One::Cos), "tanh" => Some(One::Tanh), "abs" => Some(One::Abs), "sqrt" => Some(One::Sqrt),
            "floor" => Some(One::Floor), "fract" => Some(One::Fract), "db" => Some(One::Db), "up" => Some(One::Up), "note" => Some(One::Note), _ => None,
        };
        Ok(match (n, one, a) {
            (_, Some(o), [x]) => self.one(o, *x),
            ("min", _, [x, y]) => self.two(Two::Min, *x, *y),
            ("max", _, [x, y]) => self.two(Two::Max, *x, *y),
            ("clamp", _, [x, low, high]) => { let r = self.two(Two::Max, *x, *low); self.two(Two::Min, r, *high) }
            ("mix", _, [x, y, t]) => { let d = self.two(Two::Sub, *y, *x); let d = self.two(Two::Mul, d, *t); self.two(Two::Add, *x, d) }
            (_, Some(_), _) => return fail(format!("In {place}: {n} takes one value")),
            ("min" | "max", ..) => return fail(format!("In {place}: {n} takes two values")),
            ("clamp" | "mix", ..) => return fail(format!("In {place}: {n} takes three values")),
            _ => return fail(format!("In {place}: there is no function \"{n}\". There are sin, cos, tanh, abs, sqrt, floor, fract, db, up, note, min, max, clamp and mix")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(x: serde_json::Value) -> Patch {
        serde_json::from_value(x).unwrap()
    }

    #[test]
    fn mistakes_are_named() {
        let no = |x: serde_json::Value, effect: bool| patch(x).program(effect).unwrap_err().0;
        let p = serde_json::json!({ "parts": [{ "name": "env", "part": "envelope", "attack": 0.1, "decay": 1, "sustain": 0, "release": 0.3 }, { "name": "tone", "part": "wave", "shape": "sine", "hz": "hz * 2" }], "out": "tone * env ^ 2 * velocity" });
        assert_eq!(patch(p).program(false).unwrap().steps.len(), 6);
        // Numbers are worked out beforehand, and what nobody hears comes last.
        let p = patch(serde_json::json!({ "parts": [{ "name": "idle", "part": "wave", "shape": "sine", "hz": "hz * 3" }, { "name": "tone", "part": "wave", "shape": "sine", "hz": "hz" }], "out": "tone * -(2 + 3) ^ 2" })).program(false).unwrap();
        assert_eq!((p.steps.len(), p.heard, p.used().collect::<Vec<_>>()), (4, 2, vec![1]));
        assert!(p.fixed.iter().any(|f| f.1 == -25.0), "{:?}", p.fixed);
        // What is written twice is worked out once, but numbers stay apart.
        let steps = |t: &str| patch(serde_json::json!({ "out": t })).program(false).unwrap().steps.len();
        assert_eq!((steps("sin(hz * velocity) + sin(hz * velocity)"), steps("hz * 2 + hz * 2")), (3, 3));
        // The warm filter was an extension once.
        let p = patch(serde_json::json!({ "parts": [{ "name": "warm", "part": "extension", "extension": "ladder", "inputs": { "input": "hz", "cut": "hz * 2" } }], "out": "warm" }));
        assert_eq!(p.parts[0].kind, PartKind::Ladder { input: "hz".into(), cut: "hz * 2".into(), resonance: f_bite(), drive: n(1.0) });
        assert_eq!(patch(serde_json::to_value(&p).unwrap()), p);
        assert!(no(serde_json::json!({ "out": "tone" }), false).contains("nothing named \"tone\""));
        assert!(no(serde_json::json!({ "out": "2 +" }), false).contains("at the end"));
        assert!(no(serde_json::json!({ "out": "sin(1, 2)" }), false).contains("one value"));
        assert!(no(serde_json::json!({ "out": "left" }), false).contains("only known in effects"));
        assert!(no(serde_json::json!({ "out": "hz" }), true).contains("only known in instruments"));
        assert!(no(serde_json::json!({ "parts": [{ "name": "a", "part": "value", "value": "b" }, { "name": "b", "part": "value", "value": "a" }], "out": "a" }), true).contains("depends on itself"));
        assert!(no(serde_json::json!({ "out": "(".repeat(5000) }), true).contains("too many"));
        assert!(no(serde_json::json!({ "out": format!("{}1", "2^".repeat(5000)) }), true).contains("too many"));
    }
}
