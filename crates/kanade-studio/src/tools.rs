//! Kanade for agents: the tools of its MCP server.

use std::fmt::Write;
use std::marker::Send;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use base64::Engine;
use kanade_core::theory::{self, Key};
use kanade_core::*;
use kanade_engine::{Request, Sample, render::Stereo};
use kanade_export::{self as sound, Format};
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::text::{self, num};
use crate::mapping::font_sounds;
use crate::settings::THEMES;
use crate::{Studio, View, mapping};

const GUIDE: &str = "Kanade is a music studio. Several songs can be open at once, and several agents can work at the same time: every tool takes `song`, the number that song_create, song_open or songs_list gives. Work only on your own song unless asked otherwise.

HOW A SONG IS BUILT
Instruments hold sounds and play into mixer tracks. Patterns hold notes for any number of instruments. The playlist places patterns and recordings in time. Times are in beats (quarter notes) from 0; levels in dB; pan from -1 to 1. Things can be named by their number or by their exact name.

NOTES
Melody text: `D5:1.5 E5:.5 | F5 r:2 A5@110 [D4 F4 A4]:4`. A note, `:` length in beats (kept until changed), `@` strength 1-127 for that note, `r` a rest, [ ] a chord, `|` only for reading. C4 is middle C (60).
Chord rows: `chords`, such as Am F C G, with a `style`; `compose` suggests some by mood, finds chords for a melody, and looks notes over.
Drum text: `X..x o...`, one character per step: X accent, x normal, o soft, `.` nothing.

GOOD HABITS
Read the song with song_read before changing it. Check harmony with `harmony`, and check your work with `listen`: it measures loudness and tone balance and returns a picture of the sound. Every change is one undoable step. Real instruments need varied strength, breathing space and small timing differences (pattern_shape humanize). Give each instrument its own register, and place it near or far with level, EQ and a send to a shared reverb. Save with song_save; unsaved work is only kept as a recovery copy.
Plugins may take a while to load. If one waits for the user, open its window with plugin_window and tell the user.";

/// A number, or the exact name.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Which {
    Id(u32),
    Name(String),
}

fn find<'a>(which: &Which, list: impl Iterator<Item = (Id, &'a str)> + Clone, word: &str) -> Result<Id> {
    let known = || list.clone().map(|(i, n)| format!("[{i}] {n}")).collect::<Vec<_>>().join(", ");
    let (id, name) = match which {
        Which::Id(i) => (Some(*i), i.to_string()),
        Which::Name(n) => (n.trim().parse().ok(), n.trim().to_owned()),
    };
    if let Some((i, _)) = list.clone().find(|(i, _)| Some(*i) == id) {
        return Ok(i);
    }
    let hits: Vec<Id> = list.clone().filter(|(_, n)| n.eq_ignore_ascii_case(&name)).map(|x| x.0).collect();
    match hits[..] {
        [one] => Ok(one),
        [] => fail(format!("There is no {word} \"{name}\". There are: {}", known())),
        _ => fail(format!("Several of {word} are called \"{name}\". Use the number: {}", known())),
    }
}

fn instrument(p: &Project, w: &Which) -> Result<Id> {
    find(w, p.channels.iter().map(|c| (c.id, c.name.as_str())), "instrument")
}
fn pattern(p: &Project, w: &Which) -> Result<Id> {
    find(w, p.patterns.iter().map(|c| (c.id, c.name.as_str())), "pattern")
}
fn track(p: &Project, w: &Which) -> Result<Id> {
    find(w, p.tracks.iter().map(|c| (c.id, c.name.as_str())), "playlist track")
}
fn mixer(p: &Project, w: &Which) -> Result<Id> {
    find(w, p.mixer.iter().map(|c| (c.id, c.name.as_str())), "mixer track")
}

pub struct Reply {
    text: String,
    pictures: Vec<Vec<u8>>,
}

impl<T: Into<String>> From<T> for Reply {
    fn from(text: T) -> Self {
        Self { text: text.into(), pictures: vec![] }
    }
}

/// Lays `changes` over the settings something has now. Unknown names are refused.
fn merge<T: serde::Serialize + serde::de::DeserializeOwned>(now: &T, changes: Map<String, Value>, what: &str) -> Result<T> {
    fn lay(under: &mut Value, over: Value, path: &str) -> Result<()> {
        match (under, over) {
            (Value::Object(u), Value::Object(o)) => {
                for (k, v) in o {
                    let names = u.keys().filter(|k| *k != "type").cloned().collect::<Vec<_>>().join(", ");
                    let Some(slot) = u.get_mut(&k) else { return fail(format!("{path} has no setting \"{k}\". It has: {names}")) };
                    lay(slot, v, &k)?;
                }
            }
            (u, o) => *u = o,
        }
        Ok(())
    }
    let mut v = serde_json::to_value(now).map_err(|e| Error(e.to_string()))?;
    lay(&mut v, Value::Object(changes), what)?;
    serde_json::from_value(v).map_err(|e| Error(format!("These settings do not fit {what}: {e}")))
}

fn chord_row(text: &str) -> Result<Vec<theory::Chord>> {
    text.split(|c: char| c.is_whitespace() || c == '|' || c == ',').filter(|w| !w.is_empty()).map(theory::Chord::parse).collect()
}

fn finite(values: &[Option<f64>]) -> Result<()> {
    if values.iter().flatten().all(|v| v.is_finite()) { Ok(()) } else { fail("Numbers must be finite") }
}

fn plugin_named(s: &Studio, name: &str) -> Result<PluginRef> {
    let list: Vec<(String, PathBuf)> = kanade_plugins::library(&s.settings.get().plugin_folders).into_iter().map(|x| (x.name, x.path)).collect();
    let path = Path::new(name);
    let hit = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vst3")) && path.exists() {
        Some((path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), path.to_owned()))
    } else {
        let simple = |s: &str| s.to_lowercase().replace(' ', "");
        list.iter().find(|p| simple(&p.0) == simple(name)).cloned()
    };
    match hit {
        Some((name, path)) => Ok(PluginRef { path, class: String::new(), name, state: Default::default() }),
        None => {
            let near: Vec<&str> = list.iter().map(|p| p.0.as_str()).filter(|n| n.to_lowercase().contains(&name.to_lowercase())).collect();
            fail(format!("No plugin \"{name}\" is installed.{}", if near.is_empty() { " See plugins_list".into() } else { format!(" Did you mean {}?", near.join(", ")) }))
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Nothing {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Only {
    /// Number of the song.
    pub song: SongId,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Create {
    pub name: String,
    pub bpm: Option<f64>,
    pub beats_per_bar: Option<u32>,
    /// For example "D minor" or "F# in".
    pub key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Open {
    /// Full path of a .kanade file.
    pub path: PathBuf,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Save {
    pub song: SongId,
    /// Full path ending in .kanade. Needed the first time.
    pub path: Option<PathBuf>,
    /// Put the recordings into the file, so it works on other computers.
    #[serde(default)]
    pub pack: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Close {
    pub song: SongId,
    /// Throw unsaved changes away.
    #[serde(default)]
    pub discard: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Tempo {
    pub beat: f64,
    pub bpm: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Mark {
    pub beat: f64,
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SongChange {
    pub song: SongId,
    pub name: Option<String>,
    pub author: Option<String>,
    /// Free text kept with the song.
    pub notes: Option<String>,
    /// One tempo for the whole song.
    pub bpm: Option<f64>,
    /// Tempo changes; replaces all.
    pub tempo: Option<Vec<Tempo>>,
    pub beats_per_bar: Option<u32>,
    pub key: Option<String>,
    /// Names for places in the song; replaces all.
    pub markers: Option<Vec<Mark>>,
    /// Part to repeat while playing, as [from, to] in beats. Empty turns it off.
    pub loop_beats: Option<Vec<f64>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Built-in synthesizer.
    Synth,
    /// Plays recordings. Give `path` (a folder of files with notes in their names) or `files`.
    Sampler,
    /// Give `path` of an .sf2 file, `program` and maybe `bank`.
    Soundfont,
    /// Give `plugin`.
    Plugin,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InstrumentAdd {
    pub song: SongId,
    pub name: String,
    pub kind: Kind,
    /// Synth: wave and second_wave (sine, triangle, saw, square), blend 0-1, second_pitch, voices 1-8, detune (cents), noise 0-1, cutoff_hz, resonance 0-1, filter_octaves, filter and amp {attack, decay, sustain, release} in seconds, glide. Sampler: attack, decay, sustain, release.
    pub settings: Option<Map<String, Value>>,
    /// Folder, SoundFont file, or a single sound for the sampler to play over the whole keyboard; its note is recognized.
    pub path: Option<PathBuf>,
    /// Single recordings as a drum kit: the first is played by C2 (36), the next by C#2 and so on, each to its end.
    pub files: Option<Vec<PathBuf>>,
    /// Corrects recordings that sound higher (1) or lower (-1) than their names say.
    pub octaves: Option<i32>,
    pub bank: Option<u8>,
    pub program: Option<u8>,
    /// Name of an installed plugin.
    pub plugin: Option<String>,
    pub gain_db: Option<f32>,
    pub pan: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InstrumentChange {
    pub song: SongId,
    pub instrument: Which,
    pub name: Option<String>,
    pub gain_db: Option<f32>,
    pub pan: Option<f32>,
    pub mute: Option<bool>,
    pub solo: Option<bool>,
    /// Red, green, blue from 0 to 255.
    pub color: Option<[u8; 3]>,
    /// Mixer track to play into.
    pub output: Option<Which>,
    /// Same names as in instrument_add; only those given change.
    pub settings: Option<Map<String, Value>>,
    /// Other sound of a SoundFont.
    pub program: Option<u8>,
    pub bank: Option<u8>,
    /// Remove it with all its notes.
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Part {
    pub instrument: Which,
    /// Melody text.
    pub melody: Option<String>,
    /// Drum text: one string per sound, such as {"C2": "X...x...", "D2": "..x."}.
    pub drums: Option<Map<String, Value>>,
    /// A row of chords such as "Am F C G/B", played with a natural hand movement. `compose` suggests rows.
    pub chords: Option<String>,
    /// Beats per chord. One bar unless given.
    pub chord_beats: Option<f64>,
    /// How to play them: held, pulse, broken, strum, bass. held unless given.
    pub style: Option<String>,
    /// Key the hand stays near, 60 unless given.
    pub middle: Option<u8>,
    /// Beats per drum step. 0.25 unless given.
    pub step: Option<f64>,
    /// Beat within the pattern where it begins.
    #[serde(default)]
    pub start: f64,
    /// Strength of notes without @. 90 unless given.
    pub velocity: Option<u8>,
    /// Semitones.
    #[serde(default)]
    pub transpose: i32,
    /// Keep the instrument's earlier notes in this pattern instead of replacing them. Use it for a second voice.
    #[serde(default)]
    pub add: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatternWrite {
    pub song: SongId,
    /// Pattern to write into. Made when no pattern has this name.
    pub pattern: Which,
    /// Beats. Without it, whole bars that hold all notes.
    pub length: Option<f64>,
    pub parts: Vec<Part>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatternRead {
    pub song: SongId,
    pub pattern: Which,
    pub instrument: Option<Which>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatternShape {
    pub song: SongId,
    pub pattern: Which,
    /// Only this instrument's notes.
    pub instrument: Option<Which>,
    /// Only notes that start from this beat...
    pub from: Option<f64>,
    /// ...and before this one.
    pub to: Option<f64>,
    /// Semitones.
    pub transpose: Option<i32>,
    /// Beats later (or earlier when negative).
    pub shift: Option<f64>,
    /// 2 is half as fast, 0.5 twice as fast. Changes the pattern's length too when all notes are included.
    pub stretch: Option<f64>,
    /// Multiplies note lengths: 0.5 is short and detached, 1.1 overlapping.
    pub lengths: Option<f64>,
    /// Multiplies strengths.
    pub strength: Option<f64>,
    /// Strengths grow or fade from the first to the last note, as [first, last] factors.
    pub swell: Option<[f64; 2]>,
    /// Moves starts to multiples of this many beats.
    pub quantize: Option<f64>,
    /// Makes timing and strength slightly uneven, like a person. 0.3 subtle, 1 loose.
    pub humanize: Option<f64>,
    /// Moves notes outside the song's key to the nearest note inside.
    #[serde(default)]
    pub fit_key: bool,
    /// Beats; notes beyond the end stay but are not heard.
    pub length: Option<f64>,
    pub rename: Option<String>,
    /// Leave the original alone and change a copy with this name.
    pub copy_as: Option<String>,
    /// Remove the chosen notes.
    #[serde(default)]
    pub delete_notes: bool,
    /// Remove the pattern and its clips.
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Place {
    /// Playlist track. Made when no track has this name.
    pub track: Which,
    pub pattern: Option<Which>,
    /// Sound file to place instead of a pattern.
    pub audio: Option<PathBuf>,
    pub start: f64,
    /// Beats. Without it, the whole content. A longer clip repeats its pattern.
    pub length: Option<f64>,
    /// Beats to skip at the beginning of the content.
    #[serde(default)]
    pub offset: f64,
    /// For recordings.
    pub gain_db: Option<f32>,
    /// Beats, for recordings.
    pub fade_in: Option<f64>,
    pub fade_out: Option<f64>,
    /// Mixer track for a recording. Made when none has this name; the playlist track's name unless given.
    pub output: Option<Which>,
    /// For recordings: higher and faster, or lower and slower.
    pub semitones: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ClipsPlace {
    pub song: SongId,
    pub clips: Vec<Place>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ClipsChange {
    pub song: SongId,
    /// Numbers of clips, from song_read.
    pub clips: Vec<Id>,
    /// Beats later, or earlier when negative.
    pub move_by: Option<f64>,
    pub track: Option<Which>,
    pub length: Option<f64>,
    pub offset: Option<f64>,
    pub mute: Option<bool>,
    /// Show another pattern, for example a changed copy.
    pub pattern: Option<Which>,
    /// The rest is for recordings.
    pub gain_db: Option<f32>,
    pub fade_in: Option<f64>,
    pub fade_out: Option<f64>,
    pub semitones: Option<f32>,
    pub output: Option<Which>,
    /// Change copies instead, for example with move_by to repeat a section.
    #[serde(default)]
    pub copy: bool,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TrackChange {
    pub song: SongId,
    pub track: Which,
    pub rename: Option<String>,
    pub mute: Option<bool>,
    pub solo: Option<bool>,
    /// Red, green, blue from 0 to 255.
    pub color: Option<[u8; 3]>,
    /// Place in the list, from 0.
    pub position: Option<usize>,
    /// Remove it with its clips.
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SendTo {
    pub to: Which,
    /// Leave out to end the send.
    pub gain_db: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MixerChange {
    pub song: SongId,
    /// Mixer track. Made when no track has this name, for example a shared "Hall" for reverb.
    pub track: Which,
    pub rename: Option<String>,
    pub gain_db: Option<f32>,
    pub pan: Option<f32>,
    pub mute: Option<bool>,
    pub solo: Option<bool>,
    /// Mixer track it plays into.
    pub output: Option<Which>,
    /// Sends to change; others stay.
    pub sends: Option<Vec<SendTo>>,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EffectAdd {
    pub song: SongId,
    /// Mixer track. "Master" is the whole song.
    pub track: Which,
    /// eq, compressor, limiter, reverb, delay, saturator, chorus, stereo, or the name of an installed plugin.
    pub effect: String,
    /// eq: bands [{shape: bell|low_shelf|high_shelf|low_cut|high_cut, hz, gain_db, q}]. compressor: threshold_db, ratio, attack_ms, release_ms, knee_db, makeup_db. limiter: gain_db, ceiling_db, release_ms. reverb: size (seconds), damping 0-1, predelay_ms, low_cut_hz, width. delay: beats, feedback 0-0.95, ping_pong, high_cut_hz. saturator: drive_db. chorus: rate_hz, depth 0-1. stereo: width 0-2, mono_below_hz.
    pub settings: Option<Map<String, Value>>,
    /// 1 is only the effect, 0 only the original. Keep 1 on a track that receives sends.
    pub mix: Option<f32>,
    /// Place in the chain, from 0. Last unless given.
    pub position: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EffectChange {
    pub song: SongId,
    /// Number of the effect, from song_read.
    pub effect: Id,
    /// Same names as in effect_add; only those given change.
    pub settings: Option<Map<String, Value>>,
    pub mix: Option<f32>,
    pub enabled: Option<bool>,
    pub position: Option<usize>,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Aim {
    /// dB.
    InstrumentGain,
    /// -1 to 1.
    InstrumentPan,
    /// dB.
    MixerGain,
    /// -1 to 1.
    MixerPan,
    /// dB. Also give `to`.
    Send,
    /// 0 to 1.
    EffectMix,
    /// 0 to 1. Also give `param`.
    PluginParam,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Automate {
    pub song: SongId,
    pub what: Aim,
    /// The instrument, mixer track, effect or plugin it belongs to.
    pub of: Which,
    pub to: Option<Which>,
    /// Number of the plugin's parameter, from plugin_params.
    pub param: Option<u32>,
    /// [beat, value] pairs, joined by straight lines. Empty removes the automation.
    pub points: Vec<[f64; 2]>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Search {
    /// Only names or kinds that contain this.
    pub search: Option<String>,
    /// true: only instruments. false: only effects.
    pub instruments: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PluginParams {
    pub song: SongId,
    /// Number of the instrument or effect.
    pub of: Id,
    /// Only parameters whose name contains all these words.
    pub search: Option<String>,
    /// 60 unless given.
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Knob {
    /// Number, or exact name.
    pub param: Which,
    /// 0 to 1.
    pub value: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PluginSet {
    pub song: SongId,
    pub of: Id,
    pub params: Vec<Knob>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PluginWindow {
    pub song: SongId,
    pub of: Id,
    pub open: bool,
    /// Start a plugin again that has stopped working.
    #[serde(default)]
    pub restart: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Harmony {
    pub song: SongId,
    /// Only this pattern, instead of the song.
    pub pattern: Option<Which>,
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Beats per chord to look at. One bar unless given.
    pub grid: Option<f64>,
    /// Instruments to leave out, such as drums.
    #[serde(default)]
    pub without: Vec<Which>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Play,
    Stop,
    /// Only say what is happening.
    Status,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Playback {
    pub song: SongId,
    pub action: Action,
    /// Start here.
    pub beat: Option<f64>,
    /// Repeat only this pattern.
    pub pattern: Option<Which>,
    /// Instead of the song, sound these notes for a second, such as ["C4", "E4"], on `instrument`.
    pub notes: Option<Vec<String>>,
    pub instrument: Option<Which>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordAction {
    Start,
    Stop,
    Status,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Record {
    pub song: SongId,
    pub action: RecordAction,
    /// Start: the song plays from this beat, and the recording is placed there in time. Leave out to record a sound on its own.
    pub from: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Idea {
    /// Chord rows that work in this key, by mood.
    Rows,
    /// Chords that could follow `chords`.
    Next,
    /// Chords that suit the notes of `pattern`.
    ForMelody,
    /// Notes outside the key, clashes, and melodies that are too dense, flat or restless.
    LookOver,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Compose {
    pub song: SongId,
    pub want: Idea,
    /// Such as "D minor". The song's key, or a guess, unless given.
    pub key: Option<String>,
    /// Happy, Hopeful, Longing, Calm, Sad, Heroic, Dark, Battle or Mystery.
    pub mood: Option<String>,
    /// The chords so far.
    pub chords: Option<String>,
    /// The whole song unless given.
    pub pattern: Option<Which>,
    /// Only this instrument's notes.
    pub instrument: Option<Which>,
    /// Beats per chord. One bar unless given.
    pub grid: Option<f64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct Preferences {
    /// Sound output by name, or "system" for the one Windows uses.
    pub output: Option<String>,
    /// Sound input for recording, or "system".
    pub input: Option<String>,
    /// Samples per block of sound: fewer react faster, more never stutter. 0 leaves it to the system.
    pub block: Option<u32>,
    /// Folders with sounds to show in the browser.
    pub add_sound_folder: Option<PathBuf>,
    pub remove_sound_folder: Option<PathBuf>,
    /// Further folders with VST3 plugins.
    pub add_plugin_folder: Option<PathBuf>,
    pub remove_plugin_folder: Option<PathBuf>,
    pub theme: Option<String>,
    /// Scroll along while playing.
    pub follow: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    PianoRoll,
    Mixer,
    Sound,
    Helper,
    Playlist,
    Browser,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct Show {
    pub song: SongId,
    pub panel: Option<Panel>,
    pub instrument: Option<Which>,
    pub pattern: Option<Which>,
    pub mixer_track: Option<Which>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Listen {
    pub song: SongId,
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Hear these mixer tracks alone.
    #[serde(default)]
    pub solo: Vec<Which>,
    /// Leave out the picture.
    #[serde(default)]
    pub no_picture: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Export {
    pub song: SongId,
    /// Full path. The ending chooses the format: .wav, .flac, .ogg, .mp3 or .m4a.
    pub path: PathBuf,
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// 48000 unless given.
    pub rate: Option<u32>,
    /// 16, 24 or 32 for WAV, 16 or 24 for FLAC. 24 unless given.
    pub bits: Option<u8>,
    /// 0 to 1 for .ogg, .mp3 and .m4a. 0.7 unless given.
    pub quality: Option<f32>,
    /// Bring the song to this loudness, such as -14 for streaming or -18 for music in a game. Peaks stay below -1 dB.
    pub loudness: Option<f64>,
    /// Make it repeat without a seam: echoes at the end ring over the start. Use .wav, .flac or .ogg.
    #[serde(default)]
    pub seamless_loop: bool,
    /// Also write every mixer track as a file of its own.
    #[serde(default)]
    pub stems: bool,
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Travel {
    List,
    Undo,
    Redo,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct History {
    pub song: SongId,
    pub action: Travel,
    /// 1 unless given.
    pub steps: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Midi {
    pub song: SongId,
    /// Full path of a .mid file.
    pub path: PathBuf,
    /// SoundFont that gives each part a fitting sound. Without it, parts get the synth.
    pub soundfont: Option<PathBuf>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SoundsFind {
    /// Folder to look in, or a .sf2 file to list its sounds.
    pub path: PathBuf,
    /// Words the path or name must contain.
    pub search: Option<String>,
    /// 80 unless given.
    pub limit: Option<usize>,
}

#[derive(Clone)]
pub struct Server {
    studio: Arc<Studio>,
    /// The agent's name, once it has said it.
    pub who: Arc<OnceLock<String>>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

type Out = std::result::Result<CallToolResult, ErrorData>;
type Call = RequestContext<RoleServer>;

impl Server {
    pub fn new(studio: Arc<Studio>) -> Self {
        Self { studio, who: Arc::default(), tool_router: Self::tool_router() }
    }

    /// Older agents say their name once at the start, newer ones with each request.
    fn meet(&self, call: &Call) {
        if let Some(c) = call.client_info() {
            let _ = self.who.set(c.title.unwrap_or(c.name));
        }
    }

    /// Does the work away from the connection, so a slow tool never holds up others.
    async fn run(&self, call: Call, work: impl FnOnce(&Arc<Studio>, &Author) -> Result<Reply> + Send + 'static) -> Out {
        self.meet(&call);
        let name = self.who.get().cloned().unwrap_or("Agent".into());
        let (studio, author) = (self.studio.clone(), Author::Agent(name.into()));
        let done = tokio::task::spawn_blocking(move || work(&studio, &author)).await;
        Ok(match done {
            Ok(Ok(r)) => {
                let mut out = vec![ContentBlock::text(r.text)];
                out.extend(r.pictures.iter().map(|p| ContentBlock::image(base64::prelude::BASE64_STANDARD.encode(p), "image/png")));
                CallToolResult::success(out)
            }
            Ok(Err(e)) => CallToolResult::error(vec![ContentBlock::text(e.0)]),
            Err(_) => CallToolResult::error(vec![ContentBlock::text("Kanade failed while doing this. The song was not changed")]),
        })
    }
}

/// After a sound was added or changed: loads it now, so that trouble shows up here and not later.
fn loaded(s: &Studio, song: SongId, text: String) -> Result<Reply> {
    let problems = s.live(song)?.ready();
    Ok(if problems.is_empty() { text } else { format!("{text}\nPROBLEMS: {}", problems.join("; ")) }.into())
}

fn check_font(path: &Path, bank: u8, program: u8) -> Result<String> {
    let file = std::fs::File::open(path).map_err(|e| Error(format!("{} cannot be opened: {e}", path.display())))?;
    let list = font_sounds(file)?;
    match list.iter().find(|x| x.0 == bank as i32 && x.1 == program as i32) {
        Some(x) => Ok(x.2.clone()),
        None => fail(format!("The SoundFont has no sound {bank}:{program}. List them with sounds_find")),
    }
}

/// Writes a song to a file. `progress` runs from 0 to 1 and can stop the work by returning false.
pub fn export(s: &Studio, a: &Export, progress: impl FnMut(f32) -> bool) -> Result<String> {
    finite(&[a.from, a.to, a.loudness])?;
    if !a.path.is_absolute() {
        return fail("Give a full path");
    }
    let format = Format::from_name(&a.path, a.bits, a.quality)?;
    if a.path.exists() && !a.overwrite {
        return fail(format!("{} exists already. Choose another name, or set `overwrite`", a.path.display()));
    }
    if a.seamless_loop && matches!(format, Format::Mp3 { .. } | Format::M4a { .. }) {
        return fail("MP3 and M4A add a short silence, so they cannot loop without a seam. Use .ogg, .wav or .flac");
    }
    let rate = a.rate.unwrap_or(48000);
    if !(8000..=192_000).contains(&rate) {
        return fail("`rate` must lie between 8000 and 192000");
    }
    let p = s.song(a.song)?.project();
    let range = part(&p, a.from, a.to)?;
    let (from, to) = range.unwrap_or((0.0, p.end()));
    let body = ((p.clock().seconds(to) - p.clock().seconds(from)) * rate as f64).round() as usize;
    let ids: Vec<Id> = if a.stems { p.mixer.iter().map(|t| t.id).filter(|i| *i != MASTER).collect() } else { vec![] };
    let mut r = s.render(a.song, &Request { rate, range, stems: ids, ..Default::default() }, |_| (), progress)?;
    if a.seamless_loop {
        sound::fold(&mut r.sound, body);
        r.stems.iter_mut().for_each(|x| sound::fold(&mut x.1, body));
    }
    let mut t = String::new();
    if let Some(l) = a.loudness {
        let change = sound::bring_to(&mut r.sound, rate, l, -1.0)?;
        let _ = writeln!(t, "Level changed by {change:+.1} dB");
        if sound::loudness(&r.sound, rate)?.integrated < l - 0.3 {
            let _ = writeln!(t, "Not as loud as asked: peaks would pass -1 dB. A limiter on Master allows more");
        }
    } else if sound::loudness(&r.sound, rate)?.true_peak > 0.0 {
        let _ = writeln!(t, "WARNING: the song passes 0 dB and may distort. Lower Master, or put a limiter on it");
    }
    sound::write(&a.path, &r.sound, rate, format, a.seamless_loop)?;
    let _ = writeln!(t, "Wrote {} ({} s, {:.1} MB)\n{}", a.path.display(), num(r.sound[0].len() as f64 / rate as f64), std::fs::metadata(&a.path)?.len() as f64 / 1e6, describe(&r.sound, rate)?);
    let mut names: Vec<String> = vec![];
    for (id, x) in &r.stems {
        if x.iter().flatten().all(|v| v.abs() < 1e-5) {
            continue;
        }
        let safe: String = p.mixer_track(*id)?.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
        let stem = a.path.file_stem().unwrap_or_default().to_string_lossy();
        let ext = a.path.extension().unwrap_or_default().to_string_lossy();
        let name = if names.contains(&safe) { format!("{safe} {id}") } else { safe };
        let file = a.path.with_file_name(format!("{stem} - {name}.{ext}"));
        if file.exists() && !a.overwrite {
            return fail(format!("{t}{} exists already, so the remaining separate tracks were not written", file.display()));
        }
        sound::write(&file, x, rate, format, a.seamless_loop)?;
        names.push(name);
    }
    if !names.is_empty() {
        let _ = writeln!(t, "Separate tracks: {}", names.join(", "));
    }
    if !r.problems.is_empty() {
        let _ = writeln!(t, "PROBLEMS: {}", r.problems.join("; "));
    }
    Ok(t)
}

fn split_envelope(settings: Option<Map<String, Value>>, now: &Envelope) -> Result<Envelope> {
    merge(now, settings.unwrap_or_default(), "the sampler")
}

fn describe(sound: &Stereo, rate: u32) -> Result<String> {
    let l = sound::loudness(sound, rate)?;
    let b = kanade_export::listen::balance(sound, rate);
    let tone = kanade_export::listen::REGIONS.iter().zip(b).map(|(r, v)| format!("{} {v:.0}", r.0)).collect::<Vec<_>>().join(", ");
    Ok(format!(
        "Loudness {:.1} LUFS (loudest 3 s: {:.1}), range {:.1} LU, true peak {:.1} dB\nTone, dB below the whole: {tone}\nLeft/right sameness {:.2} (1 mono, 0 very wide, negative cancels in mono)",
        l.integrated, l.loudest, l.range, l.true_peak, kanade_export::listen::sameness(sound)
    ))
}

#[tool_router]
impl Server {
    #[tool(description = "Open songs, and unsaved work that can be recovered after a crash", annotations(read_only_hint = true))]
    async fn songs_list(&self, Parameters(_): Parameters<Nothing>, call: Call) -> Out {
        self.run(call, |s, _| {
            let mut t = String::new();
            for song in s.workspace.songs() {
                let g = song.lock();
                let p = g.project();
                let _ = writeln!(t, "[{}] \"{}\", {} s{}{}", song.id, p.name, num(p.clock().seconds(p.end())), g.path.as_ref().map_or(", never saved".into(), |p| format!(", {}", p.display())), if g.is_dirty() { ", unsaved changes" } else { "" });
            }
            if t.is_empty() {
                t += "No song is open. Use song_create or song_open.\n";
            }
            for p in s.recoverable() {
                let _ = writeln!(t, "Recoverable, open it and save it elsewhere: {}", p.display());
            }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Start a new song. Returns its number, which every other tool needs")]
    async fn song_create(&self, Parameters(a): Parameters<Create>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let mut p = Project { name: a.name, ..Default::default() };
            if let Some(b) = a.bpm {
                p.tempo = tempo_of(&[Tempo { beat: 0.0, bpm: b }])?;
            }
            p.beats_per_bar = a.beats_per_bar.unwrap_or(4).clamp(1, 32);
            p.key = a.key.as_deref().map(Key::parse).transpose()?;
            Ok(format!("Song {} is ready", s.workspace.create(p).id).into())
        })
        .await
    }

    #[tool(description = "Open a .kanade file. A file that is already open is shared, not opened twice")]
    async fn song_open(&self, Parameters(a): Parameters<Open>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let song = s.workspace.open(&a.path)?;
            Ok(format!("Song {}\n{}", song.id, text::overview(&song.project())).into())
        })
        .await
    }

    #[tool(description = "Save a song")]
    async fn song_save(&self, Parameters(a): Parameters<Save>, call: Call) -> Out {
        self.run(call, move |s, _| {
            if let Some(p) = &a.path {
                if !p.is_absolute() || p.extension().is_none_or(|e| e != "kanade") {
                    return fail("Give a full path that ends in .kanade");
                }
                let own = s.song(a.song)?.lock().path.clone();
                if p.exists() && own.as_ref() != Some(p) {
                    return fail(format!("{} exists already. Choose another name", p.display()));
                }
                if let Some(d) = p.parent() {
                    std::fs::create_dir_all(d)?;
                }
            }
            Ok(format!("Saved as {}", s.save(a.song, a.path.as_deref(), a.pack)?.display()).into())
        })
        .await
    }

    #[tool(description = "Close a song. Refuses when there are unsaved changes, unless discard is set")]
    async fn song_close(&self, Parameters(a): Parameters<Close>, call: Call) -> Out {
        self.run(call, move |s, _| s.close(a.song, a.discard).map(|_| "Closed".into())).await
    }

    #[tool(description = "Everything in a song: instruments, patterns, playlist, mixer, automation, with their numbers. Notes: pattern_read", annotations(read_only_hint = true))]
    async fn song_read(&self, Parameters(a): Parameters<Only>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let mut t = text::overview(&s.song(a.song)?.project());
            if let Some(l) = s.running(a.song) {
                let st = l.status();
                if !st.problems.is_empty() {
                    let _ = writeln!(t, "\nPROBLEMS: {}", st.problems.join("; "));
                }
            }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Change a song's name, tempo, bars, key, markers or loop")]
    async fn song_change(&self, Parameters(a): Parameters<SongChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            s.edit(a.song, by, "Change the song", |p| {
                if let Some(x) = a.name { p.name = x }
                if let Some(x) = a.author { p.author = x }
                if let Some(x) = a.notes { p.notes = x }
                if let Some(bpm) = a.bpm { p.tempo = tempo_of(&[Tempo { beat: 0.0, bpm }])? }
                if let Some(t) = a.tempo { p.tempo = tempo_of(&t)? }
                if let Some(x) = a.beats_per_bar { p.beats_per_bar = x.clamp(1, 32) }
                if let Some(k) = a.key { p.key = if k.trim().is_empty() { None } else { Some(Key::parse(&k)?) } }
                if let Some(m) = a.markers {
                    p.markers = m.into_iter().map(|m| Marker { beat: m.beat, name: m.name }).collect();
                    p.markers.sort_by(|a, b| a.beat.total_cmp(&b.beat));
                }
                if let Some(l) = a.loop_beats {
                    p.loop_range = match l[..] {
                        [] => None,
                        [a, b] if a >= 0.0 && b > a => Some((a, b)),
                        _ => return fail("loop_beats must be [from, to]"),
                    };
                }
                Ok(())
            })?;
            Ok("Changed".into())
        })
        .await
    }

    #[tool(description = "Add an instrument with a mixer track of its own")]
    async fn instrument_add(&self, Parameters(a): Parameters<InstrumentAdd>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let mut about = String::new();
            let path = || a.path.clone().ok_or_else(|| Error("Give `path`".into()));
            let sound = match a.kind {
                Kind::Synth => Instrument::Synth(merge(&Synth::default(), a.settings.clone().unwrap_or_default(), "the synth")?),
                Kind::Sampler => {
                    let zones = match &a.files {
                        Some(f) => mapping::drums(f, 36),
                        None if path()?.is_file() => {
                            let (mut z, sure) = mapping::from_sound(&path()?)?;
                            z.root += a.octaves.unwrap_or(0) as f32 * 12.0;
                            let _ = write!(about, "{}", if sure { format!("Sounds like {} (key {:.2}). ", theory::note_name(z.root.round() as u8, false), z.root) } else { "No clear note was heard, so it plays unchanged on C4. ".into() });
                            vec![z]
                        }
                        None => mapping::from_folder(&path()?, a.octaves.unwrap_or(0))?,
                    };
                    let Some(first) = zones.first() else { return fail("No recordings were given") };
                    // Finds unreadable files now rather than as silence later.
                    for z in &zones {
                        if !z.path.is_file() {
                            return fail(format!("{} does not exist", z.path.display()));
                        }
                    }
                    Sample::read(&first.path)?;
                    about += &if a.files.is_some() {
                        zones.iter().map(|z| format!("{} {}", theory::note_name(z.low_key, false), z.path.file_stem().unwrap_or_default().to_string_lossy())).collect::<Vec<_>>().join(", ")
                    } else {
                        let mut r: Vec<u8> = zones.iter().map(|z| z.root as u8).collect();
                        r.dedup();
                        format!("{} recordings of {}", zones.len(), r.iter().map(|n| theory::note_name(*n, false)).collect::<Vec<_>>().join(" "))
                    };
                    Instrument::Sampler { zones, envelope: split_envelope(a.settings.clone(), &Envelope::default())? }
                }
                Kind::Soundfont => {
                    let (path, bank, program) = (path()?, a.bank.unwrap_or(0), a.program.unwrap_or(0));
                    about = check_font(&path, bank, program)?;
                    Instrument::SoundFont { path, bank, program }
                }
                Kind::Plugin => Instrument::Plugin(plugin_named(s, a.plugin.as_deref().ok_or_else(|| Error("Give `plugin`".into()))?)?),
            };
            let is_plugin = matches!(sound, Instrument::Plugin(_));
            let (id, out) = s.edit(a.song, by, &format!("Add {}", a.name), |p| {
                let id = p.add_channel(&a.name, sound);
                let c = p.channel_mut(id)?;
                c.gain_db = a.gain_db.unwrap_or(0.0);
                c.pan = a.pan.unwrap_or(0.0).clamp(-1.0, 1.0);
                Ok((id, c.output))
            })?;
            let t = format!("Instrument [{id}] {} plays into mixer track [{out}]. {about}", a.name);
            if is_plugin { loaded(s, a.song, t) } else { Ok(t.into()) }
        })
        .await
    }

    #[tool(description = "Change or remove an instrument")]
    async fn instrument_change(&self, Parameters(a): Parameters<InstrumentChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            s.edit(a.song, by, "Change an instrument", |p| {
                let id = instrument(p, &a.instrument)?;
                if a.remove {
                    return p.remove_channel(id);
                }
                let output = a.output.map(|o| mixer(p, &o)).transpose()?;
                let c = p.channel_mut(id)?;
                if let Some(x) = a.name { c.name = x }
                if let Some(x) = a.gain_db { c.gain_db = x }
                if let Some(x) = a.pan { c.pan = x.clamp(-1.0, 1.0) }
                if let Some(x) = a.mute { c.mute = x }
                if let Some(x) = a.solo { c.solo = x }
                if let Some([r, g, b]) = a.color { c.color = kanade_core::Color(r, g, b) }
                if let Some(x) = output { c.output = x }
                if a.settings.is_some() || a.program.is_some() || a.bank.is_some() {
                    match Arc::make_mut(&mut c.instrument) {
                        Instrument::Synth(x) => *x = merge(x, a.settings.unwrap_or_default(), "the synth")?,
                        Instrument::Sampler { envelope, .. } => *envelope = split_envelope(a.settings, envelope)?,
                        Instrument::SoundFont { path, bank, program } => {
                            let (b, n) = (a.bank.unwrap_or(*bank), a.program.unwrap_or(*program));
                            check_font(path, b, n)?;
                            (*bank, *program) = (b, n);
                        }
                        Instrument::Plugin(_) => return fail("Change a plugin with plugin_set or in its window"),
                    }
                }
                Ok(())
            })?;
            Ok("Changed".into())
        })
        .await
    }

    #[tool(description = "Write notes into a pattern, for one or more instruments at once. An instrument's earlier notes in the pattern are replaced unless `add` is set")]
    async fn pattern_write(&self, Parameters(a): Parameters<PatternWrite>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let mut t = String::new();
            finite(&[a.length])?;
            s.edit(a.song, by, "Write notes", |p| {
                let id = match (pattern(p, &a.pattern), &a.pattern) {
                    (Ok(id), _) => id,
                    (Err(_), Which::Name(n)) if n.parse::<u32>().is_err() => p.add_pattern(n, 0.0),
                    (Err(e), _) => return Err(e),
                };
                let mut fresh: Vec<Note> = vec![];
                let mut replaced: Vec<Id> = vec![];
                for part in &a.parts {
                    let c = instrument(p, &part.instrument)?;
                    let v = part.velocity.unwrap_or(90).clamp(1, 127);
                    if !(part.start >= 0.0 && part.start.is_finite()) {
                        return fail("`start` must be 0 or more");
                    }
                    if !part.add && !replaced.contains(&c) {
                        replaced.push(c);
                    }
                    let from = fresh.len();
                    let mut lasts = 0f64;
                    if let Some(m) = &part.melody {
                        let (n, l) = notation::melody(m, c, part.start, v)?;
                        fresh.extend(n);
                        lasts = l;
                        let bar = p.beats_per_bar as f64;
                        for (i, _) in m.match_indices('|') {
                            let at = part.start + notation::melody(&m[..i], c, 0.0, v)?.1;
                            if ((at / bar).round() * bar - at).abs() > 0.02 {
                                let _ = writeln!(t, "CHECK: in {} a bar line stands at beat {}, but bars last {}", p.channel(c)?.name, num(at), num(bar));
                                break;
                            }
                        }
                    }
                    if let Some(row) = &part.chords {
                        let row = chord_row(row)?;
                        let beats = part.chord_beats.unwrap_or(p.beats_per_bar as f64);
                        let mut n = compose::play_chords(&row, c, part.style.as_deref().unwrap_or("held"), beats, part.middle.unwrap_or(60).clamp(24, 108), v)?;
                        n.iter_mut().for_each(|n| n.start += part.start);
                        fresh.extend(n);
                        lasts = lasts.max(beats * row.len() as f64);
                    }
                    for (pitch, line) in part.drums.iter().flatten() {
                        let Some(line) = line.as_str() else { return fail("Each drum line must be text") };
                        let step = part.step.unwrap_or(0.25);
                        if !(step > 0.0 && step.is_finite()) {
                            return fail("`step` must be above 0");
                        }
                        let (n, l) = notation::steps(line, c, part.start, step, theory::parse_note(pitch)?, v)?;
                        fresh.extend(n);
                        lasts = lasts.max(l);
                    }
                    for n in &mut fresh[from..] {
                        let x = n.pitch as i32 + part.transpose;
                        n.pitch = u8::try_from(x).ok().filter(|x| *x < 128).ok_or_else(|| Error("transpose moves notes out of range".into()))?;
                    }
                    let _ = writeln!(t, "{}: {} notes over {} beats", p.channel(c)?.name, fresh.len() - from, num(lasts));
                }
                let bar = p.beats_per_bar as f64;
                let q = p.pattern_mut(id)?;
                q.notes.retain(|n| !replaced.contains(&n.channel));
                q.notes.extend(fresh);
                q.sort();
                let end = q.notes.iter().map(Note::end).fold(0.0, f64::max);
                q.length = match a.length {
                    Some(l) if l > 0.0 => l,
                    Some(_) => return fail("`length` must be above 0"),
                    None => q.length.max(((end / bar - 1e-6).ceil() * bar).max(bar)),
                };
                let _ = write!(t, "Pattern [{id}] {} is {} beats long", q.name, num(q.length));
                if end > q.length + 1e-6 {
                    let _ = write!(t, "; notes after that are not heard (the last ends at {})", num(end));
                }
                Ok(())
            })?;
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "The notes of a pattern, in the notation pattern_write takes", annotations(read_only_hint = true))]
    async fn pattern_read(&self, Parameters(a): Parameters<PatternRead>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let p = s.song(a.song)?.project();
            let q = p.pattern(pattern(&p, &a.pattern)?)?;
            let only = a.instrument.map(|i| instrument(&p, &i)).transpose()?;
            let mut t = format!("[{}] {}, {} beats\n", q.id, q.name, num(q.length));
            for c in p.channels.iter().filter(|c| only.is_none_or(|o| o == c.id)) {
                for (i, line) in text::melody(q, c.id, p.beats_per_bar, p.key.is_some_and(|k| k.flats())).iter().enumerate() {
                    let _ = writeln!(t, "{}{}: {line}", c.name, if i > 0 { format!(" (voice {})", i + 1) } else { String::new() });
                }
            }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Change notes that exist: transpose, move, stretch, make human, swell, quantize, copy, delete; or rename or remove a pattern")]
    async fn pattern_shape(&self, Parameters(a): Parameters<PatternShape>, call: Call) -> Out {
        self.run(call, move |s, by| {
            finite(&[a.from, a.to, a.shift, a.stretch, a.lengths, a.strength, a.quantize, a.humanize, a.length])?;
            let mut t = String::new();
            s.edit(a.song, by, "Shape a pattern", |p| {
                let mut id = pattern(p, &a.pattern)?;
                if a.remove {
                    return p.remove_pattern(id);
                }
                if let Some(name) = &a.copy_as {
                    let mut q = (**p.pattern(id)?).clone();
                    id = p.new_id();
                    (q.id, q.name) = (id, name.clone());
                    p.patterns.push(Arc::new(q));
                }
                let only = a.instrument.map(|i| instrument(p, &i)).transpose()?;
                let key = p.key;
                if a.fit_key && key.is_none() {
                    return fail("The song has no key yet. Set it with song_change");
                }
                let q = p.pattern_mut(id)?;
                let (from, to) = (a.from.unwrap_or(0.0), a.to.unwrap_or(f64::INFINITY));
                let all = only.is_none() && a.from.is_none() && a.to.is_none();
                let chosen = |n: &Note| only.is_none_or(|o| o == n.channel) && n.start >= from - 1e-9 && n.start < to - 1e-9;
                let count = q.notes.iter().filter(|n| chosen(n)).count();
                if a.delete_notes {
                    q.notes.retain(|n| !chosen(n));
                    t = format!("{count} notes removed");
                    return Ok(());
                }
                let (first, last) = q.notes.iter().filter(|n| chosen(n)).fold((f64::INFINITY, 0f64), |x, n| (x.0.min(n.start), x.1.max(n.start)));
                let mut seed = 0x9e37_79b9u32 ^ (id.wrapping_mul(2_654_435_761));
                let mut random = || {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    // Two together lean towards the middle, as people do.
                    ((seed & 0xffff) as f64 + (seed >> 16) as f64) / 65535.0 - 1.0
                };
                let positive = |x: f64, what: &str| if x > 0.0 { Ok(x) } else { fail(format!("`{what}` must be above 0")) };
                for n in q.notes.iter_mut().filter(|n| chosen(n)) {
                    if let Some(x) = a.transpose {
                        n.pitch = (n.pitch as i32 + x).clamp(0, 127) as u8;
                    }
                    if let Some(k) = key.filter(|_| a.fit_key) {
                        n.pitch = (0..12i32).flat_map(|d| [n.pitch as i32 - d, n.pitch as i32 + d]).find(|x| (0..128).contains(x) && k.contains(*x as u8)).unwrap_or(n.pitch as i32) as u8;
                    }
                    let mut v = n.velocity as f64;
                    if let Some([x, y]) = a.swell {
                        v *= x + (y - x) * if last > first { (n.start - first) / (last - first) } else { 0.0 };
                    }
                    v *= a.strength.unwrap_or(1.0);
                    if let Some(x) = a.stretch {
                        let x = positive(x, "stretch")?;
                        n.start = from + (n.start - from) * x;
                        n.length *= x;
                    }
                    if let Some(g) = a.quantize {
                        let g = positive(g, "quantize")?;
                        n.start = (n.start / g).round() * g;
                    }
                    n.length *= positive(a.lengths.unwrap_or(1.0), "lengths")?;
                    n.start += a.shift.unwrap_or(0.0);
                    if let Some(h) = a.humanize {
                        n.start += random() * 0.03 * h;
                        v *= 1.0 + random() * 0.14 * h;
                    }
                    n.start = n.start.max(0.0);
                    n.velocity = v.round().clamp(1.0, 127.0) as u8;
                }
                if let (Some(x), true) = (a.stretch, all) { q.length *= x }
                if let Some(l) = a.length { q.length = positive(l, "length")? }
                if let Some(n) = a.rename { q.name = n }
                q.sort();
                t = format!("{count} notes changed in [{id}] {}, {} beats", q.name, num(q.length));
                Ok(())
            })?;
            Ok(if t.is_empty() { "Removed".into() } else { t }.into())
        })
        .await
    }

    #[tool(description = "Place patterns or sound files on the playlist")]
    async fn clips_place(&self, Parameters(a): Parameters<ClipsPlace>, call: Call) -> Out {
        self.run(call, move |s, by| {
            // Files are read before the song is locked, so nobody waits for the disk.
            let mut lengths = std::collections::HashMap::new();
            for f in a.clips.iter().filter_map(|c| c.audio.as_ref()) {
                if !lengths.contains_key(f) {
                    lengths.insert(f.clone(), Sample::read(f)?.seconds());
                }
            }
            let ids = s.edit(a.song, by, "Place clips", |p| {
                let mut ids = vec![];
                for c in a.clips {
                    finite(&[Some(c.start), c.length, Some(c.offset), c.fade_in, c.fade_out])?;
                    if c.start < 0.0 || c.offset < 0.0 || c.length.is_some_and(|l| l <= 0.0) {
                        return fail("start and offset must be 0 or more, and length above 0");
                    }
                    let place = match (track(p, &c.track), &c.track) {
                        (Ok(t), _) => t,
                        (Err(_), Which::Name(n)) if n.parse::<u32>().is_err() => p.add_track(n),
                        (Err(e), _) => return Err(e),
                    };
                    let (content, whole) = match (c.pattern, c.audio) {
                        (Some(w), None) => {
                            let id = pattern(p, &w)?;
                            (Content::Pattern { pattern: id }, p.pattern(id)?.length)
                        }
                        (None, Some(path)) => {
                            let seconds = lengths[&path];
                            let semitones = c.semitones.unwrap_or(0.0);
                            let wish = c.output.unwrap_or_else(|| Which::Name(p.track(place).map_or("Audio".into(), |t| t.name.clone())));
                            let output = match (mixer(p, &wish), &wish) {
                                (Ok(o), _) => o,
                                (Err(_), Which::Name(n)) => p.add_mixer_track(n),
                                (Err(e), _) => return Err(e),
                            };
                            let clock = p.clock();
                            let whole = clock.beat(clock.seconds(c.start) + seconds / 2f64.powf(semitones as f64 / 12.0)) - c.start;
                            (Content::Audio { path, seconds, gain_db: c.gain_db.unwrap_or(0.0), fade_in: c.fade_in.unwrap_or(0.0).max(0.0), fade_out: c.fade_out.unwrap_or(0.0).max(0.0), output, semitones }, whole)
                        }
                        _ => return fail("Each clip needs either `pattern` or `audio`"),
                    };
                    let id = p.add_clip(place, c.start, c.length.unwrap_or((whole - c.offset).max(0.01)), content)?;
                    p.clip_mut(id)?.offset = c.offset;
                    ids.push(id);
                }
                Ok(ids)
            })?;
            Ok(format!("Placed clips {ids:?}").into())
        })
        .await
    }

    #[tool(description = "Move, copy, trim, mute or remove clips")]
    async fn clips_change(&self, Parameters(a): Parameters<ClipsChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            finite(&[a.move_by, a.length, a.offset, a.fade_in, a.fade_out])?;
            let ids = s.edit(a.song, by, if a.remove { "Remove clips" } else { "Change clips" }, |p| {
                a.clips.iter().try_for_each(|c| p.clip(*c).map(|_| ()))?;
                if a.remove {
                    p.clips.retain(|c| !a.clips.contains(&c.id));
                    return Ok(vec![]);
                }
                let place = a.track.map(|t| track(p, &t)).transpose()?;
                let shows = a.pattern.map(|q| pattern(p, &q)).transpose()?;
                let goes = a.output.map(|o| mixer(p, &o)).transpose()?;
                let mut ids = a.clips.clone();
                if a.copy {
                    for i in &mut ids {
                        let mut c = p.clip(*i)?.clone();
                        c.id = p.new_id();
                        *i = c.id;
                        p.clips.push(c);
                    }
                }
                for i in &ids {
                    let c = p.clip_mut(*i)?;
                    if let Some(x) = a.move_by { c.start += x }
                    if let Some(x) = place { c.track = x }
                    if let Some(x) = a.length { c.length = x }
                    if let Some(x) = a.offset { c.offset = x }
                    if let Some(x) = a.mute { c.mute = x }
                    if c.start < 0.0 || c.length <= 0.0 || c.offset < 0.0 {
                        return fail("That would put a clip before the start, or leave it empty");
                    }
                    if let (Content::Pattern { pattern }, Some(x)) = (&mut c.content, shows) { *pattern = x }
                    if let Content::Audio { gain_db, fade_in, fade_out, semitones, output, .. } = &mut c.content {
                        if let Some(x) = a.semitones { *semitones = x.clamp(-48.0, 48.0) }
                        if let Some(x) = goes { *output = x }
                        if let Some(x) = a.gain_db { *gain_db = x }
                        if let Some(x) = a.fade_in { *fade_in = x.max(0.0) }
                        if let Some(x) = a.fade_out { *fade_out = x.max(0.0) }
                    }
                }
                Ok(ids)
            })?;
            Ok(if ids.is_empty() { "Removed".into() } else { format!("Changed clips {ids:?}") }.into())
        })
        .await
    }

    #[tool(description = "Rename, mute, solo, reorder or remove a playlist track")]
    async fn track_change(&self, Parameters(a): Parameters<TrackChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            s.edit(a.song, by, "Change a playlist track", |p| {
                let id = track(p, &a.track)?;
                if a.remove {
                    return p.remove_track(id);
                }
                let t = p.track_mut(id)?;
                if let Some(x) = a.rename { t.name = x }
                if let Some(x) = a.mute { t.mute = x }
                if let Some(x) = a.solo { t.solo = x }
                if let Some([r, g, b]) = a.color { t.color = kanade_core::Color(r, g, b) }
                if let (Some(to), Some(at)) = (a.position, p.tracks.iter().position(|t| t.id == id)) {
                    let t = p.tracks.remove(at);
                    p.tracks.insert(to.min(p.tracks.len()), t);
                }
                Ok(())
            })?;
            Ok("Changed".into())
        })
        .await
    }

    #[tool(description = "Set a mixer track's level, pan, mute, solo, output and sends; make a shared track; or remove one")]
    async fn mixer_change(&self, Parameters(a): Parameters<MixerChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let id = s.edit(a.song, by, "Change the mixer", |p| {
                let id = match (mixer(p, &a.track), &a.track) {
                    (Ok(t), _) => t,
                    (Err(_), Which::Name(n)) if !a.remove && n.parse::<u32>().is_err() => p.add_mixer_track(n),
                    (Err(e), _) => return Err(e),
                };
                if a.remove {
                    return p.remove_mixer_track(id).map(|_| id);
                }
                if let Some(o) = a.output {
                    let to = mixer(p, &o)?;
                    if id == MASTER || p.would_loop(id, to) {
                        return fail("Sound would run in a circle that way");
                    }
                    p.mixer_track_mut(id)?.output = Some(to);
                }
                for x in a.sends.unwrap_or_default() {
                    let to = mixer(p, &x.to)?;
                    if x.gain_db.is_some() && (id == MASTER || p.would_loop(id, to)) {
                        return fail("Sound would run in a circle that way");
                    }
                    let sends = &mut p.mixer_track_mut(id)?.sends;
                    sends.retain(|s| s.to != to);
                    sends.extend(x.gain_db.map(|gain_db| kanade_core::Send { to, gain_db }));
                }
                let t = p.mixer_track_mut(id)?;
                if let Some(x) = a.rename { t.name = x }
                if let Some(x) = a.gain_db { t.gain_db = x.min(24.0) }
                if let Some(x) = a.pan { t.pan = x.clamp(-1.0, 1.0) }
                if let Some(x) = a.mute { t.mute = x }
                if let Some(x) = a.solo { t.solo = x }
                p.tidy();
                Ok(id)
            })?;
            Ok(format!("Mixer track [{id}] is set").into())
        })
        .await
    }

    #[tool(description = "Put an effect or plugin on a mixer track. Mastering: effects on \"Master\", ending with a limiter")]
    async fn effect_add(&self, Parameters(a): Parameters<EffectAdd>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let kind = match EffectKind::preset(&a.effect) {
                Some(k) => merge(&k, a.settings.unwrap_or_default(), &a.effect)?,
                None => EffectKind::Plugin(plugin_named(s, &a.effect)?),
            };
            let is_plugin = matches!(kind, EffectKind::Plugin(_));
            let about = text::effect(&kind);
            let id = s.edit(a.song, by, &format!("Add {}", a.effect), |p| {
                let t = mixer(p, &a.track)?;
                let id = p.add_effect(t, kind, a.position)?;
                p.effect_mut(id)?.mix = a.mix.unwrap_or(1.0).clamp(0.0, 1.0);
                Ok(id)
            })?;
            let t = format!("Effect [{id}] {about}");
            if is_plugin { loaded(s, a.song, t) } else { Ok(t.into()) }
        })
        .await
    }

    #[tool(description = "Change, switch off, move or remove an effect")]
    async fn effect_change(&self, Parameters(a): Parameters<EffectChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let t = s.edit(a.song, by, "Change an effect", |p| {
                let e = p.effect_mut(a.effect)?;
                if let Some(x) = a.settings {
                    if matches!(*e.kind, EffectKind::Plugin(_)) {
                        return fail("Change a plugin with plugin_set or in its window");
                    }
                    e.kind = Arc::new(merge(&*e.kind, x, "the effect")?);
                }
                if let Some(x) = a.mix { e.mix = x.clamp(0.0, 1.0) }
                if let Some(x) = a.enabled { e.enabled = x }
                let about = text::effect(&e.kind);
                if a.remove || a.position.is_some() {
                    for t in &mut p.mixer {
                        if let Some(i) = t.effects.iter().position(|e| e.id == a.effect) {
                            let e = t.effects.remove(i);
                            if !a.remove {
                                t.effects.insert(a.position.unwrap_or(i).min(t.effects.len()), e);
                            }
                        }
                    }
                    p.tidy();
                }
                Ok(if a.remove { "Removed".into() } else { about })
            })?;
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Let a level, pan, send, effect mix or plugin parameter change over time. Replaces earlier points for the same thing")]
    async fn automation_set(&self, Parameters(a): Parameters<Automate>, call: Call) -> Out {
        self.run(call, move |s, by| {
            s.edit(a.song, by, "Automate", |p| {
                let owner = |p: &Project| match &a.of {
                    Which::Id(i) => Ok(*i),
                    w => instrument(p, w),
                };
                let target = match a.what {
                    Aim::InstrumentGain => Target::ChannelGain { channel: instrument(p, &a.of)? },
                    Aim::InstrumentPan => Target::ChannelPan { channel: instrument(p, &a.of)? },
                    Aim::MixerGain => Target::TrackGain { track: mixer(p, &a.of)? },
                    Aim::MixerPan => Target::TrackPan { track: mixer(p, &a.of)? },
                    Aim::Send => {
                        let to = mixer(p, a.to.as_ref().ok_or_else(|| Error("Give `to`".into()))?)?;
                        let track = mixer(p, &a.of)?;
                        if !p.mixer_track(track)?.sends.iter().any(|s| s.to == to) {
                            return fail("There is no such send yet. Make it with mixer_change");
                        }
                        Target::SendGain { track, to }
                    }
                    Aim::EffectMix => Target::EffectMix { effect: owner(p)? },
                    Aim::PluginParam => Target::PluginParam { owner: owner(p)?, param: a.param.ok_or_else(|| Error("Give `param`".into()))? },
                };
                if a.points.iter().flatten().any(|v| !v.is_finite()) || a.points.iter().any(|x| x[0] < 0.0) {
                    return fail("Beats must be 0 or more, and all numbers finite");
                }
                p.automation.retain(|x| x.target != target);
                if !a.points.is_empty() {
                    let mut points: Vec<(f64, f32)> = a.points.iter().map(|x| (x[0], x[1] as f32)).collect();
                    points.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let id = p.new_id();
                    p.automation.push(Automation { id, target, points });
                    let before = p.automation.len();
                    p.tidy();
                    if p.automation.len() < before {
                        return fail("What this should move does not exist");
                    }
                }
                Ok(())
            })?;
            Ok("Automation is set".into())
        })
        .await
    }

    #[tool(description = "Installed VST3 plugins by kind", annotations(read_only_hint = true))]
    async fn plugins_list(&self, Parameters(a): Parameters<Search>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let find = a.search.unwrap_or_default().to_lowercase();
            let mut groups: Vec<(&str, Vec<String>)> = vec![];
            let mut count = 0;
            for x in kanade_plugins::library(&s.settings.get().plugin_folders) {
                if a.instruments.is_some_and(|i| x.instrument.is_some_and(|y| y != i)) || !format!("{} {}", x.name, x.group).to_lowercase().contains(&find) { continue }
                count += 1;
                match groups.iter_mut().find(|g| g.0 == x.group) { Some(g) => g.1.push(x.name), None => groups.push((x.group, vec![x.name])) }
            }
            Ok(format!("{count} plugins\n{}", groups.iter().map(|(g, n)| format!("{g}: {}", n.join(", "))).collect::<Vec<_>>().join("\n")).into())
        })
        .await
    }

    #[tool(description = "Parameters of a plugin with their values", annotations(read_only_hint = true))]
    async fn plugin_params(&self, Parameters(a): Parameters<PluginParams>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let remote = remote(s, a.song, a.of)?;
            let words: Vec<String> = a.search.unwrap_or_default().to_lowercase().split_whitespace().map(str::to_owned).collect();
            let hits: Vec<_> = remote.params()?.into_iter().filter(|p| words.iter().all(|w| p.name.to_lowercase().contains(w))).collect();
            let mut t = format!("{}: {} parameters match\n", remote.info.name, hits.len());
            for p in hits.iter().take(a.limit.unwrap_or(60)) {
                let _ = writeln!(t, "[{}] {} = {:.3} ({})", p.id, p.name, p.value, p.text);
            }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Move a plugin's knobs. Values run from 0 to 1; the answer shows what each means")]
    async fn plugin_set(&self, Parameters(a): Parameters<PluginSet>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let remote = remote(s, a.song, a.of)?;
            let list = remote.params()?;
            let ids: Vec<(Id, f64)> = a.params.iter().map(|k| Ok((find(&k.param, list.iter().map(|p| (p.id, p.name.as_str())), "parameter").map_err(|_| Error(format!("There is no single parameter {:?}. Look it up with plugin_params", k.param)))?, k.value))).collect::<Result<_>>()?;
            let mut t = String::new();
            for (id, v) in ids {
                let name = list.iter().find(|p| p.id == id).map_or("?", |p| &p.name);
                let _ = writeln!(t, "{name} = {}", remote.set(id, v)?);
            }
            s.live(a.song)?.collect(&*s.song(a.song)?, by);
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Open or close a plugin's own window on the user's screen, for example so the user can choose a sound. Only when the user expects it")]
    async fn plugin_window(&self, Parameters(a): Parameters<PluginWindow>, call: Call) -> Out {
        self.run(call, move |s, _| {
            if a.restart { s.live(a.song)?.reopen(a.of) }
            let r = remote(s, a.song, a.of)?;
            if a.open { r.show(&r.info.name)? } else { r.hide()? }
            Ok(if a.open { "The window is open" } else { "The window is closed" }.into())
        })
        .await
    }

    #[tool(description = "Name the chords of the song or a pattern, guess the key, and point out clashes and notes outside the key", annotations(read_only_hint = true))]
    async fn harmony(&self, Parameters(a): Parameters<Harmony>, call: Call) -> Out {
        self.run(call, move |s, _| {
            finite(&[a.from, a.to, a.grid])?;
            let p = s.song(a.song)?.project();
            let (mut notes, length) = match &a.pattern {
                Some(w) => {
                    let q = p.pattern(pattern(&p, w)?)?;
                    (q.notes.clone(), q.length)
                }
                None => (midi::song_notes(&p), p.end()),
            };
            let without = a.without.iter().map(|w| instrument(&p, w)).collect::<Result<Vec<_>>>()?;
            let (from, to) = (a.from.unwrap_or(0.0).max(0.0), a.to.unwrap_or(length).min(length));
            notes.retain(|n| !without.contains(&n.channel) && n.end() > from && n.start < to);
            if notes.is_empty() || to <= from {
                return fail("There are no notes there");
            }
            notes.iter_mut().for_each(|n| n.start -= from);
            let grid = a.grid.unwrap_or(p.beats_per_bar as f64);
            if grid < 0.05 {
                return fail("`grid` is too small");
            }
            let guesses = theory::guess_keys(&notes);
            let key = p.key.or(guesses.first().map(|k| k.0));
            let flats = key.is_some_and(|k| k.flats());
            let mut t = format!("Key {}: {}. The notes fit best: {}\n", if p.key.is_some() { "set" } else { "guessed" }, key.map_or("?".into(), |k| k.name()), guesses.iter().map(|(k, x)| format!("{} ({:.0}% inside)", k.name(), x * 100.0)).collect::<Vec<_>>().join(", "));
            let spans = theory::chords(&notes, to - from, grid);
            t += "Chords (from beat): ";
            t += &spans.iter().map(|x| {
                let c = x.chord.map_or("-".into(), |c| {
                    let n = key.and_then(|k| c.numeral(k)).map_or(String::new(), |n| format!(" ({n})"));
                    c.name(flats) + &n
                });
                format!("{} {c}", num(x.start + from))
            }).collect::<Vec<_>>().join(" | ");
            let clashes = theory::clashes(&notes, &spans, flats);
            let _ = write!(t, "\nClashes on strong beats: {}", if clashes.is_empty() { "none".into() } else { clashes.iter().take(20).map(|(b, x)| format!("beat {}: {x}", num(b + from))).collect::<Vec<_>>().join("; ") });
            if let Some(k) = key {
                let mut out: Vec<String> = vec![];
                for n in notes.iter().filter(|n| !k.contains(n.pitch)) {
                    let name = format!("{} at {}", theory::note_name(n.pitch, flats), num(n.start + from));
                    if !out.contains(&name) { out.push(name) }
                }
                let more = out.len().saturating_sub(20);
                out.truncate(20);
                let _ = write!(t, "\nOutside the key: {}{}", if out.is_empty() { "none".into() } else { out.join(", ") }, if more > 0 { format!(" and {more} more") } else { String::new() });
            }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Play a song through the user's speakers, stop it, or ask where it is. To check your own work use `listen`, which is silent")]
    async fn playback(&self, Parameters(a): Parameters<Playback>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let l = s.live(a.song)?;
            if l.status().recording.is_some() && !matches!(a.action, Action::Status) {
                return fail("A recording is running. End it with `record` first");
            }
            if let Some(notes) = &a.notes {
                let p = s.song(a.song)?.project();
                let c = instrument(&p, a.instrument.as_ref().ok_or_else(|| Error("Give `instrument`".into()))?)?;
                let keys = notes.iter().map(|n| theory::parse_note(n)).collect::<Result<Vec<_>>>()?;
                l.ready();
                keys.iter().for_each(|k| l.key(c, *k, Some(0.75)));
                std::thread::sleep(std::time::Duration::from_millis(1000));
                keys.iter().for_each(|k| l.key(c, *k, None));
                return Ok("Played".into());
            }
            if let (Action::Play, Some(q)) = (&a.action, &a.pattern) {
                let q = pattern(&*s.song(a.song)?.project(), q)?;
                l.ready();
                l.play_pattern(q, a.beat.unwrap_or(0.0).max(0.0));
                return Ok("Repeating the pattern until it is stopped".into());
            }
            match a.action {
                Action::Play => {
                    l.ready();
                    l.play(a.beat.map(|b| b.max(0.0)));
                }
                Action::Stop => l.stop(),
                Action::Status => {}
            }
            l.ready();
            let st = l.status();
            let mut t = match a.action {
                Action::Play => "Playing".into(),
                Action::Stop => "Stopped".to_string(),
                Action::Status => format!("{} at beat {}, {:.0}% of the available time used", if st.playing { "Playing" } else { "Stopped" }, num(st.beat), st.load * 100.0),
            };
            let _ = write!(t, " (output: {})", st.device);
            if !st.problems.is_empty() {
                let _ = write!(t, "\nPROBLEMS: {}", st.problems.join("; "));
            }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Record from the user's microphone or other sound input (chosen with `settings`). This listens to the user's room: start it only when the user has asked for it, and stop it when done")]
    async fn record(&self, Parameters(a): Parameters<Record>, call: Call) -> Out {
        self.run(call, move |s, by| {
            finite(&[a.from])?;
            Ok(match a.action {
                RecordAction::Start => format!("Recording from {}", s.record(a.song, a.from.map(|b| b.max(0.0)))?),
                RecordAction::Stop => {
                    let r = s.record_end(a.song, by)?;
                    let level = if r.peak < 0.003 { ". It is SILENT: check the input with `settings`" } else if r.peak > 0.99 { ". It was too loud and distorts" } else { "" };
                    format!("Recorded {} s to {}{}{level}", num(r.seconds), r.path.display(), match (r.clip, r.start) { (Some(c), Some(b)) => format!(", placed as clip [{c}] at beat {}", num(b)), _ => String::new() })
                }
                RecordAction::Status => s.live(a.song)?.status().recording.map_or("Not recording".into(), |r| format!("Recording from {} for {} s, level {:.0} dB", r.device, num(r.seconds), 20.0 * r.level.max(1e-5).log10())),
            }.into())
        })
        .await
    }

    #[tool(description = "Ideas and checks while composing: chord rows by mood, what could come next, chords for a melody, or a look over the notes. Write chords with pattern_write `chords`", annotations(read_only_hint = true))]
    async fn compose(&self, Parameters(a): Parameters<Compose>, call: Call) -> Out {
        self.run(call, move |s, _| {
            finite(&[a.grid])?;
            let p = s.song(a.song)?.project();
            let bar = p.beats_per_bar as f64;
            let (mut notes, length) = match &a.pattern {
                Some(w) => { let q = p.pattern(pattern(&p, w)?)?; (q.notes.clone(), q.length) }
                None => (midi::song_notes(&p), p.end()),
            };
            if let Some(i) = &a.instrument { let i = instrument(&p, i)?; notes.retain(|n| n.channel == i) }
            let guess = || theory::guess_keys(&notes).first().map(|k| k.0);
            let key = match &a.key { Some(k) => Some(theory::Key::parse(k)?), None => p.key.or_else(guess) };
            let need = || key.ok_or_else(|| Error("Give `key`: the song has none and no notes to guess it from".into()));
            let names = |c: &[theory::Chord]| c.iter().map(|c| c.name(key.is_some_and(|k| k.flats()))).collect::<Vec<_>>().join(" ");
            let grid = a.grid.unwrap_or(bar);
            if grid < 0.25 { return fail("`grid` must be at least 0.25") }
            let t = match a.want {
                Idea::Rows => {
                    let k = need()?;
                    let rows = compose::rows(k, a.mood.as_deref());
                    if rows.is_empty() { return fail(format!("There is no such mood. There are: {}", compose::moods().join(", "))) }
                    format!("In {}\n{}", k.name(), rows.iter().map(|r| format!("{} - {}: {}", r.mood, r.name, names(&r.chords))).collect::<Vec<_>>().join("\n"))
                }
                Idea::Next => {
                    let k = need()?;
                    let before = chord_row(a.chords.as_deref().unwrap_or_default())?;
                    format!("In {}, after {}:\n{}", k.name(), if before.is_empty() { "nothing".into() } else { names(&before) }, compose::next(k, &before).iter().map(|(c, t)| format!("{}: {t}", names(&[*c]))).collect::<Vec<_>>().join("\n"))
                }
                Idea::ForMelody => {
                    if notes.is_empty() { return fail("There are no notes there") }
                    let k = need()?;
                    format!("In {}, one chord every {} beats: {}", k.name(), num(grid), names(&compose::harmonize(&notes, k, length, grid)))
                }
                Idea::LookOver => {
                    if notes.is_empty() { return fail("There are no notes there") }
                    let list = compose::look_over(&notes, key, length, bar, p.bpm());
                    if list.is_empty() { "Nothing stands out".into() } else { list.iter().take(40).map(|x| format!("{}beat {}: {}", if x.taste { "(taste) " } else { "" }, num(x.beat), x.text)).collect::<Vec<_>>().join("\n") }
                }
            };
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Read or change Kanade's settings: sound output and input, folders, looks. Without changes it lists them and the devices there are. They are the user's; change them only when asked")]
    async fn settings(&self, Parameters(a): Parameters<Preferences>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let (outs, ins) = (kanade_engine::devices::outputs(), kanade_engine::devices::inputs());
            let pick = |x: &Option<String>, list: &[String]| -> Result<Option<Option<String>>> {
                Ok(match x.as_deref() {
                    None => None,
                    Some("system") => Some(None),
                    Some(n) if list.iter().any(|l| l == n) => Some(Some(n.to_owned())),
                    Some(n) => return fail(format!("There is no \"{n}\". There are: system, {}", list.join(", "))),
                })
            };
            let (output, input) = (pick(&a.output, &outs)?, pick(&a.input, &ins)?);
            let theme = a.theme.as_deref().map(|t| THEMES.iter().position(|x| x.eq_ignore_ascii_case(t)).ok_or_else(|| Error(format!("Themes: {}", THEMES.join(", "))))).transpose()?;
            for f in [&a.add_sound_folder, &a.add_plugin_folder].into_iter().flatten() {
                if !f.is_dir() { return fail(format!("{} is not a folder", f.display())) }
            }
            s.settings.change(|x| {
                if let Some(o) = output { x.output = o }
                if let Some(i) = input { x.input = i }
                if let Some(b) = a.block { x.block = (b > 0).then_some(b.clamp(32, 8192)) }
                if let Some(t) = theme { x.theme = t }
                if let Some(f) = a.follow { x.follow = f }
                for (list, add, take) in [(&mut x.folders, a.add_sound_folder, a.remove_sound_folder), (&mut x.plugin_folders, a.add_plugin_folder, a.remove_plugin_folder)] {
                    if let Some(f) = add && !list.contains(&f) { list.push(f) }
                    if let Some(f) = take { list.retain(|x| *x != f) }
                }
            });
            let x = s.settings.get();
            let all = |f: &[PathBuf]| if f.is_empty() { "none".into() } else { f.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join("; ") };
            Ok(format!("output: {} (there are: {})\ninput: {} (there are: {})\nblock: {}\nsound folders: {}\nplugin folders besides the usual: {}\ntheme: {} (there are: {})\nfollow: {}\nrecent songs: {}\nrecordings are kept in {}",
                x.output.as_deref().unwrap_or("system"), outs.join(", "), x.input.as_deref().unwrap_or("system"), ins.join(", "), x.block.map_or("system".into(), |b| b.to_string()), all(&x.folders), all(&x.plugin_folders), THEMES[x.theme.min(THEMES.len() - 1)], THEMES.join(", "), x.follow, all(&x.recent), s.recordings.display()).into())
        })
        .await
    }

    #[tool(description = "Bring something into view in Kanade's window, to show the user what you mean")]
    async fn show(&self, Parameters(a): Parameters<Show>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let p = s.song(a.song)?.project();
            let v = View {
                song: a.song,
                panel: a.panel,
                instrument: a.instrument.map(|x| instrument(&p, &x)).transpose()?,
                pattern: a.pattern.map(|x| pattern(&p, &x)).transpose()?,
                mixer: a.mixer_track.map(|x| mixer(&p, &x)).transpose()?,
            };
            *crate::lock(&s.view) = Some(v);
            Ok("Shown, if the window is open".into())
        })
        .await
    }

    #[tool(description = "Check how a song or a part of it sounds, without playing it aloud: loudness, tone balance, width, level of every mixer track, and a picture (time to the right, pitch upwards from 30 Hz to 16 kHz with lines at 100 Hz, 1 kHz and 10 kHz, level below)", annotations(read_only_hint = true))]
    async fn listen(&self, Parameters(a): Parameters<Listen>, call: Call) -> Out {
        self.run(call, move |s, _| {
            finite(&[a.from, a.to])?;
            let p = s.song(a.song)?.project();
            let range = part(&p, a.from, a.to)?;
            let solo = a.solo.iter().map(|w| mixer(&p, w)).collect::<Result<Vec<_>>>()?;
            let ids: Vec<Id> = p.mixer.iter().map(|t| t.id).filter(|i| *i != MASTER).collect();
            let r = s.render(a.song, &Request { range, tail: if range.is_some() { 0.5 } else { 6.0 }, stems: ids, ..Default::default() }, |p| p.mixer.iter_mut().filter(|t| solo.contains(&t.id)).for_each(|t| t.solo = true), |_| true)?;
            let mut t = format!("{} s heard\n{}\nMixer tracks, loudness in LUFS / peak in dB:", num(r.sound[0].len() as f64 / r.rate as f64), describe(&r.sound, r.rate)?);
            for (id, x) in &r.stems {
                let l = sound::loudness(x, r.rate)?;
                let _ = write!(t, "\n  {}: {}", p.mixer_track(*id)?.name, if l.true_peak <= -90.0 { "silent".into() } else { format!("{:.1} / {:.1}", l.integrated, l.true_peak) });
            }
            if !r.problems.is_empty() {
                let _ = write!(t, "\nPROBLEMS: {}", r.problems.join("; "));
            }
            let pictures = if a.no_picture { vec![] } else { vec![kanade_export::listen::picture(&r.sound, r.rate, 1000, 420)?] };
            Ok(Reply { text: t, pictures })
        })
        .await
    }

    #[tool(description = "Write a song to a sound file, optionally at a chosen loudness, as a seamless loop, or with every mixer track separately")]
    async fn export(&self, Parameters(a): Parameters<Export>, call: Call) -> Out {
        self.run(call, move |s, _| export(s, &a, |_| true).map(Into::into)).await
    }

    #[tool(description = "List the steps made in a song and by whom, undo them, or redo them")]
    async fn history(&self, Parameters(a): Parameters<History>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let song = s.song(a.song)?;
            let mut g = song.lock();
            let n = a.steps.unwrap_or(1);
            let done: Vec<String> = match a.action {
                Travel::Undo => (0..n).map_while(|_| g.undo()).collect(),
                Travel::Redo => (0..n).map_while(|_| g.redo()).collect(),
                Travel::List => {
                    let (steps, at) = g.history();
                    let mut t = String::new();
                    for (i, x) in steps.iter().enumerate().skip(1).rev().take(40) {
                        let who = match &x.author { Author::User => "User", Author::Agent(n) => n };
                        let _ = writeln!(t, "{}{i}. {} ({who})", if i > at { "undone " } else { "" }, x.label);
                    }
                    return Ok(if t.is_empty() { "Nothing has been changed yet".into() } else { t }.into());
                }
            };
            Ok(match (&a.action, done.is_empty()) {
                (Travel::Undo, false) => format!("Undone: {}", done.join(", ")),
                (_, false) => format!("Redone: {}", done.join(", ")),
                _ => "There is nothing left to undo or redo".into(),
            }.into())
        })
        .await
    }

    #[tool(description = "Bring a MIDI file into a song as one pattern with an instrument for each part, placed on the playlist")]
    async fn midi_import(&self, Parameters(a): Parameters<Midi>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let song = midi::read(&std::fs::read(&a.path).map_err(|e| Error(format!("{} cannot be read: {e}", a.path.display())))?)?;
            let sounds = a.soundfont.as_ref().map(|f| font_sounds(std::fs::File::open(f)?)).transpose()?;
            let name = a.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let n = s.edit(a.song, by, "Import MIDI", |p| {
                let (id, parts) = midi::import(p, song, &name, |part| match (&a.soundfont, &sounds) {
                    (Some(path), Some(list)) => {
                        let bank = if part.midi_channel == 9 { 128 } else { 0 };
                        let program = if list.iter().any(|x| x.0 == bank as i32 && x.1 == part.program as i32) { part.program } else { 0 };
                        Instrument::SoundFont { path: path.clone(), bank, program }
                    }
                    _ => Instrument::Synth(Synth::default()),
                })?;
                let t = p.add_track(&name);
                let length = p.pattern(id)?.length;
                p.add_clip(t, 0.0, length, Content::Pattern { pattern: id })?;
                Ok(parts.len())
            })?;
            Ok(format!("{n} parts\n{}", text::overview(&s.song(a.song)?.project())).into())
        })
        .await
    }

    #[tool(description = "Write the song's notes to a MIDI file")]
    async fn midi_export(&self, Parameters(a): Parameters<Midi>, call: Call) -> Out {
        self.run(call, move |s, _| {
            if a.path.exists() {
                return fail(format!("{} exists already. Choose another name", a.path.display()));
            }
            std::fs::write(&a.path, midi::write(&s.song(a.song)?.project()))?;
            Ok(format!("Wrote {}", a.path.display()).into())
        })
        .await
    }

    #[tool(description = "Find recordings and SoundFonts in a folder, or list the sounds of a SoundFont", annotations(read_only_hint = true))]
    async fn sounds_find(&self, Parameters(a): Parameters<SoundsFind>, call: Call) -> Out {
        self.run(call, move |_, _| {
            let (search, most) = (a.search.unwrap_or_default(), a.limit.unwrap_or(80));
            if a.path.is_file() {
                let words: Vec<String> = search.to_lowercase().split_whitespace().map(str::to_owned).collect();
                let list = font_sounds(std::fs::File::open(&a.path)?)?;
                let hits: Vec<String> = list.iter().filter(|x| words.iter().all(|w| x.2.to_lowercase().contains(w))).map(|x| format!("{}:{} {}", x.0, x.1, x.2)).collect();
                return Ok(format!("{} sounds (bank:program name): {}", hits.len(), hits.into_iter().take(most).collect::<Vec<_>>().join(", ")).into());
            }
            let hits = mapping::find(&a.path, &search, most)?;
            let mut t = format!("{} files{}\n", hits.len(), if hits.len() == most { ", maybe more" } else { "" });
            for f in hits {
                let _ = writeln!(t, "{}", f.strip_prefix(&a.path).unwrap_or(&f).display());
            }
            Ok(t.into())
        })
        .await
    }
}

fn tempo_of(list: &[Tempo]) -> Result<Vec<TempoPoint>> {
    let mut out: Vec<TempoPoint> = list.iter().map(|t| TempoPoint { beat: t.beat, bpm: t.bpm }).collect();
    if out.is_empty() || out.iter().any(|t| !(10.0..=999.0).contains(&t.bpm) || !(t.beat >= 0.0 && t.beat.is_finite())) {
        return fail("A tempo must lie between 10 and 999 bpm, at beat 0 or later");
    }
    out.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    out[0].beat = 0.0;
    Ok(out)
}

fn part(p: &Project, from: Option<f64>, to: Option<f64>) -> Result<Option<(f64, f64)>> {
    if from.is_none() && to.is_none() {
        return Ok(None);
    }
    let (a, b) = (from.unwrap_or(0.0).max(0.0), to.unwrap_or(p.end()));
    if b > a { Ok(Some((a, b))) } else { fail(format!("Nothing lies between beats {} and {}", num(a), num(b))) }
}

fn remote(s: &Studio, song: SongId, of: Id) -> Result<Arc<kanade_plugins::Remote>> {
    let live = s.live(song)?;
    let problems = live.ready();
    live.plugins.get(of).ok_or_else(|| Error(format!("[{of}] is not a running plugin. {}", problems.join("; "))))
}

pub use handler::Front;

mod handler {
    use rmcp::model::{DiscoverResult, Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig};
    use rmcp::service::RequestContext;
    use rmcp::{ErrorData, RoleServer, ServerHandler, tool_handler};

    use super::{GUIDE, Server};

    fn info() -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(GUIDE).with_server_info(Implementation::new("kanade", env!("CARGO_PKG_VERSION")))
    }

    #[tool_handler]
    impl ServerHandler for Server {
        fn get_info(&self) -> ServerConfig {
            info()
        }
        async fn discover(&self, call: RequestContext<RoleServer>) -> Result<DiscoverResult, ErrorData> {
            self.meet(&call);
            Ok(DiscoverResult::from_server_info(self.supported_protocol_versions().into_owned(), info()))
        }
    }

    /// Says what Kanade can do while Kanade itself is not running.
    pub struct Front;

    impl ServerHandler for Front {
        fn get_info(&self) -> ServerConfig {
            info()
        }
        async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
            Ok(ListToolsResult::with_all_items(Server::tool_router().list_all()))
        }
    }
}
