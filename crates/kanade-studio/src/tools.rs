//! Kanade for agents: the tools of its MCP server.

use std::fmt::Write;
use std::marker::Send;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use base64::Engine;
use kanade_core::theory::{self, Key};
use kanade_core::*;
use kanade_engine::{Request, Sample};
use kanade_export as sound;
use rmcp::handler::server::common::{AsRequestContext, FromContextPart};
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::export::describe;
use crate::text::{self, num};
use crate::mapping::font_sounds;
use crate::jobs::Reply;
use crate::settings::{RATES, THEMES};
use crate::connect::Assistant;
use crate::{Studio, View, mapping};

const GUIDE: &str = "Kanade is a music studio. Several songs can be open at once, and several agents can work at the same time: every tool takes `song`, the number that song_create, song_open or songs_list gives. Work only on your own song unless asked otherwise.

HOW A SONG IS BUILT
Each track has one sound, one level and its own effects: an instrument, or recordings. Patterns hold notes; a pattern placed on a track is played by that track's instrument. Shared tracks only collect sound from others, such as one reverb (\"Hall\") that several tracks send to; everything ends in \"Master\". Tracks can be grouped into layers, such as rhythm, melody or voices, to be heard, levelled and exported as one. Scenes are named states of the layers, such as calm or full, and can follow each other in a run. A collection is a folder of songs that share themes, sounds and style sheets. Times are in beats (quarter notes) from 0; levels in dB; pan from -1 to 1. Things can be named by their number or by their exact name.

NOTES
Melody text: `D5:1.5 E5:.5 | F5 r:2 A5@110 [D4 F4 A4]:4`. A note, `:` length in beats (kept until changed), `@` strength 1-127 for that note, `r` a rest, [ ] a chord, `|` only for reading. C4 is middle C (60).
Pitch can move within a note: `~E5` slides on from the note before in one breath, `D5<-2` slides in from two semitones below, `D5>-1` falls away at its end, `D5:4^6` swells by 6 dB and lets go, `D5:2%30` has vibrato (hundredths of a semitone). `/` adds beats: `<-2/.5`, `%30/1` for vibrato that begins after a beat. Flutes, voices and bowed strings need this to sound alive; pattern_shape `bend` adds it to notes that exist.
Chord rows: `chords`, such as Am F C G, with a `style`; `compose` suggests some by mood, finds chords for a melody, and looks notes over.
Drum text: `X..x o...`, one character per step: X accent, x normal, o soft, `.` nothing.

GOOD HABITS
Read the song with song_read before changing it. Check harmony with `harmony`, see a melody as a line with `tune_look`, and find faults with `check`. Try every new sound with `sound_try`: it says whether it is in tune and what a listener would notice, such as a wobble; with `beside`, a recording of the real instrument, also what would bring it closer. Set how loud and how near tracks are with `balance` instead of guessing faders, see with `covered` which track hides which, and with `sections_listen` how sections differ. Look closer with `listen`: it measures loudness and tone balance and returns a picture of the sound. Every change is one undoable step. Before larger changes keep a `version`; when taste decides, offer two to four ideas with `proposal`, then `wait_for_user`: they hear each and choose, and you hear why. `alternatives` keeps several in the song itself. For many similar changes or calculated notes and curves write a `script`; for a sound of your own begin with a ready-made one (sounds_find without a path, by mood or use) and change its nodes with patch_change, looking with patch_look at what each gives. `compare` measures the song beside a piece the user likes; `origins` keeps the makers and licences of its sounds. `models` adds trained networks, such as one that writes down a hummed tune. Real instruments need varied strength, breathing space and small timing differences (pattern_shape `perform`, for every part once its notes are right). Give each instrument its own register, and place it near or far with level, EQ and a send to a shared reverb. When they say this or here, `user_focus` tells what they have chosen in the window. The user can leave comments on parts of the song: song_read lists the open ones, comments_read shows the notes they are about. Do what they ask, answer with comment_write what you changed, and leave closing them to the user. You can also leave comments yourself, to ask or to point something out. Save with song_save; unsaved work is only kept as a recovery copy.
Long work, such as an export: give any tool `background`: true and it answers at once with a job number for `jobs`, so other work can go on.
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

/// A track with an instrument.
fn player(p: &Project, w: &Which) -> Result<Id> {
    let id = track(p, w)?;
    match p.track(id)? {
        t if t.instrument().is_some() => Ok(id),
        t => fail(format!("{} has no instrument, so it cannot play notes. With one there are: {}", t.name, p.rows().filter(|t| t.instrument().is_some()).map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "))),
    }
}
fn pattern(p: &Project, w: &Which) -> Result<Id> {
    find(w, p.patterns.iter().map(|c| (c.id, c.name.as_str())), "pattern")
}
fn track(p: &Project, w: &Which) -> Result<Id> {
    find(w, p.tracks.iter().map(|c| (c.id, c.name.as_str())), "track")
}
fn scene(p: &Project, w: &Which) -> Result<Id> {
    find(w, p.scenes.iter().map(|c| (c.id, c.name.as_str())), "scene")
}
fn run_of(p: &Project, w: &Which) -> Result<Id> {
    find(w, p.runs.iter().map(|c| (c.id, c.name.as_str())), "run of scenes")
}
fn order_of(p: &Project, w: &Which) -> Result<Id> {
    find(w, p.orders.iter().map(|c| (c.id, c.name.as_str())), "order of sections")
}
/// All notes of the song or of one pattern, with the tracks that play them, and their length.
fn notes_of(p: &Project, w: &Option<Which>) -> Result<(Vec<(Id, Note)>, f64)> {
    Ok(match w {
        Some(w) => {
            let q = p.pattern(pattern(p, w)?)?;
            let on = p.clips.iter().find(|c| c.pattern() == Some(q.id)).map_or(0, |c| c.track);
            (q.notes.iter().map(|n| (on, *n)).collect(), q.length)
        }
        None => (midi::song_notes(p).into_iter().filter(|n| p.track(n.0).is_ok_and(|t| !t.mute)).collect(), p.end()),
    })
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

/// Reads a patch and names what is wrong with it.
fn patch_from(v: Option<Map<String, Value>>, effect: bool) -> Result<kanade_core::Patch> {
    /// The first name in `given` that was not understood.
    fn lost(given: &Value, read: &Value) -> Option<String> {
        match (given, read) {
            (Value::Object(g), Value::Object(r)) => g.iter().find_map(|(k, v)| match r.get(k) { Some(x) => lost(v, x), None => (!v.is_null() && v != "" && v != &serde_json::json!([]) && v != &serde_json::json!({})).then(|| k.clone()) }),
            (Value::Array(g), Value::Array(r)) => g.iter().zip(r).find_map(|(a, b)| lost(a, b)),
            _ => None,
        }
    }
    let Some(v) = v.map(Value::Object) else { return fail("Give `patch`") };
    let p: kanade_core::Patch = serde_json::from_value(v.clone()).map_err(|e| Error(format!("This is no patch: {e}")))?;
    if let Some(k) = serde_json::to_value(&p).ok().and_then(|r| lost(&v, &r)) { return fail(format!("\"{k}\" means nothing at this place of a patch")) }
    p.program(effect)?;
    Ok(p)
}

fn turn_knobs(p: &mut kanade_core::Patch, settings: Map<String, Value>) -> Result<()> {
    settings.iter().try_for_each(|(k, v)| p.turn(k, v.as_f64().ok_or_else(|| Error(format!("{k} needs a number")))? as f32))
}

fn chord_row(text: &str) -> Result<Vec<theory::Chord>> {
    text.split(|c: char| c.is_whitespace() || c == '|' || c == ',').filter(|w| !w.is_empty()).map(theory::Chord::parse).collect()
}

fn layer(p: &Project, which: &Which) -> Result<Id> {
    find(which, p.layers.iter().map(|l| (l.id, l.name.as_str())), "layer")
}

fn finite(values: &[Option<f64>]) -> Result<()> {
    if values.iter().flatten().all(|v| v.is_finite()) { Ok(()) } else { fail("Numbers must be finite") }
}

fn plugin_named(s: &Studio, name: &str) -> Result<PluginRef> {
    let path = Path::new(name);
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vst3") || e.eq_ignore_ascii_case("dll")) && path.exists() {
        return Ok(PluginRef::new(path.to_owned(), "", path.file_stem().unwrap_or_default().to_string_lossy()));
    }
    let list = s.plugins();
    let simple = |s: &str| s.to_lowercase().replace(' ', "");
    let called = |n: &str| list.iter().find(|p| simple(&p.name) == simple(n));
    // "Sytrus: Pads/Warm" is one of its ready-made sounds.
    if let (None, Some((of, sound))) = (called(name), name.split_once(':'))
        && let Some(x) = called(of.trim()).filter(|x| !x.sounds.is_empty()) {
            let (want, last) = (simple(sound), |n: &str| simple(n.rsplit('/').next().unwrap_or_default()));
            let one = |f: &dyn Fn(&str) -> bool| { let mut l = x.sounds.iter().filter(|s| f(&s.0)); l.next().filter(|_| l.next().is_none()) };
            let hit = x.sounds.iter().find(|s| simple(&s.0) == want).or_else(|| one(&|n| last(n) == want)).or_else(|| one(&|n| simple(n).contains(&want)));
            return match hit {
                Some(s) => x.with(s),
                None => {
                    let near: Vec<&str> = x.sounds.iter().map(|s| s.0.as_str()).filter(|n| simple(n).contains(&want)).take(30).collect();
                    fail(if near.is_empty() { format!("{} has no sound {:?}. See plugins_list with `search`", x.name, sound.trim()) } else { format!("Which one: {}?", near.join(", ")) })
                }
            };
        }
    match called(name) {
        Some(x) => Ok(x.plugin()),
        None => {
            let near: Vec<&str> = list.iter().map(|p| p.name.as_str()).filter(|n| n.to_lowercase().contains(&name.to_lowercase())).collect();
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
    /// true: as a folder of readable text (also named .kanade), with a file for each track and pattern, for git. false: as a single file again. As before without it.
    pub as_text: Option<bool>,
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
    /// What the section that begins here is for.
    pub purpose: Option<Purpose>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Once,
    Repeat,
    Ending,
    Bridge,
}

impl From<Purpose> for Role {
    fn from(p: Purpose) -> Self {
        match p { Purpose::Once => Self::Once, Purpose::Repeat => Self::Repeat, Purpose::Ending => Self::Ending, Purpose::Bridge => Self::Bridge }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SectionOrder {
    pub song: SongId,
    /// Made when none has this name.
    pub order: Which,
    /// Names of sections, such as ["Intro", "A", "A", "B", "Ending"]. Replaces all.
    pub sections: Option<Vec<String>>,
    pub rename: Option<String>,
    #[serde(default)]
    pub remove: bool,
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
    /// Where sections begin; replaces all. Each lasts until the next.
    pub markers: Option<Vec<Mark>>,
    /// Beats at which the music may be left for something else, usually ends of phrases; replaces all.
    pub exits: Option<Vec<f64>>,
    /// Part to repeat while playing, as [from, to] in beats. Empty turns it off.
    pub loop_beats: Option<Vec<f64>>,
    /// Forget an export recipe.
    pub remove_recipe: Option<String>,
    /// Style sheet of its collection to follow; `check` compares with it. "" for none.
    pub style: Option<String>,
    /// Assistants make proposals instead of changing the song. Off unless the user asks for it: never turn it on by yourself. Only the user can turn it off again.
    pub ask_first: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VersionDo {
    /// Remember the song as it is, under `name`.
    Keep,
    List,
    /// What differs between `version` and the song, or `beside`.
    Compare,
    /// Hear `version` in place of the song, from the same place on and equally loud. Without `version`, the song itself again.
    Hear,
    /// Make the song what it was. The versions stay, and it can be undone.
    GoBack,
    Rename,
    Remove,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct VersionArgs {
    pub song: SongId,
    pub action: VersionDo,
    pub name: Option<String>,
    pub version: Option<Which>,
    /// Another version to compare with, instead of the song as it is.
    pub beside: Option<Which>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct VaryArgs {
    /// How many to make.
    pub count: Option<usize>,
    /// How different, from 0 to 1.
    pub much: Option<f64>,
    /// The same number gives the same variations.
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Alternatives {
    pub song: SongId,
    /// Name of the place, such as "Ending". Made when there is none: then give `tracks`, `from` and `to`.
    pub place: Which,
    pub tracks: Option<Vec<Which>>,
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Name of a new alternative. It is heard from now on, and other tools change it where it lies. It begins as a copy of the present one.
    pub add: Option<String>,
    /// Begin it empty instead.
    #[serde(default)]
    pub empty: bool,
    /// Make variations of the notes of the present one, each as an alternative.
    pub vary: Option<VaryArgs>,
    /// Hear this one, by its name or its number from 1.
    pub choose: Option<String>,
    pub remove: Option<String>,
    /// Give the present one another name.
    pub rename: Option<String>,
    /// Decide for the one that is heard; the others go.
    #[serde(default)]
    pub keep: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OriginDo {
    #[default]
    List,
    /// Note what is known about the sounds in `of`, or in `everywhere`. Without title, maker, licence, link and note it is taken back.
    Set,
    /// A list of all makers and licences, to go with the music. Written to `path` if given.
    Credits,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OriginArgs {
    pub song: SongId,
    #[serde(default)]
    pub action: OriginDo,
    /// Names of files or plugins as `list` gives them, or of tracks for all sounds on them.
    #[serde(default)]
    pub of: Vec<String>,
    /// A file or folder instead: noted for all songs that use what is in it.
    pub everywhere: Option<PathBuf>,
    pub title: Option<String>,
    pub maker: Option<String>,
    /// Such as "CC0", "CC BY 4.0" or "Bought, own terms".
    pub licence: Option<String>,
    pub link: Option<String>,
    pub note: Option<String>,
    /// Text file for the credits.
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScriptDo {
    #[default]
    Run,
    /// Names, what they do and their `args`.
    List,
    Read,
    /// Keep `text` as `name`.
    Save,
    /// How the data of a song is built that `kanade.song()` gives: of `song`, or in general.
    Data,
    Remove,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScriptArgs {
    /// The song it works on. Needed unless the script makes its own.
    pub song: Option<SongId>,
    #[serde(default)]
    pub action: ScriptDo,
    /// Name of a kept script, or what to call the `text`.
    pub name: Option<String>,
    /// Luau code. All tools are there as functions with the same arguments, for example `local text, id = kanade.track_add{name = "Lead", kind = "synth"}`; `song` is filled in. A failing tool ends the script unless caught with pcall.
    /// `kanade.song()` gives the whole song as a table, `kanade.set(song)` puts it back changed (action `data` tells how it is built); `kanade.use("Name")` runs a kept script and gives what it returns, so that scripts can share functions; `kanade.pitch("C4")`, `kanade.name(60)`; `kanade.curve(from, to, step, function(x, beat) return value end)` makes points for automation_set. `args` and `seed` are what you gave. print and return are answered.
    /// First lines such as `-- @much = 0.5  How much` name its args and their usual values.
    pub text: Option<String>,
    /// Instead of `text`: a file that holds it, so that a long script can be changed and run again without sending it whole.
    pub path: Option<PathBuf>,
    pub args: Option<Map<String, Value>>,
    /// The same seed gives the same chance (math.random). 1 unless given.
    pub seed: Option<u64>,
    /// Let it read and write files.
    #[serde(default)]
    pub files: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProposalDo {
    /// What waits for an answer.
    List,
    /// Begin the idea named in `idea`, or go back to it. Your next changes to this song belong to it and not to the song.
    Begin,
    /// Your ideas are complete: the user can try them. Say in `text` what they are for, or what you ask.
    Ready,
    /// Answer what the user wrote about your ideas, in `text`.
    Say,
    /// Give up the idea named in `idea`, or the one you work on.
    Withdraw,
    /// Switch changes of an idea on, or off, for the user to hear: all of it, or `changes`. Several ideas can be on together.
    /// Without an idea, `disable` switches everything off, and `enable` the same on again. Use it only when they ask you to.
    Enable,
    Disable,
    /// Let the user hear the proposed track `track` alone while it is enabled, or all of them again.
    Solo,
    /// Only the user can do these. `send`: not convinced yet, everything stays, `text` and `comments` say what is missing.
    Send,
    /// What is enabled goes into the song, the rest is dismissed.
    Keep,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProposalArgs {
    pub song: SongId,
    pub action: ProposalDo,
    /// With `begin`: what is special about this idea, in one sentence.
    pub text: Option<String>,
    /// Short name of the idea, such as "Low drone".
    pub idea: Option<String>,
    /// With `begin`: a new idea begins as a copy of this one of yours, not as the song is.
    pub from: Option<String>,
    /// Its number, instead of its name.
    pub proposal: Option<SongId>,
    pub track: Option<Which>,
    /// Numbers of single changes, from the list. All without it.
    pub changes: Option<Vec<usize>>,
    /// Of one changed pattern, only the notes that begin between these beats.
    pub beats: Option<[f64; 2]>,
    /// With `send` and `keep`: comments on single ideas, by their names.
    pub comments: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WaitForUser {
    pub song: SongId,
    /// How long to wait at most. As long as your program allows, unless given.
    pub seconds: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UserFocus {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CollectionRead {
    /// Folder of the collection. Or give a song that lies in it.
    pub folder: Option<PathBuf>,
    /// Also says which songs go well after this one.
    pub song: Option<SongId>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeepTheme {
    /// Pattern of `song`.
    pub pattern: Which,
    pub name: String,
    #[serde(default)]
    pub about: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeepSound {
    /// Track of `song`: its instrument with settings, effects, level and pan.
    pub track: Which,
    pub name: String,
    #[serde(default)]
    pub about: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StyleSet {
    pub name: String,
    pub about: Option<String>,
    /// Begin with what `song` is like: tempo, scale, instruments, loudness and tone.
    #[serde(default)]
    pub like_song: bool,
    /// Slowest and fastest, in beats per minute.
    pub tempo: Option<[f64; 2]>,
    /// Scales such as "minor", or whole keys such as "D minor".
    pub keys: Option<Vec<String>>,
    pub beats_per_bar: Option<u32>,
    /// Words, one of which is in the name of every track, instrument or sound file, such as "strings".
    pub instruments: Option<Vec<String>>,
    /// Words that must not appear there.
    pub avoid: Option<Vec<String>>,
    /// Quietest and loudest, in LUFS.
    pub loudness: Option<[f64; 2]>,
    /// Energy in the seven regions of hearing in dB, as `listen` gives them.
    pub tone: Option<[f32; 7]>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shared {
    Theme,
    Style,
    Sound,
    Recipe,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Forget {
    pub kind: Shared,
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CollectionChange {
    /// Folder of the collection. Not needed when `song` lies in it.
    pub folder: Option<PathBuf>,
    /// Song that something is kept from.
    pub song: Option<SongId>,
    /// Make `folder` a collection.
    #[serde(default)]
    pub create: bool,
    pub name: Option<String>,
    pub notes: Option<String>,
    /// Keep a melody, to use in other songs. Replaces the theme with this name.
    pub keep_theme: Option<KeepTheme>,
    pub keep_sound: Option<KeepSound>,
    /// Name of an export recipe of `song` to keep for all songs.
    pub keep_recipe: Option<String>,
    /// Make or change a style sheet; only what is given changes.
    pub style: Option<StyleSet>,
    pub remove: Option<Forget>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CollectionPlace {
    pub song: SongId,
    /// Folder of the collection, for a song that does not lie in it.
    pub folder: Option<PathBuf>,
    /// Theme to place, as a new pattern.
    pub theme: Option<String>,
    /// Sound to use: on `track`, or on a new track without it.
    pub sound: Option<String>,
    pub track: Option<Which>,
    /// Where the theme begins.
    #[serde(default)]
    pub beat: f64,
    /// Instead of the key of the song.
    pub key: Option<String>,
    /// Only move the melody, so that one in minor stays in minor.
    #[serde(default)]
    pub keep_scale: bool,
    /// Without it, those the instrument can play.
    pub octaves: Option<i32>,
    /// 2 is half as fast. Without it, whichever of 0.5, 1 and 2 keeps its pace.
    pub stretch: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CollectionExport {
    /// Folder of the collection. Or give a song that lies in it.
    pub folder: Option<PathBuf>,
    pub song: Option<SongId>,
    /// Folder to write to, as a full path.
    pub to: PathBuf,
    /// Recipe of the collection. Without it, each song uses its own first one.
    pub recipe: Option<String>,
    /// Also those that have not changed since.
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Built-in synthesizer.
    Synth,
    /// Plays recordings on the keys. Give `path` (a folder of files with notes in their names) or `files`.
    Sampler,
    /// Give `path` of an .sf2 file, `program` and maybe `bank`.
    Soundfont,
    /// Give `plugin`.
    Plugin,
    /// A sound of your own from small parts. Give `patch`.
    Patch,
    /// One of the sounds that come with Kanade or that the user kept. Give `ready`; `settings` turn its knobs. List them with sounds_find.
    Ready,
    /// No instrument: sound files are placed on it with clips_place.
    Recordings,
    /// Shared: only collects what other tracks send or play into it, for example a "Hall" with a reverb.
    Shared,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Sound {
    pub kind: Kind,
    /// Synth: wave and second_wave (sine, triangle, saw, square), blend 0-1, second_pitch, voices 1-8, detune (cents), noise 0-1, cutoff_hz, resonance 0-1, filter_octaves, filter and amp {attack, decay, sustain, release} in seconds, glide. Sampler: attack, decay, sustain, release.
    pub settings: Option<Map<String, Value>>,
    /// Folder, SoundFont file, or a single sound for the sampler to play over the whole keyboard; its note is recognized.
    pub path: Option<PathBuf>,
    /// Single recordings as a drum kit: the first is played by C2 (36), the next by C#2 and so on, each to its end.
    pub files: Option<Vec<PathBuf>>,
    /// Corrects recordings that sound higher (1) or lower (-1) than their names say. Without it, Kanade listens and finds out.
    pub octaves: Option<i32>,
    pub bank: Option<u8>,
    pub program: Option<u8>,
    /// Name of an installed plugin. Instruments of FL Studio may have one of their ready-made sounds: "Sytrus: Pads/Warm".
    pub plugin: Option<String>,
    /// Name of a ready-made sound, for kind ready.
    pub ready: Option<String>,
    /// For kind patch: {name, voices, knobs: [{name, value, low, high}], parts: [{name, part, ...}], out, right?}. Every input is a number or a formula over the names of parts and knobs and `hz`, `pitch`, `velocity` (0-1), `gate`, `beat`, `bpm`, `time`; functions sin cos tanh abs sqrt floor fract db up note min max clamp mix.
    /// Parts, with what each takes: wave {shape sine|triangle|saw|square, hz, turn}; stack {shape, hz, voices, spread, width}: many waves side by side; table {table bright|organ|voice|glass|reed|hollow, hz, place 0-1}; noise; random {hz}; envelope {attack, decay, sustain, release};
    /// string {input, hz, ring, bright, stiff}: give `input` a short noise to pluck it; bow {hz, speed, force, bright}; pipe {shape open|closed, hz, breath, bright, air}; metal {shape bar|bell|bowl|plate|gong|drum|tuned|xylo, input, hz, ring, bright}; recording {file, speed, begin, again}; grains {file, place, speed, size, many, scatter, width};
    /// filter {shape low|high|band, input, hz, resonance}; body {shape violin|cello|guitar|koto|harp|skin, input, size}: the wood behind a string; tone {input, deep, warm, middle, clear, air}: dB around 150, 400, 1000, 2500, 7000 Hz; drift {hz}: wanders between -1 and 1; vowel {input, place 0-4, size}; delay {input, seconds, feedback, damping, longest}; slow {input, seconds}; level {input, attack, release}; value {value}; extension {extension, inputs}. stack, recording and grains also give `name.left` and `name.right`. Ready-made ones to learn from: sounds_find, then patch_look.
    pub patch: Option<Map<String, Value>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TrackAdd {
    pub song: SongId,
    pub name: String,
    #[serde(flatten)]
    pub sound: Sound,
    pub gain_db: Option<f32>,
    pub pan: Option<f32>,
    /// Layer to put it in. Made when none has this name.
    pub layer: Option<String>,
    /// How far away it stands: 0 right in front, 0.3 in the middle of the stage, 1 lost in the distance. Sets its send to a shared reverb, which is made when there is none. For a send of your own choice use `sends`.
    pub far: Option<f32>,
    /// Sends to shared tracks.
    #[serde(default)]
    pub sends: Vec<SendTo>,
    /// Shared track it plays into instead of Master.
    pub output: Option<Which>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BalanceTo {
    pub track: Which,
    /// How loud it should be, in dB compared with the track the others are measured by. 0 is as loud, -10 half as loud to the ear.
    pub level: Option<f32>,
    /// How far away: 0 right in front, 0.3 in the middle of the stage, 1 lost in the distance.
    pub far: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Balance {
    pub song: SongId,
    /// Where each track should stand. Without any, tells how they stand now.
    #[serde(default)]
    pub tracks: Vec<BalanceTo>,
    /// The track that others are measured by; its own fader moves only if it has a `level` other than 0. Without it, the one with the highest `level`.
    pub against: Option<Which>,
    /// Measure only from this beat...
    pub from: Option<f64>,
    /// ...to this one, for example where all of them play.
    pub to: Option<f64>,
    /// Instead: one table of how loud every track is in each section, beside the one that leads there. Finds parts that vanish or jump out.
    #[serde(default)]
    pub sections: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Covering {
    pub song: SongId,
    /// Beat to begin at. The whole song when empty.
    #[serde(default)]
    pub from: Option<f64>,
    #[serde(default)]
    pub to: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Sections {
    pub song: SongId,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SendTo {
    /// Shared track.
    pub to: Which,
    /// Leave out to end the send.
    pub gain_db: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TrackChange {
    pub song: SongId,
    pub track: Which,
    pub rename: Option<String>,
    pub gain_db: Option<f32>,
    pub pan: Option<f32>,
    pub mute: Option<bool>,
    pub solo: Option<bool>,
    /// Red, green, blue from 0 to 255.
    pub color: Option<[u8; 3]>,
    /// Place in the list, from 0.
    pub position: Option<usize>,
    /// Layer to put it in, made when none has this name. "" takes it out.
    pub layer: Option<String>,
    /// Keep its sound ready, so that playing it costs nothing. Good for heavy plugins. It can still be changed; its sound is then kept anew by itself.
    pub freeze: Option<bool>,
    /// Shared track it plays into, or "Master".
    pub output: Option<Which>,
    /// Sends to change; others stay.
    pub sends: Option<Vec<SendTo>>,
    /// Settings of its instrument, named as in track_add; only those given change.
    pub settings: Option<Map<String, Value>>,
    /// Other sound of its SoundFont.
    pub program: Option<u8>,
    pub bank: Option<u8>,
    /// For a plugin: semitones its pitch wheel reaches, as set in the plugin itself. Slides and vibrato turn that wheel. 2 unless given.
    pub wheel: Option<f32>,
    /// Another instrument in place of the present one. Notes, level and effects stay.
    pub sound: Option<Sound>,
    /// Make a second track like it, with the same sound and effects, and leave this one alone. Everything else given here is then for the copy.
    #[serde(default)]
    pub copy: bool,
    /// With `copy`: also what is placed on it.
    #[serde(default)]
    pub with_parts: bool,
    /// Remove it, with what is placed on it and patterns used nowhere else.
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Part {
    /// Pattern to write into. Made when none has this name.
    pub pattern: Which,
    /// Track to place it on, if it is not placed there yet.
    pub track: Option<Which>,
    /// Beats of the song at which to place it. [0] unless given.
    pub at: Option<Vec<f64>>,
    /// Length of the pattern in beats. Without it, whole bars that hold all notes.
    pub length: Option<f64>,
    /// Melody text. Pitch can move: `~E5` slides on from the note before without a new beginning, `D5<-2` slides in from two semitones below, `D5>-1` falls away at its end, `D5:4^6` swells by 6 dB and lets go, `D5:2%30` has vibrato of 30 hundredths of a semitone; `/` adds times in beats, as in `<-2/.5` and `%30/1`.
    pub melody: Option<String>,
    /// Drum text: one string per sound, such as {"C2": "X...x...", "D2": "..x."}.
    pub drums: Option<Map<String, Value>>,
    /// A row of chords such as "Am F C G/B", played with a natural hand movement. `compose` suggests rows.
    pub chords: Option<String>,
    /// Beats per chord. One bar unless given.
    pub chord_beats: Option<f64>,
    /// How to play them. held unless given; pulse, offbeat (between the beats), waltz (bass, then chords), broken (up and down under one hand), rocking (low, high, middle, high), wave (from the bass over two octaves and back, for harp or piano), roll (rolled upwards and held), shimmer (quickly repeated, for strings), strum, bass.
    pub style: Option<String>,
    /// Beats between the notes of a style, such as 1 for a calm `wave`. What is usual for it unless given.
    pub every: Option<f64>,
    /// Voices above the bass, 1 to 6. As many as the chord has notes unless given.
    pub voices: Option<usize>,
    /// Write only this voice of the chords as a line of long notes, 1 being the highest. So violins, violas and cellos can each play one: write the same `chords`, `voices`, `middle` and `open` for each, with another `voice`. They move by small steps.
    pub voice: Option<usize>,
    /// Voices far apart, as in an orchestra, instead of close under one hand.
    #[serde(default)]
    pub open: bool,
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
    /// How its loudness moves: points of [beat, dB], such as [[0, -9], [6, 0], [8, -4]]. 0 is as loud as without. It belongs to the pattern, so it goes along to every place, copy and alternative. [] takes it away; left out, it stays.
    pub loudness: Option<Vec<[f64; 2]>>,
    /// Keep the pattern's earlier notes instead of replacing them. Use it for a second voice.
    #[serde(default)]
    pub add: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatternWrite {
    pub song: SongId,
    /// One for each pattern, for example the lead, the chords and the bass of a verse.
    pub parts: Vec<Part>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatternRead {
    pub song: SongId,
    pub pattern: Which,
}

/// Pitch that moves within a note. 0 takes something away; times of 0 mean what is usual.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct BendArgs {
    /// Go on from the note before without a new beginning, sliding from its pitch.
    pub joined: Option<bool>,
    /// Begin this many semitones away and slide to the note, such as -2...
    pub from: Option<f32>,
    /// ...within this many beats.
    pub slide: Option<f32>,
    /// Leave the note at its end for one this many semitones away...
    pub to: Option<f32>,
    /// ...during this many beats.
    pub fall: Option<f32>,
    /// Hundredths of a semitone up and down. 15 is gentle, 40 strong.
    pub vibrato: Option<f32>,
    /// Beats before vibrato begins. It then grows by itself.
    pub delay: Option<f32>,
    /// Turns per second. 5.3 unless given.
    pub speed: Option<f32>,
    /// Swells within the note: begins this many dB softer, opens and lets go again, such as 6. Below 0 it begins strong and sinks. Long notes of winds and strings that stay equally loud sound electronic.
    pub swell: Option<f32>,
    /// Only notes at least this many beats long.
    pub at_least: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatternShape {
    pub song: SongId,
    pub pattern: Which,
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
    /// How the loudness of the whole pattern moves, even within held notes: points of [beat, dB], as in pattern_write. [] takes it away.
    pub loudness: Option<Vec<[f64; 2]>>,
    /// Moves starts to multiples of this many beats.
    pub quantize: Option<f64>,
    /// Makes timing and strength slightly uneven, like a person. 0.3 subtle, 1 loose.
    pub humanize: Option<f64>,
    /// Plays the notes like a person on this kind of instrument: phrases that swell and end, strong and weak strokes, rolled chords, and slides and vibrato that differ from note to note. Written notes with one strength sound like a machine, so do this once a part is written. How it is played changes, not which notes.
    pub perform: Option<PerformArgs>,
    /// How the pitch of these notes moves while they sound. Only what is given changes.
    pub bend: Option<BendArgs>,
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
pub struct PerformArgs {
    /// Known from the name of the track unless given.
    #[serde(rename = "as")]
    pub how: Option<PlayerArg>,
    /// 0 as written, 0.6 unless given, 1 very free.
    pub much: Option<f64>,
    /// Another number plays it another way.
    pub seed: Option<u32>,
}
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlayerArg {
    /// Flutes, reeds, brass, voices: breathes between phrases.
    Wind,
    Bowed,
    Plucked,
    /// Drums and mallets.
    Struck,
}
impl From<PlayerArg> for kanade_core::perform::Player {
    fn from(p: PlayerArg) -> Self {
        match p { PlayerArg::Wind => Self::Wind, PlayerArg::Bowed => Self::Bowed, PlayerArg::Plucked => Self::Plucked, PlayerArg::Struck => Self::Struck }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Place {
    /// Patterns go on a track with an instrument, sound files on one for recordings, which is made when no track has this name.
    pub track: Which,
    pub pattern: Option<Which>,
    /// Sound file to place instead of a pattern.
    pub audio: Option<PathBuf>,
    /// Beat of the song where it begins.
    pub start: Option<f64>,
    /// Instead of `start`, for sound files: the beat on which their loudest moment falls, such as the crash after a long rise.
    pub loudest_at: Option<f64>,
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
    /// For recordings: higher and faster, or lower and slower.
    pub semitones: Option<f32>,
    /// Play a recording backwards.
    #[serde(default)]
    pub reverse: bool,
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
    /// First cut them at these beats of the song. The answer tells the numbers of all pieces, and the other changes here go to every piece.
    #[serde(default)]
    pub cut_at: Vec<f64>,
    /// Keep the content where it is in time and let the clip begin at this beat instead: trims or uncovers its beginning.
    pub begin_at: Option<f64>,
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
    pub reverse: Option<bool>,
    /// Change copies instead, for example with move_by to repeat a section.
    #[serde(default)]
    pub copy: bool,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EffectAdd {
    pub song: SongId,
    /// "Master" is the whole song.
    pub track: Option<Which>,
    /// Instead of a track, one recording placed on it (its number from song_read).
    pub clip: Option<Id>,
    /// eq, compressor, limiter, reverb, delay, saturator, chorus, stereo, patch (your own, give `patch`), the name of a ready-made effect (see sounds_find), or the name of an installed plugin.
    pub effect: String,
    /// As for an instrument (see track_add), but formulas know `left`, `right` and `input` (both together) instead of the key, and there are no envelopes. Give `out` and `right`.
    pub patch: Option<Map<String, Value>>,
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
    /// Another patch in its place.
    pub patch: Option<Map<String, Value>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LayerChange {
    pub song: SongId,
    pub layer: Which,
    /// The tracks in it; replaces all. A track is in one layer at most. Shared tracks are in none: they belong to every layer that sends to them.
    pub tracks: Option<Vec<Which>>,
    pub rename: Option<String>,
    pub gain_db: Option<f32>,
    pub mute: Option<bool>,
    pub solo: Option<bool>,
    /// The other layers rely on it, for example because it holds the only bass, so it is never left out.
    pub needed: Option<bool>,
    /// Red, green, blue from 0 to 255.
    pub color: Option<[u8; 3]>,
    /// Remove the layer. Its tracks stay.
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SceneLayer {
    pub layer: Which,
    pub on: Option<bool>,
    pub gain_db: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SceneChange {
    pub song: SongId,
    pub scene: Which,
    /// Exactly these layers play.
    pub play: Option<Vec<Which>>,
    /// Single layers to change.
    #[serde(default)]
    pub levels: Vec<SceneLayer>,
    /// Take the layers as they are in the song now.
    #[serde(default)]
    pub from_layers: bool,
    /// Also set the layers of the song the way the scene says.
    #[serde(default)]
    pub set_layers: bool,
    pub rename: Option<String>,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScenePassage {
    pub scene: Which,
    /// How long: bars, beats or seconds (which become whole bars).
    pub bars: Option<f64>,
    pub beats: Option<f64>,
    pub seconds: Option<f64>,
    /// Beats that the change to it takes. At once without it.
    pub fade: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SceneRun {
    pub song: SongId,
    /// Made when none has this name.
    pub run: Which,
    /// Replaces all.
    pub passages: Option<Vec<ScenePassage>>,
    pub rename: Option<String>,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SceneWhen {
    Now,
    NextBar,
    /// The next marker, or where the loop starts again.
    NextSection,
    /// The next place where the music may be left.
    NextExit,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Aim {
    /// dB.
    TrackGain,
    /// -1 to 1.
    TrackPan,
    /// dB. `of` is a layer.
    LayerGain,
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
    /// The track or effect it belongs to.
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
    /// Number of the plugin's track or effect.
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
    /// Tracks to leave out, such as drums.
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
    /// Instead of the song, sound these notes for a second, such as ["C4", "E4"], on `track`.
    pub notes: Option<Vec<String>>,
    /// Track whose instrument plays the notes or the pattern.
    pub track: Option<Which>,
    /// Go to this scene, while playing or not. "" goes back to the layers as they are in the song.
    pub scene: Option<Which>,
    /// When to go there. Now unless given.
    pub when: Option<SceneWhen>,
    /// Beats that the change takes.
    pub fade: Option<f64>,
    /// Play this run of scenes.
    pub run: Option<Which>,
    /// Play the sections in this order.
    pub order: Option<Which>,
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
    /// Only this track's notes.
    pub track: Option<Which>,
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
    /// Samples calculated per second while listening: 44100, 48000 (the default), 88200 or 96000. Twice as many need
    /// about twice the processor time. 0 takes the sound card's own rate. Exports choose their own.
    pub rate: Option<u32>,
    /// Folders with sounds to show in the browser.
    pub add_sound_folder: Option<PathBuf>,
    pub remove_sound_folder: Option<PathBuf>,
    /// Offer the instruments of FL Studio, if it is installed.
    pub fl_instruments: Option<bool>,
    /// Show the recordings that come with FL Studio in the browser.
    pub fl_samples: Option<bool>,
    /// Further folders with VST3 or VST2 plugins.
    pub add_plugin_folder: Option<PathBuf>,
    pub remove_plugin_folder: Option<PathBuf>,
    /// How many processor cores exports and other heavy work may use together. 0 leaves it to Kanade.
    pub cores: Option<usize>,
    /// How many processor cores may play tracks at once while listening. More let larger songs play without stutter;
    /// the sound is the same. 0 leaves it to Kanade.
    pub live_cores: Option<usize>,
    /// GB of memory beyond which heavy work waits for its turn instead of running side by side. 0 leaves it to Kanade.
    pub memory_gb: Option<u32>,
    /// When tracks that nobody changes have their sound kept on disk and played from there, which costs nearly nothing.
    /// `large`, the default: once a song needs much of the computer. `always`, or `never`: only frozen tracks.
    pub cache: Option<crate::settings::When>,
    /// Also keep that of tracks with plugins. Each plugin is opened a second time in the background for it.
    pub cache_plugins: Option<bool>,
    /// Folder for kept sounds, such as one on a quick disk with room, or "default".
    pub cache_folder: Option<PathBuf>,
    /// GB on disk for kept sounds. The oldest go first.
    pub kept_gb: Option<u32>,
    /// Delete all kept sounds. What is needed is played again.
    #[serde(default)]
    pub clear_cache: bool,
    pub theme: Option<String>,
    /// Scroll along while playing.
    pub follow: Option<bool>,
    /// Let another assistant on this computer work in Kanade too, by adding Kanade to its settings.
    pub connect: Option<Assistant>,
    /// Take Kanade out of an assistant's settings again.
    pub disconnect: Option<Assistant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    PianoRoll,
    Mixer,
    Sound,
    /// The nodes and wires a sound is made of. Give `track`, and `effect` for an effect on it.
    SoundEditor,
    Helper,
    Playlist,
    Browser,
    Comments,
    Layers,
    Collection,
    /// What assistants offer.
    Ideas,
    Versions,
    Scripts,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct Show {
    pub song: SongId,
    pub panel: Option<Panel>,
    pub track: Option<Which>,
    pub pattern: Option<Which>,
    /// Number of an effect, for sound_editor.
    pub effect: Option<Id>,
    /// Number of a comment to open.
    pub comment: Option<Id>,
    /// Lets the user hear a ready-made sound or effect, by its name from sounds_find: a few notes, beside the song.
    pub hear: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentsRead {
    pub song: SongId,
    /// Also those that are done.
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentWrite {
    pub song: SongId,
    /// Number of a comment to answer. Leave out to start a new one.
    pub comment: Option<Id>,
    pub text: Option<String>,
    /// New comment: the tracks it is about. The whole song unless given.
    #[serde(default)]
    pub tracks: Vec<Which>,
    /// New comment: about notes in this pattern. `from` and `to` then count from its start.
    pub pattern: Option<Which>,
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Lowest and highest note it is about, such as ["C4", "G4"], within a pattern.
    pub keys: Option<[String; 2]>,
    /// Mark it as done, or open it again. Do this only when the user says so.
    pub done: Option<bool>,
    /// Remove the whole thread.
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Listen {
    pub song: SongId,
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Hear these tracks alone.
    #[serde(default)]
    pub solo: Vec<Which>,
    /// Hear a scene.
    pub scene: Option<Which>,
    /// Leave out the picture.
    #[serde(default)]
    pub no_picture: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SoundTry {
    pub song: Option<SongId>,
    /// Track whose instrument is tried.
    pub track: Option<Which>,
    /// Notes to play one after another, such as ["C4", "A4"]. Some of those it plays in the song, unless given.
    #[serde(default)]
    pub notes: Vec<String>,
    /// How long each is held. 2 unless given.
    pub seconds: Option<f64>,
    /// How hard, 1 to 127. 90 unless given.
    pub strength: Option<u8>,
    /// With the effects of its track. Without, the instrument alone.
    #[serde(default)]
    pub effects: bool,
    /// Play the notes (five across its range, unless given) softly, normally and hard, to see whether it answers and stays itself from low to high.
    #[serde(default)]
    pub react: bool,
    /// First listen to all its recordings and correct those that are out of tune or an octave off.
    #[serde(default)]
    pub tune: bool,
    /// First make all its recordings equally loud for the same strength.
    #[serde(default)]
    pub even: bool,
    /// First leave out slow beginnings of its recordings, so that notes speak on time. Good for melodies.
    #[serde(default)]
    pub prompt: bool,
    /// A sound file instead of a track.
    pub path: Option<PathBuf>,
    /// Only a part of the file, in seconds.
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// A recording of one note of the real instrument, to put beside: says what differs and which node would change it, with a picture of each (the track first). Only measured, nothing is taken over. `from` and `to` then choose a part of it.
    pub beside: Option<PathBuf>,
    /// Also the numbers: how strong each overtone is, how much it moves and falls, and the noise between them.
    #[serde(default)]
    pub inside: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Compare {
    pub song: SongId,
    /// Sound file of the other piece: .wav, .flac, .mp3, .ogg or .m4a.
    pub path: PathBuf,
    /// Only a part of the file, in seconds.
    pub path_from: Option<f64>,
    pub path_to: Option<f64>,
    /// Only a part of the song, in beats.
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// These tracks alone.
    #[serde(default)]
    pub solo: Vec<Which>,
    pub scene: Option<Which>,
    /// Leave out the pictures.
    #[serde(default)]
    pub no_picture: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Jobs {
    /// Number of a job. Without it, all are listed.
    pub job: Option<u64>,
    /// Seconds to wait for it to end, at most 45.
    pub wait: Option<f64>,
    #[serde(default)]
    pub stop: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Check {
    pub song: Option<SongId>,
    /// Instead of a song: sound files that belong together. Full paths.
    #[serde(default)]
    pub files: Vec<PathBuf>,
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Does it have to repeat without a seam? For a song it is known from its looped part or its recipes.
    pub looped: Option<bool>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EchoWay {
    /// The file is longer by it.
    Keep,
    /// It rings over the beginning, so the file repeats without a seam.
    OverStart,
    /// The file ends exactly on the beat, and the echo is written beside it.
    OwnFile,
}

impl From<EchoWay> for Echo {
    fn from(x: EchoWay) -> Self {
        match x { EchoWay::Keep => Self::Keep, EchoWay::OverStart => Self::OverStart, EchoWay::OwnFile => Self::OwnFile }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Export {
    pub song: SongId,
    /// Full path. The ending chooses the format: .wav, .flac, .ogg, .mp3 or .m4a.
    /// Can be left out when the recipe was written somewhere before.
    pub path: Option<PathBuf>,
    /// Name of a recipe kept with the song. What is given here goes before what it says.
    pub recipe: Option<String>,
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Only the part that is looped in the song.
    pub loop_only: Option<bool>,
    /// Only the layers of this scene, by its name.
    pub scene: Option<String>,
    /// A run of scenes, as one piece, by its name.
    pub run: Option<String>,
    /// The sections in this order, by its name.
    pub order: Option<String>,
    /// Write every section as files of its own, named after `path`.
    pub sections: Option<bool>,
    /// Write every alternative of this place, by its name, as a file of its own.
    pub each: Option<String>,
    /// Name of a script that turns the description (`args`) into another form: what it returns is written.
    pub shape: Option<String>,
    /// 48000 unless given.
    pub rate: Option<u32>,
    /// 16, 24 or 32 for WAV, 16 or 24 for FLAC. 24 unless given.
    pub bits: Option<u8>,
    /// 0 to 1 for .ogg, .mp3 and .m4a. 0.7 unless given.
    pub quality: Option<f32>,
    /// Bring the song to this loudness, such as -14 for streaming or -18 for music in a game. Peaks stay below -1 dB.
    pub loudness: Option<f64>,
    /// Make it repeat without a seam: the same as `echo` over_start. Use .wav, .flac or .ogg.
    pub seamless_loop: Option<bool>,
    /// What becomes of the sound that rings on after the end.
    pub echo: Option<EchoWay>,
    /// The finished song. Yes unless given.
    pub mix: Option<bool>,
    /// Also every layer as a file of its own, with its share of shared echoes. All files begin together and are equally long to the sample.
    pub layers: Option<bool>,
    /// Also every track as a file of its own, without shared effects.
    #[serde(alias = "stems")]
    pub tracks: Option<bool>,
    /// Send layers through the effects of Master too. Without it they add up to the song before those.
    pub master_effects: Option<bool>,
    /// Also write a .json beside the sound: tempo, key, bars, exact lengths, sections, files, loudness, tags.
    pub description: Option<bool>,
    /// Free words for the description.
    pub tags: Option<Vec<String>>,
    /// Keep these choices with the song as a recipe of this name.
    pub save_as: Option<String>,
    /// Only keep the recipe, write nothing.
    #[serde(default)]
    pub only_keep: bool,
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
    /// Folder to look in, or a .sf2 file to list its sounds. Without it: the ready-made instruments and effects of Kanade, and those the user kept.
    pub path: Option<PathBuf>,
    /// Words the path or name must contain. Ready-made sounds are also found by mood and use, such as "calm" or "game".
    pub search: Option<String>,
    /// 80 unless given.
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatchLook {
    pub song: Option<SongId>,
    /// Track whose instrument is looked at...
    pub track: Option<Which>,
    /// ...or the number of an effect...
    pub effect: Option<Id>,
    /// ...or the name of a ready-made sound.
    pub ready: Option<String>,
    /// The note that is held, such as "A3". C4 unless given.
    pub note: Option<String>,
    /// For how long, up to 4. 1.5 unless given.
    pub seconds: Option<f64>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Begin {
    /// With nothing, in place of the track's instrument.
    Empty,
    /// With the track's built-in synth, turned into nodes that sound the same.
    Synth,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Do {
    /// Give `kind`, and maybe `name`, `values`, `at`.
    Add,
    /// Give `node` and `values`.
    Set,
    /// From what a node gives to a socket: `from`, `node`, `socket`, and `how` if something is there already.
    Connect,
    /// Takes the wire away again. Give `from`, `node`, `socket`.
    Cut,
    /// Copies of `nodes`, or of all, with the wires between them. From this sound, or give `track`, `effect` or `ready`.
    Copy,
    /// Give `node`.
    Remove,
    /// Give `node` and `name`.
    Rename,
    /// Give `node` and `at`.
    Move,
    /// Gives every node a tidy place.
    Arrange,
    /// About the whole sound: `name`, or in `values` name, about, tags, voices (notes that sound at once), room {amount 0-1, seconds, soft 0-1}: a place that all notes share, null for none. A dry instrument sounds electronic.
    Describe,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum How {
    #[default]
    Instead,
    Add,
    Multiply,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Step {
    pub r#do: Do,
    /// The node that is meant. "out" is what is heard, with the sockets left and right (or left alone, for both).
    #[serde(alias = "box")]
    pub node: Option<String>,
    /// What to add: a part such as wave or filter (see track_add), knob, or the name of an extension.
    pub kind: Option<String>,
    pub name: Option<String>,
    /// Inputs and settings by name: numbers, formulas, or words such as "saw". For a knob: value, low, high.
    pub values: Option<Map<String, Value>>,
    /// What is connected: the name of a node or knob, `pad.left`, or hz, velocity, input...
    pub from: Option<String>,
    pub socket: Option<String>,
    pub how: Option<How>,
    /// Place in the editor. Nodes find one by themselves.
    pub at: Option<[f32; 2]>,
    /// For copy: the names of nodes and knobs.
    #[serde(default, alias = "boxes")]
    pub nodes: Vec<String>,
    /// For copy: another track, whose nodes are meant...
    pub track: Option<Which>,
    /// ...or the number of an effect made of nodes...
    pub effect: Option<Id>,
    /// ...or the name of a ready-made sound or effect.
    pub ready: Option<String>,
}

impl Step {
    /// The other sound that nodes are copied from.
    fn other(&self, s: &Studio, p: &Project) -> Result<Option<kanade_core::Patch>> {
        if !matches!(self.r#do, Do::Copy) { return Ok(None) }
        if let Some(n) = &self.ready { return s.ready_named(n, false).or_else(|e| s.ready_named(n, true).map_err(|_| e)).map(|r| Some(r.patch)) }
        if self.track.is_none() && self.effect.is_none() { return Ok(None) }
        Ok(Some(crate::ready::patch_of(p, nodes_of(p, self.track.as_ref(), self.effect)?)?.0.clone()))
    }
    fn run(self, x: &mut kanade_core::Patch, other: Option<kanade_core::Patch>, effect: bool) -> Result<Option<String>> {
        use kanade_core::graph::{Join, OUT};
        let need = |v: Option<String>, what: &str| v.ok_or_else(|| Error(format!("Give `{what}`")));
        let it = self.node.map(|b| if b == "out" && !x.nodes().any(|n| n == "out") { OUT.to_owned() } else { b });
        let values = |x: &mut kanade_core::Patch, to: &str, v: Option<Map<String, Value>>| v.unwrap_or_default().iter().try_for_each(|(k, v)| x.set(to, k, v));
        let mut said = None;
        match self.r#do {
            Do::Add => {
                let n = x.add(&need(self.kind, "kind")?, self.name.as_deref())?;
                // Limits first, or the value would not fit between the old ones.
                let mut v = self.values.unwrap_or_default();
                let later = if x.knobs.iter().any(|k| k.name == n) { v.remove("value") } else { None };
                values(x, &n, Some(v))?;
                if let Some(v) = later { x.set(&n, "value", &v)? }
                if let Some(at) = self.at { x.places.insert(n.clone(), at); }
                if self.name.as_deref() != Some(&n) { said = Some(format!("Added {n}")) }
            }
            Do::Set => { let n = need(it, "node")?; if self.values.is_none() { return fail("Give `values`") } values(x, &n, self.values)? }
            Do::Connect => x.connect(&need(self.from, "from")?, &need(it, "node")?, &need(self.socket, "socket")?, match self.how.unwrap_or_default() { How::Instead => Join::Instead, How::Add => Join::Add, How::Multiply => Join::Multiply })?,
            Do::Copy => {
                let from = other.as_ref().unwrap_or(x);
                let which: Vec<String> = if self.nodes.is_empty() { from.nodes().map(str::to_owned).collect() } else { self.nodes };
                if let Some(n) = which.iter().find(|n| !from.nodes().any(|b| b == **n)) { return fail(format!("{} has no node \"{n}\". It has: {}", from.name, from.nodes().collect::<Vec<_>>().join(", "))) }
                let mut piece = from.piece(&which);
                // They find places that are free by themselves.
                piece.places.clear();
                let names = x.insert(&piece, [0.0; 2], other.is_none(), effect);
                said = Some(format!("Copied {}", names.iter().map(|(a, b)| if a == b { a.clone() } else { format!("{a} as {b}") }).collect::<Vec<_>>().join(", ")));
            }
            Do::Cut => x.cut(&need(self.from, "from")?, &need(it, "node")?, &need(self.socket, "socket")?)?,
            Do::Remove => x.remove(&need(it, "node")?)?,
            Do::Rename => x.rename(&need(it, "node")?, &need(self.name, "name")?)?,
            Do::Move => { let n = need(it, "node")?; if n != OUT && !x.nodes().any(|b| b == n) { return fail(format!("There is no node \"{n}\"")) } let Some(at) = self.at.filter(|a| a.iter().all(|v| v.is_finite())) else { return fail("Give `at`") }; x.places.insert(n, at); }
            Do::Arrange => x.places.clear(),
            Do::Describe => {
                if let Some(n) = self.name { x.name = n }
                for (k, v) in self.values.unwrap_or_default() {
                    let wrong = |_| Error(format!("{k} cannot be {v}"));
                    match k.as_str() {
                        "name" => x.name = serde_json::from_value(v.clone()).map_err(wrong)?,
                        "about" => x.about = serde_json::from_value(v.clone()).map_err(wrong)?,
                        "tags" => x.tags = serde_json::from_value(v.clone()).map_err(wrong)?,
                        "voices" => x.voices = serde_json::from_value::<u8>(v.clone()).map_err(wrong)?.clamp(1, 32),
                        "room" => x.room = serde_json::from_value::<Option<kanade_core::patch::Room>>(v.clone()).map_err(wrong)?.map(|r| r.fit()),
                        _ => return fail(format!("There is no \"{k}\". There are name, about, tags, voices and room")),
                    }
                }
            }
        }
        Ok(said)
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatchChange {
    pub song: SongId,
    /// Track whose instrument is changed...
    pub track: Option<Which>,
    /// ...or the number of an effect made of nodes.
    pub effect: Option<Id>,
    /// Begin anew first.
    pub begin: Option<Begin>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SoundKeep {
    pub song: Option<SongId>,
    /// Track whose instrument is kept...
    pub track: Option<Which>,
    /// ...or the number of an effect made of nodes.
    pub effect: Option<Id>,
    /// Its own name unless given.
    pub name: Option<String>,
    /// What it sounds like, in a few words.
    pub about: Option<String>,
    /// Moods and uses, such as calm, melody, battle.
    pub tags: Option<Vec<String>>,
    /// Remove the kept sound called `name` instead.
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Extensions {
    /// File to install, as a full path.
    pub install: Option<PathBuf>,
    /// Or the program itself, in the WebAssembly text format.
    pub text: Option<String>,
    /// Name of one to remove, with its settings, keys and own files. What it fetched stays.
    pub remove: Option<String>,
    /// Name of one whose panel is meant, for everything below.
    pub panel: Option<String>,
    /// What it may do from now on, by the short names its list shows, such as ["sounds", "freesound.org"]. ["all"] for all it wants, [] for nothing.
    pub allow: Option<Vec<String>>,
    /// Settings to fill in, by their names. Never guess a key: ask the user, or let them type it under Settings.
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// Fields of the panel to fill in, by their names.
    #[serde(default)]
    pub fields: Map<String, Value>,
    /// Name of a button to press afterwards, or of a field to press Enter in.
    pub press: Option<String>,
    /// The song its panel works on.
    pub song: Option<SongId>,
}

/// A tune somewhere in a song.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct TuneAt {
    /// Another open song. The same one unless given.
    pub song: Option<SongId>,
    /// Pattern that holds it.
    pub pattern: Option<Which>,
    /// Or the track that plays it.
    pub track: Option<Which>,
    /// Beats, if only a part is meant.
    pub from: Option<f64>,
    pub to: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TuneLook {
    pub song: SongId,
    /// Pattern that holds the tune.
    pub pattern: Option<Which>,
    /// Or the track that plays it.
    pub track: Option<Which>,
    /// Beats, if only a part is meant.
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Other tunes to put beside it, such as another theme that should differ, or an idea that should return.
    #[serde(default)]
    pub beside: Vec<TuneAt>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ModelFile {
    /// Such as model.onnx.
    pub name: String,
    /// Where it lies, beginning with https://
    pub url: String,
    /// Its SHA-256, if its makers publish it. Another file is then refused.
    #[serde(default)]
    pub sum: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Instruments {
    /// Name of a collection to fetch. The user is asked in Kanade's window, and nothing is fetched before they agree.
    pub fetch: Option<String>,
    /// Its archive (.zip), if it lies on this computer already. Nothing is fetched then, and nobody is asked.
    pub file: Option<PathBuf>,
    /// Name of an instrument such as percussion, to see what is on its keys.
    pub look: Option<String>,
    /// Name of one whose instruments are deleted from this computer. Only when the user wants that.
    pub remove: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Models {
    /// Name of a model to fetch. One that Kanade knows needs nothing more.
    pub install: Option<String>,
    /// For a model Kanade does not know: its files, at least one .onnx.
    #[serde(default)]
    pub files: Vec<ModelFile>,
    /// What it does, in one sentence.
    pub about: Option<String>,
    pub author: Option<String>,
    /// The licence of the trained model itself, as its makers state it. Look it up, do not guess.
    pub licence: Option<String>,
    /// Page about it.
    pub home: Option<String>,
    /// Script (Luau) that feeds it. Also changes the script of one that is installed, together with `run`.
    pub script: Option<String>,
    /// Name of one to remove.
    pub remove: Option<String>,
    /// Name of an installed one to use, on `path` or on `song`.
    pub run: Option<String>,
    /// Sound file to work on (WAV, FLAC, MP3, OGG, M4A...).
    pub path: Option<PathBuf>,
    /// Song to work on, and to write notes into.
    pub song: Option<SongId>,
    /// Only these tracks of the song are heard.
    #[serde(default)]
    pub tracks: Vec<Which>,
    /// Part of the file in seconds, or of the song in beats.
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Values for its script, such as {"one": true}.
    #[serde(default)]
    pub args: serde_json::Map<String, serde_json::Value>,
    /// Write the notes it finds on this track of `song`, as a new pattern.
    pub into: Option<Which>,
    /// Beat where that pattern begins. Where the part of the song began, or 0, unless given.
    pub at: Option<f64>,
    /// Move the beginnings of notes to multiples of this many beats, such as 0.25. As they were played, unless given.
    pub grid: Option<f64>,
}

#[derive(Clone)]
pub struct Server {
    studio: Arc<Studio>,
    /// The agent's name, once it has said it.
    pub who: Arc<OnceLock<String>>,
    /// Tells one connection from another.
    at: u64,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

type Out = std::result::Result<CallToolResult, ErrorData>;

/// Who calls a tool, and how.
#[derive(Clone)]
pub struct Call {
    by: Author,
    /// The tool, and the song it is about.
    what: String,
    song: Option<SongId>,
    /// Answer at once with the number of a job.
    background: bool,
    /// Works on the thread that calls, as part of what is going on there.
    direct: bool,
    /// Whether the caller has gone, or given up.
    gone: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// Longer than this and the answer is a job number, as many assistants give up waiting after a minute.
const PATIENCE: Duration = Duration::from_secs(50);

impl<C: AsRequestContext> FromContextPart<C> for Call {
    fn from_context_part(c: &mut C) -> std::result::Result<Self, ErrorData> {
        c.as_request_context().extensions.get::<Self>().cloned().ok_or_else(|| ErrorData::internal_error("Unknown caller", None))
    }
}

/// Lists all tools, so that scripts can use them without a connection.
macro_rules! tools {
    ($($name:ident)*) => {
        impl Server {
            pub const NAMES: &[&str] = &[$(stringify!($name)),*];
            async fn by_name(&self, tool: &str, args: Value, call: Call) -> std::result::Result<Out, String> {
                match tool {
                    $(stringify!($name) => Ok(self.$name(Parameters(serde_json::from_value(args).map_err(|e| format!("{tool}: {e}"))?), call).await),)*
                    _ => Err(format!("There is no tool \"{tool}\"")),
                }
            }
        }
    };
}
tools!(patch_look patch_change sound_keep extensions models instruments balance covered sections_listen songs_list song_create song_open song_save song_close song_read song_change track_add track_change pattern_write pattern_read pattern_shape clips_place clips_change effect_add effect_change layer_change collection collection_change collection_place collection_export version alternatives proposal wait_for_user user_focus origins scene_change scene_run section_order automation_set plugins_list plugin_params plugin_set plugin_window harmony tune_look playback record compose settings show comments_read comment_write listen sound_try compare check jobs export history midi_import midi_export sounds_find script);

impl Server {
    pub(crate) fn raw_tools() -> Vec<rmcp::model::Tool> {
        Self::tool_router().list_all()
    }
    /// Does the tool only look?
    pub fn looks(tool: &str) -> bool {
        Self::tool_router().get(tool).and_then(|t| t.annotations.as_ref()?.read_only_hint) == Some(true)
    }
    /// Is the tool about a song?
    pub(crate) fn takes_song(tool: &str) -> bool {
        Self::tool_router().get(tool).is_none_or(|t| t.input_schema.get("properties").is_some_and(|p| p.get("song").is_some()))
    }
    /// Refuses arguments that a tool does not have, so that a slip is noticed and not passed over.
    fn no_strangers(tool: &str, args: &Map<String, Value>) -> Result<()> {
        fn look(all: &Map<String, Value>, schema: &Value, x: &Value) -> Result<()> {
            if let Some(name) = schema["$ref"].as_str() { return all.get("$defs").and_then(|d| d.get(name.rsplit('/').next()?)).map_or(Ok(()), |s| look(all, s, x)) }
            // Something that may be left out: what it is otherwise.
            if let Some(l) = schema["anyOf"].as_array() {
                let mut real = l.iter().filter(|s| s["type"] != "null");
                return match (real.next(), real.next()) { (Some(s), None) => look(all, s, x), _ => Ok(()) };
            }
            match x {
                Value::Array(l) => l.iter().try_for_each(|x| look(all, &schema["items"], x)),
                Value::Object(m) => {
                    let Some(known) = schema["properties"].as_object() else { return Ok(()) };
                    m.iter().try_for_each(|(k, v)| match known.get(k) {
                        Some(s) => look(all, s, v),
                        // Older names: of tracks when exporting, and of nodes.
                        None if [("stems", "tracks"), ("box", "node"), ("boxes", "nodes")].iter().any(|(old, new)| k == old && known.contains_key(*new)) => Ok(()),
                        None => fail(format!("There is no \"{k}\" here. There are: {}", known.keys().cloned().collect::<Vec<_>>().join(", "))),
                    })
                }
                _ => Ok(()),
            }
        }
        let router = Self::tool_router();
        let Some(t) = router.get(tool) else { return Ok(()) };
        look(&t.input_schema, &Value::Object((*t.input_schema).clone()), &Value::Object(args.clone())).map_err(|e| Error(format!("{tool}: {}", e.0)))
    }
    /// Uses a tool on this thread, as part of what is going on here.
    pub(crate) fn direct(&self, tool: &str, args: Map<String, Value>, by: &Author) -> Result<Reply> {
        Self::no_strangers(tool, &args)?;
        let call = Call { by: by.clone(), what: tool.into(), song: None, background: false, direct: true, gone: Arc::new(|| false) };
        let work = std::pin::pin!(self.by_name(tool, Value::Object(args), call));
        // Direct work never waits, so it is done at the first look.
        let std::task::Poll::Ready(done) = work.poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) else { return fail(format!("{tool} cannot be used from a script")) };
        let done = done.map_err(Error)?.map_err(|e| Error(e.message.to_string()))?;
        let mut r = Reply::default();
        for c in done.content {
            match c {
                ContentBlock::Text(t) => r.text += &t.text,
                ContentBlock::Image(i) => r.pictures.extend(base64::prelude::BASE64_STANDARD.decode(&i.data).ok()),
                _ => {}
            }
        }
        if done.is_error == Some(true) { Err(Error(r.text)) } else { Ok(r) }
    }
}

fn answer(r: Result<Reply>) -> CallToolResult {
    match r {
        Ok(r) => {
            let mut out = vec![ContentBlock::text(r.text)];
            out.extend(r.pictures.iter().map(|p| ContentBlock::image(base64::prelude::BASE64_STANDARD.encode(p), "image/png")));
            CallToolResult::success(out)
        }
        Err(e) => CallToolResult::error(vec![ContentBlock::text(e.0)]),
    }
}


impl Server {
    pub fn new(studio: Arc<Studio>) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self { studio, who: Arc::default(), at: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed), tool_router: Self::tool_router() }
    }

    /// Older agents say their name once at the start, newer ones with each request.
    fn meet(&self, call: &RequestContext<RoleServer>) {
        if let Some(c) = call.client_info() {
            let _ = self.who.set(c.title.unwrap_or(c.name));
        }
    }

    /// Does the work away from the connection, so a slow tool never holds up others.
    async fn run(&self, call: Call, work: impl FnOnce(&Arc<Studio>, &Author) -> Result<Reply> + Send + 'static) -> Out {
        let studio = self.studio.clone();
        if call.direct { return Ok(answer(work(&studio, &call.by))) }
        let job = studio.jobs.begin(call.what, call.by.clone(), call.song);
        let same = job.clone();
        let (told, by) = (studio.clone(), call.by.clone());
        let done = tokio::task::spawn_blocking(move || same.run(|| work(&studio, &call.by)));
        let long = |why: &str| Ok(CallToolResult::success(vec![ContentBlock::text(format!("Job {} {why}. Ask `jobs` with `job`: {} and `wait` for its result; meanwhile other work can go on", job.id, job.id))]));
        if call.background { return long("has begun") }
        match tokio::time::timeout(PATIENCE, done).await {
            Ok(r) => {
                let mut out = answer(r.unwrap_or_else(|_| fail("Kanade failed while doing this")));
                // An assistant that does not wait still learns what the user answered meanwhile.
                if let Some(t) = call.song.and_then(|s| told.answers(&by, s)) { out.content.push(ContentBlock::text(format!("MEANWHILE: {t}"))) }
                Ok(out)
            }
            Err(_) => long("takes longer and goes on"),
        }
    }

    /// Notes who calls and how, for the tools to find.
    fn prepare(&self, request: &mut CallToolRequestParams, context: &mut RequestContext<RoleServer>) {
        self.meet(context);
        let mut background = false;
        let mut song = None;
        if let Some(a) = &mut request.arguments {
            background = a.remove("background").is_some_and(|b| b == true);
            song = a.get("song").and_then(|s| serde_json::from_value(s.clone()).ok());
        }
        let by = Author::Agent(self.who.get().cloned().unwrap_or("Agent".into()).into());
        // An assistant that must ask first works on a copy, and need not know.
        if let (Some(id), Some(a)) = (song, &mut request.arguments) {
            let looks = Self::tool_router().get(&request.name).and_then(|t| t.annotations.as_ref()?.read_only_hint) == Some(true);
            a.insert("song".into(), self.studio.place_of_work(id, &by, self.at, &request.name, looks).into());
        }
        let ct = context.ct.clone();
        context.extensions.insert(Call { by, what: request.name.to_string(), song, background, direct: false, gone: Arc::new(move || ct.is_cancelled()) });
    }
}

fn job_line(s: &Studio, j: &crate::jobs::Job) -> String {
    let song = j.song.and_then(|i| s.workspace.song(i).ok()).map_or(String::new(), |x| format!(" of \"{}\"", x.project().name));
    let state = match j.result() {
        None if j.is_stopped() => "is stopping".into(),
        None => format!("{:.0}%", j.progress() * 100.0),
        Some(Ok(_)) => "done".into(),
        Some(Err(e)) => format!("ended: {e}"),
    };
    format!("Job {}: {}{song} for {}, {:.0} s, {state}", j.id, j.what, j.by, j.time().as_secs_f64())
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

fn folder_of(s: &Studio, folder: &Option<PathBuf>, song: Option<SongId>) -> Result<crate::collection::Collection> {
    match (folder, song) {
        (Some(f), _) => crate::collection::Collection::open(f),
        (None, Some(i)) => s.collection_of(i),
        _ => fail("Give `folder`, or a `song` that lies in it"),
    }
}

/// The recipe an agent asks for: a saved one, or a plain one, with its own wishes on top.
fn recipe(p: &Project, a: &Export, shared: impl FnOnce(&str) -> Option<Recipe>) -> Result<Recipe> {
    let mut r = match &a.recipe {
        Some(n) => match p.recipes.iter().find(|r| r.name.eq_ignore_ascii_case(n)).cloned().or_else(|| shared(n)) {
            Some(r) => r,
            None => return fail(format!("There is no recipe \"{n}\". There are: {}", p.recipes.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", "))),
        },
        None => Recipe::default(),
    };
    finite(&[a.from, a.to, a.loudness])?;
    if let Some((from, to)) = part(p, a.from, a.to)? { r.part = Stretch::Beats { from, to } }
    if let Some(x) = a.loop_only { r.part = if x { Stretch::Loop } else { Stretch::Whole } }
    if let Some(x) = &a.path { r.ending = x.extension().unwrap_or_default().to_string_lossy().to_lowercase() }
    let name = |n: &String| Some(n.clone()).filter(|n| !n.is_empty());
    if let Some(x) = &a.scene { r.scene = name(x) }
    if let Some(x) = &a.run { r.run = name(x) }
    if let Some(x) = &a.order { r.order = name(x) }
    if let Some(x) = a.sections { r.sections = x }
    if let Some(x) = &a.each { r.each = name(x) }
    if let Some(x) = &a.shape { r.shape = name(x); r.describe |= r.shape.is_some() }
    if let Some(x) = a.rate { r.rate = x }
    if let Some(x) = a.bits { r.bits = x }
    if let Some(x) = a.quality { r.quality = x }
    if a.loudness.is_some() { r.loudness = a.loudness }
    if let Some(x) = a.seamless_loop { r.echo = if x { Echo::OverStart } else { Echo::Keep } }
    if let Some(x) = a.echo { r.echo = x.into() }
    if let Some(x) = a.mix { r.mix = x }
    if let Some(x) = a.layers { r.layers = x }
    if let Some(x) = a.tracks { r.tracks = x }
    if let Some(x) = a.master_effects { r.master = x }
    if let Some(x) = a.description { r.describe = x }
    if let Some(x) = &a.tags { r.tags = x.clone() }
    Ok(r)
}

/// Writes a song as asked, and remembers how when a name is given for it.
pub fn export(s: &Studio, by: &Author, a: &Export, progress: impl FnMut(f32) -> bool + Send) -> Result<String> {
    let p = s.song(a.song)?.project();
    let mut r = recipe(&p, a, |n| s.collection_of(a.song).ok()?.get(n).ok())?;
    let place = a.path.clone().or(r.place.as_ref().map(|f| f.with_file_name(format!("{}.{}", f.file_name().unwrap_or_default().to_string_lossy(), r.ending))));
    let mut t = String::new();
    if let Some(n) = a.save_as.as_ref().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        r.name = n.to_owned();
        r.place = place.as_ref().map(|f| f.with_extension(""));
        s.edit(a.song, by, &format!("Keep the recipe {n}"), |p| {
            match p.recipes.iter_mut().find(|x| x.name.eq_ignore_ascii_case(n)) { Some(x) => *x = r.clone(), None => p.recipes.push(r.clone()) }
            Ok(())
        })?;
        t = format!("The recipe \"{n}\" is kept with the song\n");
        if a.only_keep { return Ok(t) }
    }
    let Some(place) = place else { return fail("Give `path`") };
    Ok(t + &crate::export::export(s, a.song, &r, &place, a.overwrite, progress)?)
}

/// Makes an instrument from its description, and says what was found.
fn sound_from(s: &Studio, a: &Sound) -> Result<(Instrument, String)> {
    let mut about = String::new();
    let path = || a.path.clone().ok_or_else(|| Error("Give `path`".into()));
    Ok((match a.kind {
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
                None => { let (z, said) = mapping::from_folder_heard(&path()?, a.octaves)?; about += &said; z }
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
        Kind::Patch => {
            let p = patch_from(a.patch.clone(), false)?;
            about = format!("{} with {} parts", p.name, p.parts.len());
            Instrument::Patch(p)
        }
        Kind::Ready => {
            let mut r = s.ready_named(a.ready.as_deref().ok_or_else(|| Error("Give `ready`, the name of the sound".into()))?, false)?.patch;
            turn_knobs(&mut r, a.settings.clone().unwrap_or_default())?;
            about = format!("{}. {}{}", r.name, r.about, if r.knobs.is_empty() { String::new() } else { format!(". Knobs: {}", r.knobs.iter().map(|k| format!("{} {} ({} to {})", k.name, k.value, k.low, k.high)).collect::<Vec<_>>().join(", ")) });
            for x in crate::sources::missing(&r) { let _ = write!(about, ". It is SILENT: its recordings are not on this computer. They belong to {}, which the tool instruments can fetch if the user agrees", x.name); }
            Instrument::Patch(r)
        }
        Kind::Recordings | Kind::Shared => return fail("This is no instrument"),
    }, about))
}

/// Puts a track into a layer by name, made when there is none; an empty name takes it out.
fn join(p: &mut Project, track: Id, name: &str) -> Result<()> {
    let name = name.trim();
    let layer = if name.is_empty() { None } else { Some(p.layers.iter().find(|l| l.name.eq_ignore_ascii_case(name)).map(|l| l.id)) };
    let layer = match layer { Some(None) => Some(p.add_layer(name)), Some(x) => x, None => None };
    p.set_layer(track, layer)
}

/// Refuses connections that would let sound run in a circle, or into a track that plays by itself.
/// Where the sound of a track goes.
fn route(p: &mut Project, id: Id, output: Option<&Which>, sends: &[SendTo]) -> Result<()> {
    if let Some(o) = output {
        let to = track(p, o)?;
        joins(p, id, to)?;
        p.track_mut(id)?.output = Some(to);
    }
    for x in sends {
        let to = track(p, &x.to)?;
        if x.gain_db.is_some() { joins(p, id, to)? }
        let sends = &mut p.track_mut(id)?.sends;
        sends.retain(|s| s.to != to);
        sends.extend(x.gain_db.map(|gain_db| kanade_core::Send { to, gain_db: gain_db.min(24.0) }));
    }
    Ok(())
}

fn joins(p: &Project, from: Id, to: Id) -> Result<()> {
    if !p.track(to)?.is_bus() {
        return fail(format!("{} is not a shared track. Make one with track_add", p.track(to)?.name));
    }
    if from == MASTER || p.would_loop(from, to) { fail("Sound would run in a circle that way") } else { Ok(()) }
}

fn split_envelope(settings: Option<Map<String, Value>>, now: &Envelope) -> Result<Envelope> {
    merge(now, settings.unwrap_or_default(), "the sampler")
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

    #[tool(description = "Open a .kanade file, or a folder of text with that ending. A file that is already open is shared, not opened twice")]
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
            Ok(format!("Saved as {}", s.save_as(a.song, a.path.as_deref(), a.pack, a.as_text)?.display()).into())
        })
        .await
    }

    #[tool(description = "Close a song. Refuses when there are unsaved changes, unless discard is set")]
    async fn song_close(&self, Parameters(a): Parameters<Close>, call: Call) -> Out {
        self.run(call, move |s, _| s.close(a.song, a.discard).map(|_| "Closed".into())).await
    }

    #[tool(description = "Everything in a song: tracks with their sound, level, effects and what is placed on them, patterns, automation, open comments, with their numbers. Notes: pattern_read", annotations(read_only_hint = true))]
    async fn song_read(&self, Parameters(a): Parameters<Only>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let mut t = s.idea_note(a.song) + &text::overview(&s.song(a.song)?.project());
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
                    p.markers = m.into_iter().map(|m| Marker { beat: m.beat.max(0.0), name: m.name, role: m.purpose.map(Into::into) }).collect();
                    p.markers.sort_by(|a, b| a.beat.total_cmp(&b.beat));
                }
                if let Some(mut l) = a.exits {
                    if l.iter().any(|x| !(*x >= 0.0 && x.is_finite())) { return fail("`exits` are beats from 0") }
                    l.sort_by(f64::total_cmp);
                    l.dedup();
                    p.exits = l;
                }
                if let Some(l) = a.loop_beats {
                    p.loop_range = match l[..] {
                        [] => None,
                        [a, b] if a >= 0.0 && b > a => Some((a, b)),
                        _ => return fail("loop_beats must be [from, to]"),
                    };
                }
                if let Some(x) = a.ask_first {
                    if !x && p.ask && *by != Author::User { return fail("Only the user can turn this off") }
                    p.ask = x;
                }
                if let Some(x) = a.style { p.style = Some(x.trim().to_owned()).filter(|x| !x.is_empty()) }
                if let Some(n) = a.remove_recipe {
                    let before = p.recipes.len();
                    p.recipes.retain(|r| !r.name.eq_ignore_ascii_case(&n));
                    if p.recipes.len() == before { return fail(format!("There is no recipe \"{n}\"")) }
                }
                Ok(())
            })?;
            Ok("Changed".into())
        })
        .await
    }

    #[tool(description = "Add a track: an instrument that plays patterns, a place for recordings, or a shared track for effects")]
    async fn track_add(&self, Parameters(a): Parameters<TrackAdd>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let (source, about) = match a.sound.kind {
                Kind::Recordings => (Source::Recordings, String::new()),
                Kind::Shared => (Source::Bus, String::new()),
                _ => sound_from(s, &a.sound).map(|(i, t)| (Source::Instrument(Arc::new(i)), t))?,
            };
            let is_plugin = matches!(a.sound.kind, Kind::Plugin);
            let id = s.edit(a.song, by, &format!("Add {}", a.name), |p| {
                let id = p.add_track(&a.name, source);
                let t = p.track_mut(id)?;
                t.gain_db = a.gain_db.unwrap_or(0.0).min(24.0);
                t.pan = a.pan.unwrap_or(0.0).clamp(-1.0, 1.0);
                if let Some(l) = &a.layer { join(p, id, l)? }
                if let Some(f) = a.far { crate::mix::set_far(p, id, f)? }
                route(p, id, a.output.as_ref(), &a.sends)?;
                Ok(id)
            })?;
            let t = format!("Track [{id}] {}. {about}", a.name);
            if is_plugin { loaded(s, a.song, t) } else { Ok(t.into()) }
        })
        .await
    }

    #[tool(description = "Change a track: name, level, pan, mute, solo, colour, place, sends, output, the settings of its instrument or another instrument; or `copy` it, to try something without touching it; or remove it")]
    async fn track_change(&self, Parameters(a): Parameters<TrackChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let is_plugin = matches!(&a.sound, Some(Sound { kind: Kind::Plugin, .. }));
            let sound = a.sound.as_ref().map(|x| sound_from(s, x)).transpose()?;
            if a.copy && a.remove { return fail("Give either `copy` or `remove`") }
            let t = s.edit(a.song, by, if a.remove { "Remove a track" } else if a.copy { "Copy a track" } else { "Change a track" }, |p| {
                let mut id = track(p, &a.track)?;
                if a.copy { id = p.copy_track(id, a.with_parts)? }
                if a.remove {
                    return p.remove_track(id).map(|_| "Removed".to_owned());
                }
                let mut about = String::new();
                if let Some((sound, x)) = sound {
                    p.set_sound(id, sound)?;
                    about = x;
                }
                route(p, id, a.output.as_ref(), &a.sends.unwrap_or_default())?;
                if a.settings.is_some() || a.program.is_some() || a.bank.is_some() {
                    match p.sound_mut(id)? {
                        Instrument::Synth(x) => *x = merge(x, a.settings.unwrap_or_default(), "the synth")?,
                        Instrument::Sampler { envelope, .. } => *envelope = split_envelope(a.settings, envelope)?,
                        Instrument::SoundFont { path, bank, program } => {
                            let (b, n) = (a.bank.unwrap_or(*bank), a.program.unwrap_or(*program));
                            about = check_font(path, b, n)?;
                            (*bank, *program) = (b, n);
                        }
                        Instrument::Patch(x) => turn_knobs(x, a.settings.unwrap_or_default())?,
                        Instrument::Plugin(_) => return fail("Change a plugin with plugin_set or in its window"),
                    }
                }
                if let Some(x) = a.wheel {
                    let Instrument::Plugin(r) = p.sound_mut(id)? else { return fail("Only plugins have a pitch wheel. Built-in sounds slide as far as asked") };
                    if !(1.0..=48.0).contains(&x) { return fail("`wheel` must be from 1 to 48 semitones") }
                    r.wheel = x;
                }
                if let Some(l) = &a.layer { join(p, id, l)? }
                let t = p.track_mut(id)?;
                if let Some(x) = a.freeze {
                    if x && t.is_bus() { return fail("Shared tracks cannot be frozen: what they play depends on others") }
                    t.frozen = x;
                }
                if let Some(x) = a.rename { t.name = x }
                if let Some(x) = a.pan { t.pan = x.clamp(-1.0, 1.0) }
                if let Some(x) = a.mute { t.mute = x }
                if let Some(x) = a.solo { t.solo = x }
                if let Some([r, g, b]) = a.color { t.color = kanade_core::Color(r, g, b) }
                if let Some(x) = a.position { p.move_track(id, x)? }
                if let Some(x) = a.gain_db { p.set_level(id, x)? }
                p.tidy();
                Ok(format!("Track [{id}] {} is set. {about}", p.track(id)?.name))
            })?;
            if is_plugin { loaded(s, a.song, t) } else { Ok(t.into()) }
        })
        .await
    }

    #[tool(description = "Write notes into one or more patterns, and place them on tracks. A pattern's earlier notes are replaced unless `add` is set")]
    async fn pattern_write(&self, Parameters(a): Parameters<PatternWrite>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let mut t = String::new();
            s.edit(a.song, by, "Write notes", |p| {
                let bar = p.beats_per_bar as f64;
                let mut written: Vec<Id> = vec![];
                for part in &a.parts {
                    finite(&[part.length, part.chord_beats])?;
                    let on = part.track.as_ref().map(|w| player(p, w)).transpose()?;
                    let id = match (pattern(p, &part.pattern), &part.pattern) {
                        (Ok(id), _) => id,
                        (Err(_), Which::Name(n)) if n.parse::<u32>().is_err() => p.add_pattern(n, 0.0),
                        (Err(e), _) => return Err(e),
                    };
                    if written.contains(&id) && !part.add {
                        return fail(format!("Two parts write into {}. Each track needs a pattern of its own; for a second voice set `add`", p.pattern(id)?.name));
                    }
                    written.push(id);
                    let v = part.velocity.unwrap_or(90).clamp(1, 127);
                    if !(part.start >= 0.0 && part.start.is_finite()) {
                        return fail("`start` must be 0 or more");
                    }
                    let mut fresh: Vec<Note> = vec![];
                    if let Some(m) = &part.melody {
                        fresh.extend(notation::melody(m, part.start, v)?.0);
                        for (i, _) in m.match_indices('|') {
                            let at = part.start + notation::melody(&m[..i], 0.0, v)?.1;
                            if ((at / bar).round() * bar - at).abs() > 0.02 {
                                let _ = writeln!(t, "CHECK: in {} a bar line stands at beat {}, but bars last {}", p.pattern(id)?.name, num(at), num(bar));
                                break;
                            }
                        }
                    }
                    if let Some(row) = &part.chords {
                        let row = chord_row(row)?;
                        let mut n = compose::play_chords(&row, &compose::Playing { style: part.style.as_deref().unwrap_or("held"), beats: part.chord_beats.unwrap_or(bar), middle: part.middle.unwrap_or(60).clamp(24, 108), velocity: v, every: part.every, voices: part.voices, voice: part.voice, open: part.open })?;
                        n.iter_mut().for_each(|n| n.start += part.start);
                        fresh.extend(n);
                    }
                    for (pitch, line) in part.drums.iter().flatten() {
                        let Some(line) = line.as_str() else { return fail("Each drum line must be text") };
                        let step = part.step.unwrap_or(0.25);
                        if !(step > 0.0 && step.is_finite()) {
                            return fail("`step` must be above 0");
                        }
                        fresh.extend(notation::steps(line, part.start, step, theory::parse_note(pitch)?, v)?.0);
                    }
                    for n in &mut fresh {
                        let x = n.pitch as i32 + part.transpose;
                        n.pitch = u8::try_from(x).ok().filter(|x| *x < 128).ok_or_else(|| Error("transpose moves notes out of range".into()))?;
                    }
                    let q = p.pattern_mut(id)?;
                    if !part.add { q.notes.clear() }
                    q.notes.extend(fresh);
                    q.sort();
                    let end = q.notes.iter().map(Note::end).fold(0.0, f64::max);
                    q.length = match part.length {
                        Some(l) if l > 0.0 => l,
                        Some(_) => return fail("`length` must be above 0"),
                        None => q.length.max(((end / bar - 1e-6).ceil() * bar).max(bar)),
                    };
                    if let Some(l) = &part.loudness { q.set_swell(l.iter().map(|x| (x[0], x[1] as f32)).collect())? }
                    let (name, length) = (q.name.clone(), q.length);
                    let _ = write!(t, "[{id}] {name}: {} notes, {} beats long", q.notes.len(), num(length));
                    if end > length + 1e-6 {
                        let _ = write!(t, "; notes after that are not heard (the last ends at {})", num(end));
                    }
                    let here = |p: &Project, track: Id| p.clips.iter().filter(|c| c.track == track && c.pattern() == Some(id)).map(|c| c.start).collect::<Vec<_>>();
                    match on {
                        Some(track) => {
                            let there = here(p, track);
                            let wish = part.at.clone().unwrap_or_else(|| if there.is_empty() { vec![0.0] } else { vec![] });
                            for at in wish.into_iter().filter(|b| !there.iter().any(|x| (x - b).abs() < 1e-6)) {
                                if !(at >= 0.0 && at.is_finite()) { return fail("Beats in `at` must be 0 or more") }
                                p.add_clip(track, at, length, Content::Pattern { pattern: id })?;
                            }
                            let _ = write!(t, ", on {} at {}", p.track(track)?.name, here(p, track).iter().map(|b| num(*b)).collect::<Vec<_>>().join(", "));
                        }
                        None if part.at.is_some() => return fail("Give `track` together with `at`"),
                        None if !p.clips.iter().any(|c| c.pattern() == Some(id)) => t += ". It is not placed on a track yet, so it is not heard",
                        None => {}
                    }
                    t += "\n";
                }
                Ok(())
            })?;
            Ok(t.trim_end().into())
        })
        .await
    }

    #[tool(description = "The notes of a pattern, in the notation pattern_write takes", annotations(read_only_hint = true))]
    async fn pattern_read(&self, Parameters(a): Parameters<PatternRead>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let p = s.song(a.song)?.project();
            let q = p.pattern(pattern(&p, &a.pattern)?)?;
            let mut t = format!("[{}] {}, {} beats\n", q.id, q.name, num(q.length));
            for line in text::melody(q, p.beats_per_bar, p.key.is_some_and(|k| k.flats())) {
                let _ = writeln!(t, "{line}");
            }
            if !q.swell.is_empty() { let _ = writeln!(t, "loudness: {}", text::points(&q.swell)); }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Change notes that exist: transpose, move, stretch, make human, swell, slide and vibrato, quantize, copy, delete; or rename or remove a pattern")]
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
                let (key, bar) = (p.key, p.beats_per_bar as f64);
                let who = p.clips.iter().find(|c| c.pattern() == Some(id)).and_then(|c| p.track(c.track).ok()).map_or(kanade_core::perform::Player::Wind, |t| kanade_core::perform::Player::of(&t.name));
                if a.fit_key && key.is_none() {
                    return fail("The song has no key yet. Set it with song_change");
                }
                let q = p.pattern_mut(id)?;
                let (from, to) = (a.from.unwrap_or(0.0), a.to.unwrap_or(f64::INFINITY));
                let all = a.from.is_none() && a.to.is_none();
                let chosen = |n: &Note| n.start >= from - 1e-9 && n.start < to - 1e-9;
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
                    if let Some(b) = a.bend.as_ref().filter(|b| b.at_least.is_none_or(|l| n.length >= l - 1e-6)) {
                        let to = &mut n.bend;
                        for (x, new) in [(&mut to.from, b.from), (&mut to.slide, b.slide), (&mut to.to, b.to), (&mut to.fall, b.fall), (&mut to.vibrato, b.vibrato), (&mut to.delay, b.delay), (&mut to.speed, b.speed), (&mut to.swell, b.swell)] {
                            if let Some(new) = new { *x = new }
                        }
                        to.joined = b.joined.unwrap_or(to.joined);
                        to.check()?;
                    }
                }
                let mut played = String::new();
                if let Some(x) = &a.perform {
                    let (mut l, rest): (Vec<Note>, Vec<Note>) = q.notes.iter().partition(|n| chosen(n));
                    let (d, swell) = kanade_core::perform::perform(&mut l, x.how.map_or(who, Into::into), x.much.unwrap_or(0.6), bar, x.seed.unwrap_or(id))?;
                    q.notes = rest;
                    q.notes.extend(l);
                    // The breath of the line is that of the whole part, or it is left alone.
                    if all && !swell.is_empty() { q.set_swell(swell)? }
                    played = format!(". Played with {}", d.words());
                }
                if let (Some(x), true) = (a.stretch, all) {
                    q.length *= x;
                    q.swell.iter_mut().for_each(|p| p.0 *= x);
                }
                if let Some(l) = &a.loudness { q.set_swell(l.iter().map(|x| (x[0], x[1] as f32)).collect())? }
                if let Some(l) = a.length { q.length = positive(l, "length")? }
                if let Some(n) = a.rename { q.name = n }
                q.sort();
                t = format!("{count} notes changed in [{id}] {}, {} beats{played}", q.name, num(q.length));
                if a.perform.is_some() {
                    let still = kanade_core::perform::one_vibrato(p, id);
                    if !still.is_empty() { t += &format!(". The `vibrato` knob of {} is at 0 now, for all its parts: the notes waver by themselves", still.join(", ")) }
                }
                Ok(())
            })?;
            Ok(if t.is_empty() { "Removed".into() } else { t }.into())
        })
        .await
    }

    #[tool(description = "Place patterns or sound files on tracks")]
    async fn clips_place(&self, Parameters(a): Parameters<ClipsPlace>, call: Call) -> Out {
        self.run(call, move |s, by| {
            // Files are read before the song is locked, so nobody waits for the disk.
            let mut lengths = std::collections::HashMap::new();
            for f in a.clips.iter().filter_map(|c| c.audio.as_ref()) {
                if !lengths.contains_key(f) {
                    let x = Sample::read(f)?;
                    let at = |c: &Place| crate::mix::loudest_at(&x, c.semitones.unwrap_or(0.0), c.reverse);
                    let peaks: Vec<(u32, bool, f64)> = a.clips.iter().filter(|c| c.audio.as_ref() == Some(f) && c.loudest_at.is_some()).map(|c| (c.semitones.unwrap_or(0.0).to_bits(), c.reverse, at(c))).collect();
                    lengths.insert(f.clone(), (x.seconds(), peaks));
                }
            }
            let ids = s.edit(a.song, by, "Place clips", |p| {
                let mut ids = vec![];
                for c in a.clips {
                    finite(&[c.start, c.loudest_at, c.length, Some(c.offset), c.fade_in, c.fade_out])?;
                    let start = match (c.start, c.loudest_at, &c.audio) {
                        (Some(x), None, _) => x,
                        (None, Some(b), Some(f)) => {
                            let kind = (c.semitones.unwrap_or(0.0).to_bits(), c.reverse);
                            let peak = lengths[f].1.iter().find(|x| (x.0, x.1) == kind).map_or(0.0, |x| x.2);
                            crate::mix::begin_for(p, b, peak, c.offset)?
                        }
                        (None, Some(_), None) => return fail("`loudest_at` is for sound files. Give patterns a `start`"),
                        _ => return fail("Give each clip either `start` or, for a sound file, `loudest_at`"),
                    };
                    if start < 0.0 || c.offset < 0.0 || c.length.is_some_and(|l| l <= 0.0) {
                        return fail("start and offset must be 0 or more, and length above 0");
                    }
                    let place = match (track(p, &c.track), &c.track) {
                        (Ok(t), _) => t,
                        (Err(_), Which::Name(n)) if c.audio.is_some() && n.parse::<u32>().is_err() => p.add_track(n, Source::Recordings),
                        (Err(e), _) => return Err(e),
                    };
                    let (content, whole) = match (c.pattern, c.audio) {
                        (Some(w), None) => {
                            let id = pattern(p, &w)?;
                            (Content::Pattern { pattern: id }, p.pattern(id)?.length)
                        }
                        (None, Some(path)) => {
                            let seconds = lengths[&path].0;
                            let semitones = c.semitones.unwrap_or(0.0);
                            let clock = p.clock();
                            let whole = clock.beat(clock.seconds(start) + seconds / 2f64.powf(semitones as f64 / 12.0)) - start;
                            (Content::Audio { path, seconds, gain_db: c.gain_db.unwrap_or(0.0), fade_in: c.fade_in.unwrap_or(0.0).max(0.0), fade_out: c.fade_out.unwrap_or(0.0).max(0.0), semitones, reverse: c.reverse, effects: vec![] }, whole)
                        }
                        _ => return fail("Each clip needs either `pattern` or `audio`"),
                    };
                    let id = p.add_clip(place, start, c.length.unwrap_or((whole - c.offset).max(0.01)), content)?;
                    p.clip_mut(id)?.offset = c.offset;
                    ids.push(id);
                }
                Ok(ids)
            })?;
            Ok(format!("Placed clips {ids:?}").into())
        })
        .await
    }

    #[tool(description = "Cut, move, copy, trim, mute, reverse or remove clips")]
    async fn clips_change(&self, Parameters(a): Parameters<ClipsChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            finite(&[a.move_by, a.begin_at, a.length, a.offset, a.fade_in, a.fade_out])?;
            let ids = s.edit(a.song, by, if a.remove { "Remove clips" } else { "Change clips" }, |p| {
                a.clips.iter().try_for_each(|c| p.clip(*c).map(|_| ()))?;
                if a.remove {
                    p.clips.retain(|c| !a.clips.contains(&c.id));
                    return Ok(vec![]);
                }
                let place = a.track.map(|t| track(p, &t)).transpose()?;
                let shows = a.pattern.map(|q| pattern(p, &q)).transpose()?;
                let mut ids = a.clips.clone();
                if a.copy {
                    for i in &mut ids { *i = p.copy_clip(*i)? }
                }
                for beat in &a.cut_at {
                    let over: Vec<Id> = ids.iter().copied().filter(|i| p.clip(*i).is_ok_and(|c| c.start < beat - 1e-6 && c.end() > beat + 1e-6)).collect();
                    if over.is_empty() { return fail(format!("None of these clips has beat {} inside it", num(*beat))) }
                    for i in over { ids.push(p.cut_clip(i, *beat)?) }
                }
                for i in &ids {
                    if let Some(x) = place { let content = p.clip(*i)?.content.clone(); p.fits(x, &content)? }
                    let c = p.clip_mut(*i)?;
                    if let Some(x) = a.begin_at { let by = x - c.start; (c.start, c.length, c.offset) = (x, c.length - by, c.offset + by) }
                    if let Some(x) = a.move_by { c.start += x }
                    if let Some(x) = place { c.track = x }
                    if let Some(x) = a.length { c.length = x }
                    if let Some(x) = a.offset { c.offset = x }
                    if let Some(x) = a.mute { c.mute = x }
                    if c.start < 0.0 || c.length <= 0.0 || c.offset < 0.0 {
                        return fail("That would put a clip before the start, or leave it empty");
                    }
                    if let (Content::Pattern { pattern }, Some(x)) = (&mut c.content, shows) { *pattern = x }
                    if let Content::Audio { gain_db, fade_in, fade_out, semitones, reverse, .. } = &mut c.content {
                        if let Some(x) = a.semitones { *semitones = x.clamp(-48.0, 48.0) }
                        if let Some(x) = a.reverse { *reverse = x }
                        if let Some(x) = a.gain_db { *gain_db = x }
                        if let Some(x) = a.fade_in { *fade_in = x.max(0.0) }
                        if let Some(x) = a.fade_out { *fade_out = x.max(0.0) }
                    }
                }
                Ok(ids)
            })?;
            let p = s.song(a.song)?.project();
            Ok(if ids.is_empty() { "Removed".into() } else { ids.iter().filter_map(|i| p.clip(*i).ok()).map(|c| format!("[{}] {} to {}", c.id, num(c.start), num(c.end()))).collect::<Vec<_>>().join(", ") }.into())
        })
        .await
    }

    #[tool(description = "Put an effect or plugin on a track, or on a single recording. Mastering: effects on \"Master\", ending with a limiter")]
    async fn effect_add(&self, Parameters(a): Parameters<EffectAdd>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let kind = match EffectKind::preset(&a.effect) {
                None if a.effect.eq_ignore_ascii_case("patch") => EffectKind::Patch(patch_from(a.patch, true)?),
                Some(k) => merge(&k, a.settings.unwrap_or_default(), &a.effect)?,
                // A plugin of the same name can still be had by its path.
                None => match s.ready_named(&a.effect, true) {
                    Ok(r) => { let mut x = r.patch; turn_knobs(&mut x, a.settings.unwrap_or_default())?; EffectKind::Patch(x) }
                    Err(_) => EffectKind::Plugin(plugin_named(s, &a.effect)?),
                },
            };
            let is_plugin = matches!(kind, EffectKind::Plugin(_));
            let about = text::effect(&kind);
            let id = s.edit(a.song, by, &format!("Add {}", a.effect), |p| {
                let t = match (&a.track, a.clip) {
                    (Some(w), None) => track(p, w)?,
                    (None, Some(c)) => p.clip(c)?.id,
                    _ => return fail("Give either `track` or `clip`"),
                };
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
                if a.patch.is_some() { e.kind = Arc::new(EffectKind::Patch(patch_from(a.patch, true)?)) }
                if let Some(x) = a.settings {
                    match Arc::make_mut(&mut e.kind) {
                        EffectKind::Plugin(_) => return fail("Change a plugin with plugin_set or in its window"),
                        EffectKind::Patch(p) => turn_knobs(p, x)?,
                        k => *k = merge(k, x, "the effect")?,
                    }
                }
                if let Some(x) = a.mix { e.mix = x.clamp(0.0, 1.0) }
                if let Some(x) = a.enabled { e.enabled = x }
                let about = text::effect(&e.kind);
                if a.remove {
                    p.remove_effect(a.effect)?;
                } else if let Some(to) = a.position {
                    let l = p.chain_with(a.effect)?;
                    if let Some(i) = l.iter().position(|e| e.id == a.effect) {
                        let e = l.remove(i);
                        l.insert(to.min(l.len()), e);
                    }
                }
                Ok(if a.remove { "Removed".into() } else { about })
            })?;
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Change a layer: a group of tracks that is heard, levelled and exported as one, such as rhythm, melody or voices. Made when none has this name")]
    async fn layer_change(&self, Parameters(a): Parameters<LayerChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let t = s.edit(a.song, by, if a.remove { "Remove a layer" } else { "Change a layer" }, |p| {
                let id = match (&a.layer, layer(p, &a.layer)) {
                    (_, Ok(id)) => id,
                    (Which::Name(n), Err(_)) if !a.remove && !n.trim().is_empty() => p.add_layer(n.trim()),
                    (_, Err(e)) => return Err(e),
                };
                if a.remove { return p.remove_layer(id).map(|_| "Removed. Its tracks stay".to_owned()) }
                if let Some(list) = &a.tracks {
                    let ids = list.iter().map(|w| track(p, w)).collect::<Result<Vec<_>>>()?;
                    p.tracks.iter_mut().filter(|t| t.layer == Some(id)).for_each(|t| t.layer = None);
                    for t in ids { p.set_layer(t, Some(id))? }
                }
                if let Some(x) = a.gain_db { p.set_layer_level(id, x)? }
                let l = p.layer_mut(id)?;
                if let Some(x) = a.rename { l.name = x }
                if let Some(x) = a.mute { l.mute = x }
                if let Some(x) = a.solo { l.solo = x }
                if let Some(x) = a.needed { l.needed = x }
                if let Some([r, g, b]) = a.color { l.color = kanade_core::Color(r, g, b) }
                let name = l.name.clone();
                Ok(format!("Layer [{id}] {name} holds {}", p.rows().filter(|t| t.layer == Some(id)).map(|t| t.name.as_str()).collect::<Vec<_>>().join(", ")))
            })?;
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Look into a collection: a folder of songs that belong together, with the themes (melodies), sounds, style sheets and export recipes they share. Says which songs go well after one another", annotations(read_only_hint = true))]
    async fn collection(&self, Parameters(a): Parameters<CollectionRead>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let c = folder_of(s, &a.folder, a.song)?;
            Ok(crate::collection::words(s, &c, a.song.and_then(|i| s.song(i).ok()?.lock().path.clone()).as_deref()).into())
        })
        .await
    }

    #[tool(description = "Make a collection, or keep something in it for all its songs: a melody as a theme, a track's sound, an export recipe, or a style sheet (tempo, scales, instruments, tone, things to avoid) that songs can follow")]
    async fn collection_change(&self, Parameters(a): Parameters<CollectionChange>, call: Call) -> Out {
        use crate::collection::{Collection, KeptSound, Style, Theme};
        self.run(call, move |s, by| {
            let mut c = if a.create { Collection::create(a.folder.as_deref().ok_or_else(|| Error("Give `folder`".into()))?, a.name.as_deref().unwrap_or_default())? } else { folder_of(s, &a.folder, a.song)? };
            let mut t = if a.create { format!("{} is a collection now. Save songs into its folder\n", c.head.name) } else { String::new() };
            if a.name.is_some() && !a.create || a.notes.is_some() {
                if let Some(x) = a.name { c.head.name = x }
                if let Some(x) = a.notes { c.head.notes = x }
                c.save()?;
                t += "Changed\n";
            }
            let song = || a.song.ok_or_else(|| Error("Give `song`, to keep something from it".into()));
            if let Some(x) = &a.keep_theme {
                let q = pattern(&*s.song(song()?)?.project(), &x.pattern)?;
                s.keep_theme(by, &c, song()?, q, x.name.trim(), &x.about)?;
                let _ = writeln!(t, "The theme {} is kept", x.name);
            }
            if let Some(x) = &a.keep_sound {
                let k = track(&*s.song(song()?)?.project(), &x.track)?;
                s.keep_sound(&c, song()?, k, x.name.trim(), &x.about)?;
                let _ = writeln!(t, "The sound {} is kept", x.name);
            }
            if let Some(n) = &a.keep_recipe {
                let p = s.song(song()?)?.project();
                let mut r = p.recipes.iter().find(|r| r.name.eq_ignore_ascii_case(n)).cloned().ok_or_else(|| Error(format!("The song has no recipe \"{n}\"")))?;
                r.place = None;
                c.keep(&r)?;
                let _ = writeln!(t, "The recipe {} is kept", r.name);
            }
            if let Some(x) = a.style {
                finite(&x.tempo.iter().chain(&x.loudness).flatten().map(|v| Some(*v)).collect::<Vec<_>>())?;
                let mut y = c.get::<Style>(&x.name).unwrap_or_default();
                if x.like_song { y = s.style_like(song()?, x.name.trim())? }
                y.name = x.name.trim().into();
                for k in x.keys.iter().flatten() { if Key::parse(k).is_err() { Key::parse(&format!("C {k}"))?; } }
                if let Some(v) = x.about { y.about = v }
                if let Some(v) = x.keys { y.keys = v }
                if let Some(v) = x.instruments { y.instruments = v }
                if let Some(v) = x.avoid { y.avoid = v }
                y.tempo = x.tempo.or(y.tempo);
                y.beats_per_bar = x.beats_per_bar.or(y.beats_per_bar);
                y.loudness = x.loudness.or(y.loudness);
                y.tone = x.tone.or(y.tone);
                c.keep(&y)?;
                let _ = writeln!(t, "The style sheet {} is kept. Songs follow it with song_change `style`", y.name);
            }
            if let Some(x) = &a.remove {
                match x.kind {
                    Shared::Theme => c.remove::<Theme>(&x.name),
                    Shared::Style => c.remove::<Style>(&x.name),
                    Shared::Sound => c.remove::<KeptSound>(&x.name),
                    Shared::Recipe => c.remove::<Recipe>(&x.name),
                }?;
                let _ = writeln!(t, "{} is removed", x.name);
            }
            if t.is_empty() { return fail("Say what to change") }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Use something of the collection in a song: a theme, fitted to its key, pace and instrument, or a kept sound with its effects")]
    async fn collection_place(&self, Parameters(a): Parameters<CollectionPlace>, call: Call) -> Out {
        self.run(call, move |s, by| {
            finite(&[Some(a.beat), a.stretch])?;
            let c = folder_of(s, &a.folder, Some(a.song))?;
            let mut on = a.track.as_ref().map(|w| track(&*s.song(a.song)?.project(), w)).transpose()?;
            let mut t = String::new();
            if let Some(n) = &a.sound {
                let x: crate::collection::KeptSound = c.get(n)?;
                let id = s.edit(a.song, by, &format!("Use the sound {}", x.name), |p| x.put(&c, p, on))?;
                let _ = writeln!(t, "The sound {} is on track [{id}]", x.name);
                on = Some(id);
            }
            if let Some(n) = &a.theme {
                let fit = crate::collection::Fit { key: a.key.as_deref().map(Key::parse).transpose()?, keep_scale: a.keep_scale, octaves: a.octaves, stretch: a.stretch };
                let (q, clip) = s.place_theme(by, &c, a.song, n, on.ok_or_else(|| Error("Give `track`".into()))?, a.beat.max(0.0), &fit)?;
                let p = s.song(a.song)?.project();
                let q = p.pattern(q)?;
                let _ = writeln!(t, "Pattern [{}] {}, {} beats, clip [{clip}]\n{}", q.id, q.name, num(q.length), text::melody(q, p.beats_per_bar, p.key.is_some_and(|k| k.flats())).join("\n"));
            }
            if t.is_empty() { return fail("Give `theme` or `sound`") }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Export all songs of a collection that have changed since they were last exported there")]
    async fn collection_export(&self, Parameters(a): Parameters<CollectionExport>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let c = folder_of(s, &a.folder, a.song)?;
            Ok(s.export_collection(&c, &a.to, a.recipe.as_deref(), a.all)?.into())
        })
        .await
    }

    #[tool(description = "Named versions of a song: keep one before larger changes, hear two in turn at equal loudness, see what differs, go back")]
    async fn version(&self, Parameters(a): Parameters<VersionArgs>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let main = s.main_of(a.song);
            let of = |w: &Option<Which>| -> Result<Id> {
                let p = s.song(a.song)?.project();
                find(w.as_ref().ok_or_else(|| Error("Give `version`".into()))?, p.versions.iter().map(|v| (v.id, v.name.as_str())), "version")
            };
            let only = |what: &str| if main != a.song { fail(format!("You work on a proposal now, so versions cannot be {what}")) } else { Ok(()) };
            let name = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
            Ok(match a.action {
                VersionDo::Keep => {
                    s.current(main)?;
                    let name = name.ok_or_else(|| Error("Give `name`".into()))?;
                    let id = s.edit(main, by, &format!("Keep the version {name}"), |p| Ok(p.keep_version(name)))?;
                    if main != a.song { s.follow(a.song) }
                    format!("Version [{id}] {name} is kept with the song")
                }
                VersionDo::List => {
                    let p = s.song(a.song)?.project();
                    let list: Vec<String> = p.versions.iter().map(|v| format!("[{}] {}: {} differences to now", v.id, v.name, differences(&v.song, &p).len())).collect();
                    if list.is_empty() { "No versions are kept".into() } else { list.join("\n") }
                }
                VersionDo::Compare => {
                    let old = s.version_song(a.song, of(&a.version)?)?;
                    let new = match &a.beside { Some(_) => s.version_song(a.song, of(&a.beside)?)?, None => s.current(a.song)? };
                    let list: Vec<String> = differences(&old, &new).into_iter().map(|c| format!("- {}", c.text)).collect();
                    let (x, y) = (s.loudness_of(&old)?, s.loudness_of(&new)?);
                    format!("{}\nLoudness {x:.1} LUFS, then {y:.1}", if list.is_empty() { "Nothing differs".into() } else { list.join("\n") })
                }
                VersionDo::Hear => {
                    let id = a.version.is_some().then(|| of(&a.version)).transpose()?;
                    s.hear(a.song, id.map(|i| Ok::<_, Error>((i, s.version_song(a.song, i)?))).transpose()?)?;
                    s.live(a.song)?.ready();
                    if id.is_some() { "This version is heard in place of the song, at the same place. Start with `playback`" } else { "The song itself is heard again" }.into()
                }
                VersionDo::GoBack => {
                    let id = of(&a.version)?;
                    s.current(a.song)?;
                    s.edit(a.song, by, "Go back to a version", |p| p.go_back(id))?;
                    "The song is what it was".into()
                }
                VersionDo::Rename => {
                    let (id, name) = (of(&a.version)?, name.ok_or_else(|| Error("Give `name`".into()))?);
                    only("renamed")?;
                    s.edit(main, by, "Rename a version", |p| { if let Some(v) = p.versions.iter_mut().find(|v| v.id == id) { Arc::make_mut(v).name = name.into() } Ok(()) })?;
                    "Renamed".into()
                }
                VersionDo::Remove => {
                    let id = of(&a.version)?;
                    only("removed")?;
                    s.edit(main, by, "Remove a version", |p| { p.versions.retain(|v| v.id != id); Ok(()) })?;
                    "Removed".into()
                }
            }.into())
        })
        .await
    }

    #[tool(description = "Several alternatives for some bars of some tracks: add one, switch between them, make variations of the notes, keep one. Only the chosen one is heard; `export` can write each")]
    async fn alternatives(&self, Parameters(a): Parameters<Alternatives>, call: Call) -> Out {
        self.run(call, move |s, by| {
            finite(&[a.from, a.to])?;
            let t = s.edit(a.song, by, "Change alternatives", |p| {
                let known = find(&a.place, p.choices.iter().map(|c| (c.id, c.name.as_str())), "place with alternatives");
                let id = match (known, &a.place, &a.tracks) {
                    (Ok(id), ..) => id,
                    (Err(_), Which::Name(n), Some(l)) if !n.trim().is_empty() => {
                        let tracks = l.iter().map(|w| track(p, w)).collect::<Result<Vec<_>>>()?;
                        let (Some(from), Some(to)) = (a.from, a.to) else { return fail("Give `from` and `to` in beats") };
                        p.add_choice(n.trim(), tracks, from, to)?
                    }
                    (Err(e), ..) => return Err(e),
                };
                let named = |p: &Project, n: &str| -> Result<usize> {
                    let c = p.choice(id)?;
                    c.options.iter().position(|o| o.name.eq_ignore_ascii_case(n.trim())).or(n.trim().parse::<usize>().ok().and_then(|i| i.checked_sub(1)).filter(|i| *i < c.options.len())).ok_or_else(|| Error(format!("{} has no alternative \"{n}\". There are: {}", c.name, c.options.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(", "))))
                };
                if let Some(n) = &a.choose { let i = named(p, n)?; p.switch(id, i)? }
                if let Some(n) = &a.add { p.add_option(id, n.trim(), a.empty)?; }
                if let Some(v) = &a.vary { p.add_variations(id, v.count.unwrap_or(3).clamp(1, 16), v.much.unwrap_or(0.4), v.seed.unwrap_or(1))? }
                if let Some(n) = a.rename { let c = p.choice_mut(id)?; let i = c.now; c.options[i].name = n }
                if let Some(n) = &a.remove { let i = named(p, n)?; p.remove_option(id, i)? }
                if a.keep { p.keep_choice(id)? }
                let Ok(c) = p.choice(id) else { return Ok("Decided. The others are gone".into()) };
                let on: Vec<String> = p.clips.iter().filter(|x| c.tracks.contains(&x.track) && x.start >= c.from - 1e-6 && x.end() <= c.to + 1e-6).map(|x| match x.pattern().and_then(|q| p.pattern(q).ok()) { Some(q) => format!("clip [{}] with pattern [{}] {}", x.id, q.id, q.name), None => format!("clip [{}]", x.id) }).collect();
                Ok(format!("Alternatives [{id}] {}: {}\nHeard now: {}", c.name, c.options.iter().enumerate().map(|(i, o)| format!("{}. {}{}", i + 1, o.name, if i == c.now { " (HEARD)" } else { "" })).collect::<Vec<_>>().join(", "), if on.is_empty() { "nothing".into() } else { on.join(", ") }))
            })?;
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Offer the user something to hear before it is in the song. For a choice, `begin` two to four ideas in turn, each with a name, make the changes for each with the usual tools, then say `ready` and use `wait_for_user`: they switch single changes of all ideas on and off, see and hear them in the song, and keep some, or send comments and wait for more. An idea may also mute or remove tracks. Where the user wants to be asked first, all your changes are a proposal by themselves, and you only say `ready`")]
    async fn proposal(&self, Parameters(a): Parameters<ProposalArgs>, call: Call) -> Out {
        use crate::{drafts, ideas};
        let at = self.at;
        self.run(call, move |s, by| {
            let all = s.proposals(a.song);
            let mine = || match &a.idea {
                Some(n) => s.idea_named(a.song, by, n).ok_or_else(|| Error(format!("You have no idea \"{}\"", n.trim()))),
                None => s.draft_of(a.song, by, at).or_else(|| match &all.iter().filter(|p| p.by == *by).collect::<Vec<_>>()[..] { [one] => Some(one.id), _ => None }).ok_or_else(|| Error("Say which `idea`. `list` shows them".into())),
            };
            // An idea by its number or name; the only one there is needs neither.
            let one = |t: &ideas::Table| -> Result<ideas::Offer> {
                let l = &t.offers;
                match (a.proposal, &a.idea, &l[..]) {
                    (Some(i), ..) => l.iter().find(|o| o.idea.id == i).ok_or_else(|| Error(format!("There is no idea {i} on offer"))),
                    (None, Some(n), _) => l.iter().find(|o| o.idea.name.eq_ignore_ascii_case(n.trim())).ok_or_else(|| Error(format!("There is no idea \"{}\" on offer", n.trim()))),
                    (None, None, [one]) => Ok(one),
                    _ => fail("Say which `idea`"),
                }.cloned()
            };
            let decides = |what: &str| if *by == Author::User { Ok(()) } else { fail(format!("Only the user can {what}. `wait_for_user` waits for that")) };
            let comments = |t: &ideas::Table| -> Result<Vec<(Option<SongId>, String)>> {
                let about = if a.idea.is_some() || a.proposal.is_some() { Some(one(t)?.idea.id) } else { None };
                let mut l: Vec<(Option<SongId>, String)> = a.text.iter().map(|x| (about, x.clone())).collect();
                for (n, x) in a.comments.iter().flatten() { l.push((Some(t.offers.iter().find(|o| o.idea.name.eq_ignore_ascii_case(n.trim())).ok_or_else(|| Error(format!("There is no idea \"{n}\" on offer")))?.idea.id), x.clone())) }
                Ok(l)
            };
            Ok(match a.action {
                ProposalDo::List => {
                    let mut t = s.table(a.song).words();
                    for p in all.iter().filter(|p| !p.ready) { t += &format!("Not offered yet: {}, by {}, with {} changes\n", if p.name.is_empty() { "a proposal".into() } else { format!("\"{}\"", p.name) }, p.by, p.changes.len()) }
                    if t.is_empty() { "Nothing is on offer".into() } else { t }
                }
                ProposalDo::Begin => {
                    let name = a.idea.as_deref().unwrap_or_default();
                    let new = s.idea(a.song, by, at, name, a.from.as_deref())?;
                    if let (Some(t), Some(id)) = (&a.text, s.draft_of(a.song, by, at)) { s.describe_draft(id, t.clone()) }
                    format!("{} \"{}\". What you change in song {} from now on belongs to this idea, and what you read is the song with it. `begin` the next, or say `ready`", if new { "You begin the idea" } else { "You go on with the idea" }, name.trim(), a.song)
                }
                ProposalDo::Ready => {
                    let l = s.offer(a.song, by, a.text.clone())?;
                    format!("{} on offer now, with every change disabled until the user enables it. `wait_for_user` waits for what they say\n{}", if l.len() == 1 { "It is".into() } else { format!("All {} are", l.len()) }, s.table(a.song).words())
                }
                ProposalDo::Withdraw => { s.withdraw(mine()?)?; "Given up. The song is as it was".into() }
                ProposalDo::Say => { s.say(a.song, by, if a.idea.is_some() { Some(mine()?) } else { None }, a.text.as_deref().unwrap_or_default())?; "The user reads it beside your ideas".into() }
                ProposalDo::Enable | ProposalDo::Disable => {
                    let on = a.action == ProposalDo::Enable;
                    let t = s.table(a.song);
                    if a.idea.is_none() && a.proposal.is_none() && a.changes.is_none() && (!on || t.before > 0) { s.switch_all(a.song, on)? } else {
                        let o = one(&t)?;
                        let parts = match &a.changes { Some(l) => drafts::picked(&o.idea, &*s.song(a.song)?.project(), l, a.beats)?, None => o.parts() };
                        s.switch(a.song, o.idea.id, &parts, on)?;
                    }
                    let t = s.table(a.song);
                    if t.on == 0 { "The user hears the song as it is".into() } else { format!("The user hears the song with these on trial\n{}", t.words()) }
                }
                ProposalDo::Solo => {
                    let p = s.as_heard(a.song)?;
                    let id = track(&p, a.track.as_ref().ok_or_else(|| Error("Give `track`".into()))?)?;
                    if s.song(a.song)?.project().track(id).is_ok() { return fail("This track is in the song itself. Use `track_change` with `solo`") }
                    s.trial_track(a.song, id, true)?;
                    if s.table(a.song).solo.contains(&id) { "The user hears this track alone. The same again ends it".into() } else { "The user hears all tracks again".into() }
                }
                ProposalDo::Send => { decides("send comments")?; let t = s.table(a.song); s.send_comments(a.song, &comments(&t)?)?; "Sent. All ideas are still there".into() }
                ProposalDo::Keep => { decides("decide")?; let t = s.table(a.song); s.keep_changes(a.song, &comments(&t)?)?; format!("{} changes are in the song now", t.on) }
            }.into())
        })
        .await
    }

    #[tool(description = "Wait until the user decides on your ideas, comments on them, or writes a comment in the song; says what they did and why. Use it after `proposal` `ready`, or to go on working together. It ends by itself after a while: then wait again, or end your turn", annotations(read_only_hint = true))]
    async fn wait_for_user(&self, Parameters(a): Parameters<WaitForUser>, call: Call) -> Out {
        let s = &self.studio;
        // Claude Code lets a tool wait for half an hour, and goes on with other things meanwhile. Others give up after a minute.
        let usual = if self.who.get().is_some_and(|w| w.replace('-', " ").eq_ignore_ascii_case("claude code")) { 1500.0 } else { PATIENCE.as_secs_f64() };
        let most = Duration::from_secs_f64(a.seconds.filter(|x| x.is_finite()).unwrap_or(usual).clamp(0.0, 1700.0));
        let began = std::time::Instant::now();
        let mut waits = None;
        loop {
            // What nobody hears is kept for the next time.
            if (call.gone)() { return Ok(answer(fail("Nobody waits any more"))) }
            let news = s.song(a.song).map(|x| [s.answers(&call.by, a.song), s.new_comments(&call.by, a.song, &x.project())].into_iter().flatten().collect::<Vec<_>>());
            match news {
                Err(e) => return Ok(answer(Err(e))),
                Ok(l) if !l.is_empty() => return Ok(answer(Ok(l.join("\n").into()))),
                _ if call.direct => return Ok(answer(Ok("The user has not answered".into()))),
                _ if began.elapsed() >= most => return Ok(answer(Ok("The user has not answered yet. Wait again, or end your turn: what they answer then comes with the next tool you use on this song".into()))),
                _ => {}
            }
            waits.get_or_insert_with(|| s.together.wait(&call.by, a.song));
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    #[tool(description = "What the user looks at and has chosen in Kanade's window right now: notes, clips, a stretch, the track, the playhead. Look here first when they say \"this\", \"here\" or \"these notes\"", annotations(read_only_hint = true))]
    async fn user_focus(&self, Parameters(_): Parameters<UserFocus>, call: Call) -> Out {
        self.run(call, move |s, _| Ok(s.focus_words().into())).await
    }

    #[tool(description = "Where the sounds of a song come from: who made them and under which licence, read from what lies beside the files or noted by you. Note only what you know for certain. Writes a list of credits")]
    async fn origins(&self, Parameters(a): Parameters<OriginArgs>, call: Call) -> Out {
        self.run(call, move |s, by| {
            use crate::origins::{describe, note};
            let p = s.song(a.song)?.project();
            Ok(match a.action {
                OriginDo::List => describe(&p, &s.origins(&p)).into(),
                OriginDo::Credits => {
                    let t = s.credits(&p);
                    let Some(f) = &a.path else { return Ok(t.into()) };
                    if f.exists() && !a.overwrite { return fail(format!("{} exists already. Choose another name, or set `overwrite`", f.display())) }
                    std::fs::write(f, &t)?;
                    format!("Wrote {}\n{t}", f.display()).into()
                }
                OriginDo::Set => {
                    let text = |x: &Option<String>| x.as_deref().unwrap_or("").trim().to_owned();
                    let o = kanade_core::Origin { of: vec![], title: text(&a.title), maker: text(&a.maker), licence: text(&a.licence), link: text(&a.link), note: text(&a.note) };
                    if let Some(f) = &a.everywhere { s.everywhere_from(f, o)?; return Ok("Noted for all songs".into()) }
                    let all = s.origins(&p);
                    let mut of = vec![];
                    for n in &a.of {
                        let t = p.tracks.iter().find(|t| t.name.eq_ignore_ascii_case(n)).map(|t| t.id);
                        let here: Vec<String> = all.iter().flat_map(|x| x.names.iter().filter(|m| m.eq_ignore_ascii_case(n) || t.is_some_and(|t| x.tracks.contains(&t))).cloned().collect::<Vec<_>>()).collect();
                        if here.is_empty() { return fail(format!("The song uses no sound \"{n}\"")) }
                        of.extend(here);
                    }
                    if of.is_empty() { return fail("Give `of` or `everywhere`") }
                    s.edit(a.song, by, "Note where sounds come from", |p| { note(p, &of, o); Ok(()) })?;
                    let p = s.song(a.song)?.project();
                    describe(&p, &s.origins(&p)).into()
                }
            })
        })
        .await
    }

    #[tool(description = "Run a small program (Luau) on a song with all of these tools, in one undoable step: for many similar changes, calculated notes and curves, or sounds of your own. If it fails, the song stays as it was. Scripts can be kept by name; several come with Kanade")]
    async fn script(&self, Parameters(a): Parameters<ScriptArgs>, call: Call) -> Out {
        self.run(call, move |s, by| {
            use crate::script::{Given, Script};
            let named = || a.name.as_deref().ok_or_else(|| Error("Give `name`".into()));
            let text = match (&a.text, &a.path) {
                (None, Some(p)) => Some(std::fs::read_to_string(p).map_err(|e| Error(format!("{}: {e}", p.display())))?),
                (Some(_), Some(_)) => return fail("Give `text` or `path`, not both"),
                (t, None) => t.clone(),
            };
            let line = |x: &Script| format!("{}{}: {}\n{}", x.name, if x.built_in { " (comes with Kanade)" } else { "" }, x.about, x.args.iter().map(|a| format!("    {} = {}  {}\n", a.name, a.value, a.about)).collect::<String>());
            Ok(match a.action {
                ScriptDo::List => s.scripts().iter().map(line).collect::<String>().into(),
                ScriptDo::Read => s.script(named()?)?.text.into(),
                ScriptDo::Save => { s.save_script(named()?, text.as_deref().ok_or_else(|| Error("Give `text` or `path`".into()))?)?; "Kept".into() }
                ScriptDo::Data => match a.song { Some(x) => crate::shape::of_song(&*s.song(x)?.project())?, None => crate::shape::of_any_song()? }.into(),
                ScriptDo::Remove => { s.remove_script(named()?)?; "Removed".into() }
                ScriptDo::Run => {
                    let called = a.name.as_deref().or_else(|| a.path.as_ref()?.file_stem()?.to_str()).unwrap_or("Script");
                    let x = match &text { Some(t) => Script::new(called, t, false), None => s.script(named()?)? };
                    let mut args: Map<String, Value> = x.args.iter().map(|a| (a.name.clone(), a.value.clone())).collect();
                    for (k, v) in a.args.unwrap_or_default() {
                        if !x.args.is_empty() && !args.contains_key(&k) { return fail(format!("{} has no \"{k}\". It has: {}", x.name, x.args.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "))) }
                        args.insert(k, v);
                    }
                    s.run_script(by, a.song, &x.name, &x.text, &Given { args, seed: a.seed.unwrap_or(1), files: a.files, memory: None })?
                }
            })
        })
        .await
    }

    #[tool(description = "Make or change a scene: a named state of the layers, such as calm (only strings) or full (all). Hear it with `playback`, export it with `export`. A new one takes the layers as they are, unless `play` or `levels` say otherwise")]
    async fn scene_change(&self, Parameters(a): Parameters<SceneChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let t = s.edit(a.song, by, if a.remove { "Remove a scene" } else { "Change a scene" }, |p| {
                if p.layers.is_empty() { return fail("Scenes are states of layers. Put tracks into layers first, with layer_change") }
                let id = match (&a.scene, scene(p, &a.scene)) {
                    (_, Ok(id)) => id,
                    (Which::Name(n), Err(_)) if !a.remove && !n.trim().is_empty() => p.add_scene(n.trim()),
                    (_, Err(e)) => return Err(e),
                };
                if a.remove { return p.remove_scene(id).map(|_| "Removed".to_owned()) }
                if a.from_layers { p.scene_mut(id)?.levels = p.present_levels() }
                let mut levels = p.scene(id)?.levels.clone();
                for l in p.present_levels() { if !levels.iter().any(|x| x.layer == l.layer) { levels.push(l) } }
                if let Some(list) = &a.play {
                    let ids = list.iter().map(|w| layer(p, w)).collect::<Result<Vec<_>>>()?;
                    levels.iter_mut().for_each(|l| l.on = ids.contains(&l.layer));
                }
                for x in &a.levels {
                    let id = layer(p, &x.layer)?;
                    let l = levels.iter_mut().find(|l| l.layer == id).ok_or_else(|| Error("Unknown layer".into()))?;
                    l.on = x.on.unwrap_or(l.on || x.gain_db.is_some());
                    if let Some(g) = x.gain_db { l.gain_db = g.min(24.0) }
                }
                let x = p.scene_mut(id)?;
                x.levels = levels;
                if let Some(n) = a.rename { x.name = n }
                if a.set_layers { p.apply_scene(id)? }
                let x = p.scene(id)?;
                let on: Vec<&str> = x.levels.iter().filter(|l| l.on).filter_map(|l| p.layer(l.layer).ok()).map(|l| l.name.as_str()).collect();
                Ok(format!("Scene [{id}] {} plays {}", x.name, if on.is_empty() { "nothing".into() } else { on.join(", ") }))
            })?;
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Write a run of scenes: one after another, with fades, while the looped part of the song (or all of it) repeats underneath. Such as 8 bars calm, then full, then only strings. Hear it with `playback`, write it to one file with `export`")]
    async fn scene_run(&self, Parameters(a): Parameters<SceneRun>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let t = s.edit(a.song, by, if a.remove { "Remove a run of scenes" } else { "Change a run of scenes" }, |p| {
                let known = run_of(p, &a.run);
                if a.remove {
                    let id = known?;
                    p.runs.retain(|r| r.id != id);
                    return Ok("Removed".to_owned());
                }
                let bar = p.beats_per_bar as f64;
                let speed = p.clock().bpm_at(p.body().0) / 60.0;
                let list = a.passages.as_ref().map(|l| l.iter().map(|x| {
                    finite(&[x.bars, x.beats, x.seconds, x.fade])?;
                    let beats = match (x.bars, x.beats, x.seconds) {
                        (Some(b), None, None) => b * bar,
                        (None, Some(b), None) => b,
                        // To whole bars, as that is where music changes.
                        (None, None, Some(t)) => (t * speed / bar).round().max(1.0) * bar,
                        _ => return fail("Give every passage `bars`, `beats` or `seconds`"),
                    };
                    if !(beats > 0.0 && beats <= 100_000.0) { return fail("A passage must last some time") }
                    Ok(kanade_core::Passage { scene: scene(p, &x.scene)?, beats, fade: x.fade.unwrap_or(0.0).clamp(0.0, beats) })
                }).collect::<Result<Vec<_>>>()).transpose()?;
                let id = match (known, &a.run, list) {
                    (Ok(id), _, None) => id,
                    (Ok(id), _, Some(l)) => { p.run_mut(id)?.passages = l; id }
                    (Err(_), Which::Name(n), Some(l)) if !n.trim().is_empty() => p.add_run(n.trim(), l),
                    (Err(e), ..) => return Err(e),
                };
                if let Some(n) = a.rename { p.run_mut(id)?.name = n }
                let r = p.run(id)?;
                let beats: f64 = r.passages.iter().map(|x| x.beats).sum();
                Ok(format!("Run [{id}] {} has {} passages and lasts {} bars, about {:.0} s", r.name, r.passages.len(), num(beats / bar), beats / speed))
            })?;
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Put the sections of a song (its markers) into another order, such as Intro, A, A, B, Ending, without copying anything. Hear it with `playback`, write it with `export`")]
    async fn section_order(&self, Parameters(a): Parameters<SectionOrder>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let t = s.edit(a.song, by, if a.remove { "Remove an order of sections" } else { "Change an order of sections" }, |p| {
                let known = order_of(p, &a.order);
                if a.remove {
                    let id = known?;
                    p.orders.retain(|r| r.id != id);
                    return Ok("Removed".to_owned());
                }
                let list = a.sections.as_ref().map(|l| l.iter().map(|n| p.section(n).map(|s| s.name)).collect::<Result<Vec<_>>>()).transpose()?;
                let id = match (known, &a.order, list) {
                    (Ok(id), _, None) => id,
                    (Ok(id), _, Some(l)) => { p.order_mut(id)?.sections = l; id }
                    (Err(_), Which::Name(n), Some(l)) if !n.trim().is_empty() => p.add_order(n.trim(), l),
                    (Err(e), ..) => return Err(e),
                };
                if let Some(n) = a.rename { p.order_mut(id)?.name = n }
                let (q, beats) = p.with_order(id)?;
                let o = p.order(id)?;
                Ok(format!("Order [{id}] {}: {}. {} bars, about {:.0} s", o.name, o.sections.join(", "), num(beats / p.beats_per_bar as f64), q.clock().seconds(beats)))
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
                    w => track(p, w),
                };
                let target = match a.what {
                    Aim::TrackGain => Target::TrackGain { track: track(p, &a.of)? },
                    Aim::TrackPan => Target::TrackPan { track: track(p, &a.of)? },
                    Aim::LayerGain => Target::LayerGain { layer: layer(p, &a.of)? },
                    Aim::Send => {
                        let to = track(p, a.to.as_ref().ok_or_else(|| Error("Give `to`".into()))?)?;
                        let track = track(p, &a.of)?;
                        if !p.track(track)?.sends.iter().any(|s| s.to == to) {
                            return fail("There is no such send yet. Make it with track_change");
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

    #[tool(description = "Installed VST3 and VST2 plugins by kind. A plugin there as both is used as VST3, unless its .dll is given as a full path. The group FL Studio holds its own instruments; with `search`, such as \"harmor pad\", also their ready-made sounds", annotations(read_only_hint = true))]
    async fn plugins_list(&self, Parameters(a): Parameters<Search>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let find = a.search.unwrap_or_default().to_lowercase();
            let mut groups: Vec<(&str, Vec<String>)> = vec![];
            let mut count = 0;
            let words: Vec<&str> = find.split_whitespace().collect();
            let (mut sounds, mut more) = (vec![], 0);
            for x in s.plugins() {
                if !words.is_empty() && a.instruments != Some(false) {
                    for n in x.sounds.iter().map(|n| format!("{}: {}", x.name, n.0)).filter(|n| { let n = n.to_lowercase(); words.iter().all(|w| n.contains(w)) }) {
                        if sounds.len() < 80 { sounds.push(n) } else { more += 1 }
                    }
                }
                if a.instruments.is_some_and(|i| x.instrument.is_some_and(|y| y != i)) || !format!("{} {}", x.name, x.group).to_lowercase().contains(&find) { continue }
                count += 1;
                match groups.iter_mut().find(|g| g.0 == x.group) { Some(g) => g.1.push(x.name), None => groups.push((x.group, vec![x.name])) }
            }
            Ok(format!("{count} plugins\n{}", groups.iter().map(|(g, n)| format!("{g}: {}", n.join(", "))).collect::<Vec<_>>().join("\n"))
                + &if sounds.is_empty() { String::new() } else { format!("\nReady-made sounds, to give as `plugin`:\n{}{}", sounds.join("\n"), if more > 0 { format!("\nand {more} more") } else { String::new() }) })
            .map(Into::into)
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

    #[tool(description = "Look at a tune as a line: its range, where its highest note falls, how it moves, its phrases, and which figures return in it. With `beside`, how much other tunes are like it, in any key and at any speed. It measures and does not judge", annotations(read_only_hint = true))]
    async fn tune_look(&self, Parameters(a): Parameters<TuneLook>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let read = |x: &TuneAt, song: SongId| -> Result<(String, kanade_core::tune::Tune, bool)> {
                finite(&[x.from, x.to])?;
                let p = s.song(song)?.project();
                if x.pattern.is_none() == x.track.is_none() { return fail("Give either the `pattern` or the `track` of each tune") }
                let (mut notes, _) = notes_of(&p, &x.pattern)?;
                let name = match &x.track {
                    Some(w) => { let id = track(&p, w)?; notes.retain(|n| n.0 == id); p.track(id)?.name.clone() }
                    None => pattern(&p, x.pattern.as_ref().unwrap()).and_then(|i| Ok(p.pattern(i)?.name.clone()))?,
                };
                let notes: Vec<Note> = notes.into_iter().map(|n| n.1).filter(|n| n.start >= x.from.unwrap_or(0.0) - 1e-6 && n.start < x.to.unwrap_or(f64::INFINITY)).collect();
                let t = kanade_core::tune::Tune::of(&notes).ok_or_else(|| Error(format!("{name} has fewer than 3 notes there")))?;
                Ok((name, t, p.key.is_some_and(|k| k.flats())))
            };
            let (name, mine, flats) = read(&TuneAt { song: None, pattern: a.pattern, track: a.track, from: a.from, to: a.to }, a.song)?;
            let mut t = format!("{name}: {}", mine.words(flats));
            for b in &a.beside {
                let (other, its, _) = read(b, b.song.unwrap_or(a.song))?;
                let _ = write!(t, "\nBeside {other}: {}", mine.alike(&its).words());
            }
            Ok(t.trim_end().to_owned().into())
        })
        .await
    }

    #[tool(description = "Name the chords of the song or a pattern, guess the key, and point out clashes and notes outside the key", annotations(read_only_hint = true))]
    async fn harmony(&self, Parameters(a): Parameters<Harmony>, call: Call) -> Out {
        self.run(call, move |s, _| {
            finite(&[a.from, a.to, a.grid])?;
            let p = s.song(a.song)?.project();
            let (notes, length) = notes_of(&p, &a.pattern)?;
            let without = a.without.iter().map(|w| track(&p, w)).collect::<Result<Vec<_>>>()?;
            // Drums make no chords, but whoever asks for one pattern gets it.
            let drums = |t: Id| a.pattern.is_none() && p.track(t).is_ok_and(|t| t.instrument().is_some_and(|i| i.is_drums()));
            let mut notes: Vec<Note> = notes.into_iter().filter(|n| !without.contains(&n.0) && !drums(n.0)).map(|n| n.1).collect();
            let (from, to) = (a.from.unwrap_or(0.0).max(0.0), a.to.unwrap_or(length).min(length));
            notes.retain(|n| n.end() > from && n.start < to);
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
                let p = s.as_heard(a.song)?;
                let c = player(&p, a.track.as_ref().ok_or_else(|| Error("Give `track`".into()))?)?;
                let keys = notes.iter().map(|n| theory::parse_note(n)).collect::<Result<Vec<_>>>()?;
                l.ready();
                keys.iter().for_each(|k| l.key(c, *k, Some(0.75)));
                std::thread::sleep(std::time::Duration::from_millis(1000));
                keys.iter().for_each(|k| l.key(c, *k, None));
                return Ok("Played".into());
            }
            if let (Action::Play, Some(q)) = (&a.action, &a.pattern) {
                let p = s.as_heard(a.song)?;
                let q = pattern(&p, q)?;
                let on = a.track.as_ref().map(|w| player(&p, w)).transpose()?;
                l.ready();
                l.play_pattern(q, on, a.beat.unwrap_or(0.0).max(0.0));
                return Ok("Repeating the pattern until it is stopped".into());
            }
            let p = s.song(a.song)?.project();
            if let (Action::Play, Some(r)) = (&a.action, &a.run) {
                let id = run_of(&p, r)?;
                p.with_run(id)?;
                l.ready();
                l.run(id);
                return Ok("Playing the run of scenes".into());
            }
            if let (Action::Play, Some(r)) = (&a.action, &a.order) {
                let id = order_of(&p, r)?;
                p.with_order(id)?;
                l.ready();
                l.order(id);
                return Ok("Playing in that order".into());
            }
            if let Some(x) = &a.scene {
                let id = if matches!(x, Which::Name(n) if n.is_empty()) { None } else { Some(scene(&p, x)?) };
                let when = match a.when { None | Some(SceneWhen::Now) => crate::When::Now, Some(SceneWhen::NextBar) => crate::When::NextBar, Some(SceneWhen::NextSection) => crate::When::NextSection, Some(SceneWhen::NextExit) => crate::When::NextExit };
                finite(&[a.fade])?;
                l.scene(id, when, a.fade.unwrap_or(0.0).clamp(0.0, 1000.0));
                if a.beat.is_none() && l.status().playing { return Ok("The scene changes".into()) }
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
            if let Some(x) = st.scene.and_then(|i| p.scene(i).ok()) { let _ = write!(t, ", scene {}", x.name); }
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
            let (mut all, length) = notes_of(&p, &a.pattern)?;
            if let Some(w) = &a.track { let t = track(&p, w)?; all.retain(|n| n.0 == t) }
            let notes: Vec<Note> = all.iter().map(|n| n.1).collect();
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
                    let list = compose::look_over(&all, key, length, bar, p.bpm());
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
            if let Some(r) = a.rate && !RATES.contains(&r) { return fail("Rates for listening: 44100, 48000, 88200, 96000, or 0 for the sound card's own") }
            let cache_folder = a.cache_folder.map(|f| if f.as_os_str() == "default" { None } else { Some(f) });
            for f in [&a.add_sound_folder, &a.add_plugin_folder, cache_folder.as_ref().unwrap_or(&None)].into_iter().flatten() {
                if !f.is_dir() { return fail(format!("{} is not a folder", f.display())) }
            }
            // What was kept in another place is of no more use there.
            if a.clear_cache || cache_folder.as_ref().is_some_and(|f| *f != s.settings.get().cache_folder) { s.kept.clear() }
            s.settings.change(|x| {
                if let Some(c) = a.cache { x.cache = c }
                if let Some(c) = a.cache_plugins { x.cache_plugins = c }
                if let Some(f) = cache_folder { x.cache_folder = f }
                if let Some(o) = output { x.output = o }
                if let Some(i) = input { x.input = i }
                if let Some(b) = a.block { x.block = (b > 0).then_some(b.clamp(32, 8192)) }
                if let Some(r) = a.rate { x.rate = r }
                if let Some(n) = a.cores { x.cores = (n > 0).then_some(n.min(crate::cores::all())) }
                if let Some(n) = a.live_cores { x.live_cores = (n > 0).then_some(n.min(crate::cores::all())) }
                if let Some(n) = a.memory_gb { x.memory = (n > 0).then_some(n) }
                if let Some(n) = a.kept_gb { x.kept = Some(n.max(1)) }
                if let Some(t) = theme { x.theme = t }
                if let Some(f) = a.follow { x.follow = f }
                if let Some(f) = a.fl_instruments { x.fl_instruments = f }
                if let Some(f) = a.fl_samples { x.fl_samples = f }
                for (list, add, take) in [(&mut x.folders, a.add_sound_folder, a.remove_sound_folder), (&mut x.plugin_folders, a.add_plugin_folder, a.remove_plugin_folder)] {
                    if let Some(f) = add && !list.contains(&f) { list.push(f) }
                    if let Some(f) = take { list.retain(|x| *x != f) }
                }
            });
            if let Some(w) = a.disconnect { w.disconnect()? }
            if let Some(w) = a.connect { w.connect()? }
            let then = a.connect.map_or(String::new(), |w| format!("{} is connected. {}\n", w.name(), w.then()));
            let assistants = Assistant::ALL.map(|w| format!("{} {}", w.name(), w.state().map_or_else(|e| e.0, |s| s.text()))).join("; ");
            let x = s.settings.get();
            let all = |f: &[PathBuf]| if f.is_empty() { "none".into() } else { f.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join("; ") };
            Ok(format!("{then}output: {} (there are: {})\ninput: {} (there are: {})\nblock: {}\nsamples per second while listening: {}\nprocessor cores for exports: {} of {}, for listening: {}\nmemory: at most {} of {:.0} GB before heavy work waits, {:.1} in use\nkept sounds of unchanged tracks: {}{}, {:.1} of {} GB in {}\nsound folders: {}\nFL Studio: {}\nplugin folders besides the usual: {}\ntheme: {} (there are: {})\nfollow: {}\nassistants may install models: {}\nassistants on this computer: {assistants}\nrecent songs: {}\nrecordings are kept in {}",
                x.output.as_deref().unwrap_or("system"), outs.join(", "), x.input.as_deref().unwrap_or("system"), ins.join(", "), x.block.map_or("system".into(), |b| b.to_string()), if x.rate == 0 { "the sound card's own".into() } else { x.rate.to_string() }, x.cores(), crate::cores::all(), x.live_cores(), x.memory_gb(), crate::cores::memory(), crate::cores::memory_used(), match x.cache { crate::settings::When::Never => "never, only of frozen ones", crate::settings::When::Large => "for large songs", crate::settings::When::Always => "always" }, if x.cache_plugins { ", also with plugins" } else { "" }, s.kept.size() as f64 / 1e9, x.kept_gb(), s.kept.folder().display(), all(&x.folders),
                kanade_plugins::fl::program().map_or("not on this computer".into(), |p| format!("in {}, its instruments {}, its recordings {}", p.display(), if x.fl_instruments { "offered" } else { "left out" }, if x.fl_samples { "shown" } else { "left out" })), all(&x.plugin_folders), THEMES[x.theme.min(THEMES.len() - 1)], THEMES.join(", "), x.follow, !x.no_installs, all(&x.recent), s.recordings.display()).into())
        })
        .await
    }

    #[tool(description = "Bring something into view in Kanade's window, to show the user what you mean")]
    async fn show(&self, Parameters(a): Parameters<Show>, call: Call) -> Out {
        self.run(call, move |s, _| {
            // What is only on trial can be shown too.
            let p = s.as_heard(a.song)?;
            let v = View {
                song: a.song,
                panel: a.panel,
                track: a.track.map(|x| track(&p, &x)).transpose()?,
                pattern: a.pattern.map(|x| pattern(&p, &x)).transpose()?,
                effect: a.effect.map(|e| crate::ready::patch_of(&p, e).map(|_| e)).transpose()?,
                comment: a.comment.map(|c| p.comment(c).map(|c| c.id)).transpose()?,
                hear: a.hear.map(|n| s.ready_named(&n, false).or_else(|e| s.ready_named(&n, true).map_err(|_| e))).transpose()?,
            };
            *crate::lock(&s.view) = Some(v);
            Ok("Shown, if the window is open".into())
        })
        .await
    }

    #[tool(description = "Comments on parts of the song, with their answers and the notes they are about", annotations(read_only_hint = true))]
    async fn comments_read(&self, Parameters(a): Parameters<CommentsRead>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let p = s.song(a.song)?.project();
            // Read here, they are no news for `wait_for_user`.
            let _ = s.new_comments(by, a.song, &p);
            let list: Vec<&Comment> = p.comments.iter().filter(|c| a.all || !c.done).collect();
            if list.is_empty() {
                return Ok(format!("No comments{}", if p.comments.is_empty() { "" } else { " are open. `all` shows those that are done" }).into());
            }
            let flats = p.key.is_some_and(|k| k.flats());
            let song = midi::song_notes(&p);
            let mut t = String::new();
            for c in list {
                t += &text::comment(&p, c);
                let x = &c.spot;
                let within = |n: &Note| n.end() > x.from + 1e-6 && n.start < x.to - 1e-6 && x.keys.is_none_or(|(a, b)| (a..=b).contains(&n.pitch));
                let mut parts: Vec<(String, Vec<Note>)> = vec![];
                match x.pattern.and_then(|q| p.pattern(q).ok()) {
                    Some(q) => parts.push((q.name.clone(), q.notes.iter().copied().filter(within).collect())),
                    None => for t in x.tracks.iter().filter_map(|t| p.track(*t).ok()) {
                        parts.push((t.name.clone(), song.iter().filter(|n| n.0 == t.id && within(&n.1)).map(|n| n.1).collect()));
                        let clips: Vec<String> = p.clips.iter().filter(|c| c.track == t.id && c.end() > x.from && c.start < x.to).map(|c| format!("[{}]", c.id)).collect();
                        if !clips.is_empty() { parts.push((format!("clips on {} there: {}", t.name, clips.join(" ")), vec![])) }
                    }
                }
                for (name, notes) in parts {
                    if notes.is_empty() {
                        if name.starts_with("clips on") { let _ = writeln!(t, "      {name}"); }
                        continue;
                    }
                    let more = notes.len().saturating_sub(40);
                    let _ = writeln!(t, "      notes of {name} there (note, beat, length): {}{}", notes.iter().take(40).map(|n| format!("{} {} {}", theory::note_name(n.pitch, flats), num(n.start), num(n.length))).collect::<Vec<_>>().join(", "), if more > 0 { format!(" and {more} more") } else { String::new() });
                }
            }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Answer a comment, or leave a new one on a part of the song for the user to see")]
    async fn comment_write(&self, Parameters(a): Parameters<CommentWrite>, call: Call) -> Out {
        self.run(call, move |s, by| {
            finite(&[a.from, a.to])?;
            let t = s.edit(a.song, by, if a.remove { "Remove a comment" } else { "Comment" }, |p| {
                if a.remove {
                    let id = p.comment(a.comment.ok_or_else(|| Error("Give `comment`".into()))?)?.id;
                    p.comments.retain(|c| c.id != id);
                    return Ok("Removed".to_owned());
                }
                let text = a.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
                let id = match a.comment {
                    Some(c) => c,
                    None => {
                        let pattern = a.pattern.as_ref().map(|w| pattern(p, w)).transpose()?;
                        let tracks = a.tracks.iter().map(|w| track(p, w)).collect::<Result<Vec<_>>>()?;
                        let end = match pattern { Some(q) => p.pattern(q)?.length, None => p.end() };
                        let keys = a.keys.as_ref().map(|[x, y]| -> Result<(u8, u8)> { let (x, y) = (theory::parse_note(x)?, theory::parse_note(y)?); Ok((x.min(y), x.max(y))) }).transpose()?;
                        let from = a.from.unwrap_or(0.0).max(0.0);
                        if text.is_none() { return fail("Give `text`") }
                        p.add_comment(Spot { tracks, pattern, from, to: a.to.unwrap_or(end.max(from + 1.0)), keys })?
                    }
                };
                p.comment(id)?;
                if let Some(t) = text { p.answer(id, by, t)? }
                if let Some(d) = a.done { p.comment_mut(id)?.done = d }
                Ok(text::comment(p, p.comment(id)?))
            })?;
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Check how a song or a part of it sounds, without playing it aloud: loudness, tone balance, width, level of every track, and a picture (time to the right, pitch upwards from 30 Hz to 16 kHz with lines at 100 Hz, 1 kHz and 10 kHz, level below)", annotations(read_only_hint = true))]
    async fn listen(&self, Parameters(a): Parameters<Listen>, call: Call) -> Out {
        self.run(call, move |s, _| {
            finite(&[a.from, a.to])?;
            let p = s.song(a.song)?.project();
            let range = part(&p, a.from, a.to)?;
            let solo = a.solo.iter().map(|w| track(&p, w)).collect::<Result<Vec<_>>>()?;
            let on = a.scene.as_ref().map(|w| scene(&p, w)).transpose()?;
            let ids: Vec<Id> = p.tracks.iter().map(|t| t.id).filter(|i| *i != MASTER).collect();
            let r = s.render(a.song, &Request { range, tail: if range.is_some() { 0.5 } else { 6.0 }, stems: ids, ..Default::default() }, |p| {
                if let Some(x) = on { let _ = p.apply_scene(x); }
                p.tracks.iter_mut().filter(|t| solo.contains(&t.id)).for_each(|t| t.solo = true)
            })?;
            let mut t = format!("{} s heard\n{}\nTracks, loudness in LUFS / peak in dB:", num(r.sound[0].len() as f64 / r.rate as f64), describe(&r.sound, r.rate)?);
            let levels = s.cores.share(&r.stems, |x| sound::loudness(&x.1, r.rate));
            for ((id, _), l) in r.stems.iter().zip(levels) {
                let l = l?;
                let _ = write!(t, "\n  {}: {}", p.track(*id)?.name, if l.true_peak <= -90.0 { "silent".into() } else { format!("{:.1} / {:.1}", l.integrated, l.true_peak) });
            }
            if !r.problems.is_empty() {
                let _ = write!(t, "\nPROBLEMS: {}", r.problems.join("; "));
            }
            let pictures = if a.no_picture { vec![] } else { vec![kanade_export::listen::picture(&r.sound, r.rate, 1000, 420)?] };
            Ok(Reply { text: t, pictures })
        })
        .await
    }

    #[tool(description = "How loud and how near the tracks are beside each other, measured while each plays; and to set that in one step: say how loud (dB compared with the leading track) and how far away each should be. Faders, moving levels and echo follow. Much quicker than guessing faders")]
    async fn balance(&self, Parameters(a): Parameters<Balance>, call: Call) -> Out {
        self.run(call, move |s, by| {
            finite(&[a.from, a.to])?;
            let p = s.song(a.song)?.project();
            let range = part(&p, a.from, a.to)?;
            let against = a.against.as_ref().map(|w| track(&p, w)).transpose()?;
            let name = |id: Id| p.track(id).map_or(String::new(), |t| t.name.clone());
            if a.sections {
                if !a.tracks.is_empty() || range.is_some() { return fail("`sections` only measures, over the whole song") }
                return Ok(crate::mix::by_section(&p, against, |r| s.places(a.song, Some(r)))?.into());
            }
            if a.tracks.is_empty() {
                let l = s.places(a.song, range)?;
                let lead = match against { Some(x) => x, None => crate::mix::leader(&l, &[]).ok_or_else(|| Error("Everything is silent here".into()))? };
                let Some(zero) = l.iter().find(|x| x.track == lead).and_then(|x| x.loudness) else { return fail(format!("{} is silent here", name(lead))) };
                let mut t = format!("Compared with {} at {zero:.1} LUFS; far from 0 (front) to 1:", name(lead));
                for x in &l { let _ = write!(t, "\n  {}: {}, far {:.2}", x.name, x.loudness.map_or("silent".into(), |l| format!("{:+.1} dB", l - zero)), x.far); }
                return Ok(t.into());
            }
            let wishes = a.tracks.iter().map(|x| Ok(crate::mix::Wish { track: track(&p, &x.track)?, level: x.level, far: x.far })).collect::<Result<Vec<_>>>()?;
            let (lead, moved) = s.balance(a.song, range, against, &wishes, &by)?;
            let mut t = if wishes.iter().any(|w| w.level.is_some()) { format!("Measured by {}:", name(lead)) } else { "Set:".to_owned() };
            for m in &moved {
                let mut what = vec![];
                if m.by.abs() >= 0.05 { what.push(format!("fader {:+.1} dB", m.by)) }
                if let Some(f) = m.far { what.push(format!("far {f:.2}")) }
                if let Some(r) = &m.remark { what.push(r.clone()) }
                let _ = write!(t, "\n  {}: {}", name(m.track), if what.is_empty() { "was right already".into() } else { what.join(", ") });
            }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "One table of how the song moves from section to section: loudness, tone, width and how many tracks play in each, with what sounds too much alike. Shows whether a climax really is one", annotations(read_only_hint = true))]
    async fn sections_listen(&self, Parameters(a): Parameters<Sections>, call: Call) -> Out {
        self.run(call, move |s, _| Ok(crate::mix::table(&s.scenery(a.song)?).into())).await
    }

    #[tool(description = "Which track hides which: how much of each disappears under the others, in which region and at which beats. Use it when a mix is crowded or a melody is hard to follow", annotations(read_only_hint = true))]
    async fn covered(&self, Parameters(a): Parameters<Covering>, call: Call) -> Out {
        self.run(call, move |s, _| {
            finite(&[a.from, a.to])?;
            let range = part(&s.song(a.song)?.project(), a.from, a.to)?;
            Ok(crate::cover::words(&s.covered(a.song, range)?).into())
        })
        .await
    }

    #[tool(description = "Play single notes of an instrument, unheard, and say what a listener would notice: in tune and even or not, a plain tone or full of air, vibrato and wobble, how it begins and ends, dark or bright. Do this with every new sound, above all your own patches. `react` shows whether it answers to soft and hard playing. Can also correct recordings that are out of tune, uneven or late, or describe a sound file")]
    async fn sound_try(&self, Parameters(a): Parameters<SoundTry>, call: Call) -> Out {
        self.run(call, move |s, by| {
            finite(&[a.seconds, a.from, a.to])?;
            if let Some(f) = &a.path {
                if a.track.is_some() { return fail("Give `track` or `path`, not both") }
                let Some(x) = crate::timbre::of_file(f, a.from, a.to)? else { return Ok("Silent".into()) };
                let more = if a.inside { let (y, rate) = crate::inside::read(f, a.from, a.to)?; crate::inside::look(&y, rate, None, x.note).map_or(String::new(), |i| format!("\n{}", i.rows())) } else { String::new() };
                let note = x.note.map_or("No clear pitch".into(), |n| { let k = n.round().clamp(0.0, 127.0); format!("Sounds like {}{}", theory::note_name(k as u8, false), crate::timbre::off(k, n).map_or(String::new(), |t| format!(", {t}"))) });
                return Ok(format!("{note}{}{more}", x.traits().iter().map(|t| format!("\n- {}", crate::timbre::said(t))).collect::<String>()).into());
            }
            let (Some(song), Some(which)) = (a.song, &a.track) else { return fail("Give `song` and `track`, or `path`") };
            let id = track(&s.song(song)?.project(), which)?;
            let mut t = String::new();
            let m = crate::timbre::Mend { tune: a.tune, even: a.even, prompt: a.prompt };
            if m != Default::default() { t = format!("Corrected: {}\n", s.mend(song, id, m, &by)?.join("; ")) }
            let keys = a.notes.iter().map(|n| theory::parse_note(n)).collect::<Result<Vec<_>>>()?;
            if a.react { return Ok((t + s.reaction(song, id, &keys)?.words().trim_end()).into()) }
            let trial = crate::timbre::Trial { keys, seconds: a.seconds.unwrap_or(2.0), velocity: a.strength.unwrap_or(90), effects: a.effects };
            if let Some(f) = &a.beside {
                let b = s.beside_recording(song, id, f, (a.from, a.to), &trial)?;
                t += &b.words();
                if a.inside { let _ = write!(t, "\n\nThe track:\n{}\n\nThe recording:\n{}", b.mine.rows(), b.real.rows()); }
                let pictures = b.sounds.iter().map(|(x, rate)| kanade_export::listen::picture(&[x.clone(), x.clone()], *rate, 700, 260)).collect::<Result<_>>()?;
                return Ok(Reply { text: t, pictures });
            }
            if a.inside {
                let (rate, l) = s.try_raw(song, id, &trial)?;
                for (k, x) in &l { if let Some(i) = crate::inside::look(x, rate, Some(trial.seconds as f32), Some(*k)) { let _ = writeln!(t, "{}:\n{}\n", theory::note_name(*k as u8, false), i.rows()); } }
            }
            let l = s.try_sound(song, id, &trial)?;
            t += &crate::timbre::words(&l);
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Measure a song beside another piece that the user likes the sound of: loudness, quiet to loud, punch, width and tone balance, with where they differ, and a picture of each (the song first). Only for balance and level: never copy its notes", annotations(read_only_hint = true))]
    async fn compare(&self, Parameters(a): Parameters<Compare>, call: Call) -> Out {
        self.run(call, move |s, _| {
            finite(&[a.from, a.to, a.path_from, a.path_to])?;
            let p = s.song(a.song)?.project();
            let range = part(&p, a.from, a.to)?;
            let solo = a.solo.iter().map(|w| track(&p, w)).collect::<Result<Vec<_>>>()?;
            let on = a.scene.as_ref().map(|w| scene(&p, w)).transpose()?;
            let there = (a.path_from.is_some() || a.path_to.is_some()).then(|| (a.path_from.unwrap_or(0.0), a.path_to.unwrap_or(f64::MAX)));
            let b = s.beside(a.song, range, |p| {
                if let Some(x) = on { let _ = p.apply_scene(x); }
                p.tracks.iter_mut().filter(|t| solo.contains(&t.id)).for_each(|t| t.solo = true)
            }, &a.path, there)?;
            let mut text = crate::beside::words(&b.mine, &b.theirs);
            if !b.problems.is_empty() { let _ = write!(text, "\nPROBLEMS: {}", b.problems.join("; ")); }
            let pictures = if a.no_picture { vec![] } else { b.sounds.iter().map(|(x, rate)| kanade_export::listen::picture(x, *rate, 1000, 300)).collect::<Result<_>>()? };
            Ok(Reply { text, pictures })
        })
        .await
    }

    #[tool(description = "Look a song over for faults, without playing it aloud: too loud, silent or hidden tracks, notes that rub, wrong key, layers that do not work alone or in pairs, loops that click. Or look at sound files: do they loop, are they equally long", annotations(read_only_hint = true))]
    async fn check(&self, Parameters(a): Parameters<Check>, call: Call) -> Out {
        self.run(call, move |s, _| {
            if !a.files.is_empty() { return Ok(crate::check::words(None, &crate::check::files(s, &a.files, a.looped.unwrap_or(false))?).into()) }
            finite(&[a.from, a.to])?;
            let Some(song) = a.song else { return fail("Give `song`, or `files`") };
            let p = s.song(song)?.project();
            let list = crate::check::check(s, song, &crate::check::Wish { range: part(&p, a.from, a.to)?, looped: a.looped }, |_| true)?;
            Ok(crate::check::words(Some(&p), &list).into())
        })
        .await
    }

    #[tool(description = "Work that is going on or lately ended. Any tool can be started with `background`: true; then it answers at once with a job number. Give `job` for its result or progress, `wait` to wait for it, `stop` to end it", annotations(read_only_hint = true))]
    async fn jobs(&self, Parameters(a): Parameters<Jobs>, mut call: Call) -> Out {
        call.background = false;
        self.run(call, move |s, _| {
            let Some(id) = a.job else {
                let me = crate::jobs::here().map(|j| j.id);
                let t: String = s.jobs.list().iter().filter(|j| Some(j.id) != me).map(|j| format!("{}\n", job_line(s, j))).collect();
                return Ok(if t.is_empty() { "Nothing is going on".into() } else { t.into() });
            };
            let j = s.jobs.get(id)?;
            if a.stop { j.stop() }
            let most = Duration::from_secs_f64(a.wait.unwrap_or(if a.stop { 5.0 } else { 0.0 }).clamp(0.0, 45.0));
            match j.wait(most) {
                Some(Ok(r)) => Ok(Reply { text: format!("{}\n{}", job_line(s, &j), r.text), pictures: r.pictures }),
                Some(Err(e)) if a.stop => Ok(format!("{}: {e}", job_line(s, &j)).into()),
                Some(Err(e)) => Err(e),
                None => Ok(job_line(s, &j).into()),
            }
        })
        .await
    }

    #[tool(description = "Write a song to a sound file, optionally at a chosen loudness, as a seamless loop, with every layer or track as a file of its own and a description for programs. Choices can be kept with the song as a recipe")]
    async fn export(&self, Parameters(a): Parameters<Export>, call: Call) -> Out {
        self.run(call, move |s, by| export(s, by, &a, |_| true).map(Into::into)).await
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

    #[tool(description = "Bring a MIDI file into a song, with a track and a pattern for each part")]
    async fn midi_import(&self, Parameters(a): Parameters<Midi>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let song = midi::read(&std::fs::read(&a.path).map_err(|e| Error(format!("{} cannot be read: {e}", a.path.display())))?)?;
            let sounds = a.soundfont.as_ref().map(|f| font_sounds(std::fs::File::open(f)?)).transpose()?;
            let n = s.edit(a.song, by, "Import MIDI", |p| {
                let tracks = midi::import(p, song, |part| match (&a.soundfont, &sounds) {
                    (Some(path), Some(list)) => {
                        let bank = if part.midi_channel == 9 { 128 } else { 0 };
                        let program = if list.iter().any(|x| x.0 == bank as i32 && x.1 == part.program as i32) { part.program } else { 0 };
                        Instrument::SoundFont { path: path.clone(), bank, program }
                    }
                    _ => Instrument::Synth(Synth::default()),
                })?;
                Ok(tracks.len())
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

    #[tool(description = "Find sounds: the ready-made instruments and effects that come with Kanade (without `path`), recordings and SoundFonts in a folder, or the sounds of a SoundFont", annotations(read_only_hint = true))]
    async fn sounds_find(&self, Parameters(a): Parameters<SoundsFind>, call: Call) -> Out {
        self.run(call, move |s, _| {
            let (search, most) = (a.search.unwrap_or_default(), a.limit.unwrap_or(80));
            let words: Vec<String> = search.to_lowercase().split_whitespace().map(str::to_owned).collect();
            let Some(path) = a.path else {
                let all = s.ready();
                let hits: Vec<_> = all.iter().filter(|r| r.fits(&words)).collect();
                let mut t = format!("{} ready-made sounds. Use instruments with track_add {{kind: \"ready\", ready: name}}, effects with effect_add {{effect: name}}.", hits.len());
                let mut group = ("", "");
                for r in hits.iter().take(most) {
                    if group != (&*r.group, &*r.family) { group = (&r.group, &r.family); let _ = write!(t, "\n\n{}{}{}{}", group.0.to_uppercase(), if group.1.is_empty() { "" } else { ": " }, group.1, if r.effect { " (effects)" } else { "" }); }
                    let _ = write!(t, "\n{}{}: {}{}", r.patch.name, if crate::sources::missing(&r.patch).is_empty() { "" } else { " (NOT HERE, see the tool instruments)" }, r.patch.about, if r.patch.tags.is_empty() { String::new() } else { format!(" [{}]", r.patch.tags.join(", ")) });
                }
                let folders = s.sound_folders();
                if !folders.is_empty() { let _ = write!(t, "\n\nRecordings lie in these folders. Give one as `path` to search it:"); }
                for f in folders { let _ = write!(t, "\n{}{}", f.display(), if s.fl_recordings() == Some(&f) { " (comes with FL Studio, whose terms apply)" } else { "" }); }
                return Ok(t.into());
            };
            if path.is_file() {
                let list = font_sounds(std::fs::File::open(&path)?)?;
                let hits: Vec<String> = list.iter().filter(|x| words.iter().all(|w| x.2.to_lowercase().contains(w))).map(|x| format!("{}:{} {}", x.0, x.1, x.2)).collect();
                return Ok(format!("{} sounds (bank:program name): {}", hits.len(), hits.into_iter().take(most).collect::<Vec<_>>().join(", ")).into());
            }
            let hits = mapping::find(&path, &search, most)?;
            let mut t = format!("{} files{}\n", hits.len(), if hits.len() == most { ", maybe more" } else { "" });
            for f in hits {
                let _ = writeln!(t, "{}", f.strip_prefix(&path).unwrap_or(&f).display());
            }
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Look at how a sound or effect is made: its nodes, what is connected with what, and what each node gives while a note is held. Shows where a sound gets lost, too loud or never used", annotations(read_only_hint = true))]
    async fn patch_look(&self, Parameters(a): Parameters<PatchLook>, call: Call) -> Out {
        self.run(call, move |s, _| {
            finite(&[a.seconds])?;
            let ready;
            let (x, effect) = match (&a.ready, a.song) {
                (Some(n), _) => { ready = s.ready_named(n, false).or_else(|e| s.ready_named(n, true).map_err(|_| e))?; (ready.patch.clone(), ready.effect) }
                (None, Some(song)) => { let p = s.song(song)?.project(); let (x, e) = crate::ready::patch_of(&p, nodes_of(&p, a.track.as_ref(), a.effect)?)?; (x.clone(), e) }
                _ => return fail("Give `song` with `track` or `effect`, or `ready`"),
            };
            let key = a.note.as_deref().map(theory::parse_note).transpose()?.unwrap_or(60);
            Ok(crate::ready::describe(&x, effect, key, a.seconds.unwrap_or(1.5) as f32)?.into())
        })
        .await
    }

    #[tool(description = "Build or change a sound or effect node by node, while it plays: add nodes, set values, connect and cut wires. All steps together are one undoable step, and nothing is changed when one fails. For a new sound, first track_add with kind ready or patch, or `begin`")]
    async fn patch_change(&self, Parameters(a): Parameters<PatchChange>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let p = s.song(a.song)?.project();
            let owner = nodes_of(&p, a.track.as_ref(), a.effect)?;
            let others = a.steps.iter().map(|x| x.other(s, &p)).collect::<Result<Vec<_>>>()?;
            let done = s.edit(a.song, by, "Change nodes", |p| {
                if let Some(b) = a.begin {
                    if a.effect.is_some() { return fail("`begin` is for the sound of a track") }
                    let name = p.track(owner)?.name.clone();
                    let i = p.sound_mut(owner)?;
                    *i = Instrument::Patch(match (b, &*i) {
                        (Begin::Empty, _) => kanade_core::Patch { name, ..Default::default() },
                        (Begin::Synth, Instrument::Synth(x)) => x.nodes(&name),
                        (Begin::Synth, _) => return fail(format!("{name} is not played by the built-in synth")),
                    });
                }
                let (x, effect) = crate::ready::patch_mut(p, owner)?;
                let mut said = vec![];
                for (i, (step, other)) in a.steps.into_iter().zip(others).enumerate() { if let Some(t) = step.run(x, other, effect).map_err(|e| Error(format!("Step {}: {e}", i + 1)))? { said.push(t) } }
                x.program(effect)?;
                Ok(said)
            })?;
            let p = s.song(a.song)?.project();
            let (x, effect) = crate::ready::patch_of(&p, owner)?;
            let mut t = if done.is_empty() { String::new() } else { format!("{}\n", done.join("\n")) };
            t += &crate::ready::describe(x, effect, 60, 1.5)?;
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Keep a sound or effect made of nodes for all songs, under a name that sounds_find and track_add know. Or remove one that was kept")]
    async fn sound_keep(&self, Parameters(a): Parameters<SoundKeep>, call: Call) -> Out {
        self.run(call, move |s, _| {
            if a.remove {
                let Some(n) = a.name else { return fail("Give the `name` of the sound to remove") };
                s.drop_sound(&n)?;
                return Ok("Removed. Songs that use it keep it".into());
            }
            let Some(song) = a.song else { return fail("Give `song`, with `track` or `effect`") };
            let p = s.song(song)?.project();
            let (x, effect) = crate::ready::patch_of(&p, nodes_of(&p, a.track.as_ref(), a.effect)?)?;
            let mut x = x.clone();
            if let Some(n) = a.name { x.name = n }
            if let Some(n) = a.about { x.about = n }
            if let Some(n) = a.tags { x.tags = n }
            let f = s.keep_ready(&x, effect)?;
            Ok(format!("Kept {} in {}", x.name, f.display()).into())
        })
        .await
    }

    #[tool(description = "Extensions: small WebAssembly programs that bring sound maths, as a node for patches, or a panel, such as one that finds and downloads free sounds. Without anything, lists them. Open and use a panel with `panel`, `fields` and `press`; `allow` says what it may do outside of itself. `install` a .wasm or .wat file, or `text` in the WebAssembly text format; docs/extensions.md tells how panels are written. For sound a program exports memory, about() -> address of JSON text ending in 0 {name, about, inputs: [{name, about, value, low, high}], stereo}, inputs() -> address of 8 rows of 32 f32, outputs() -> address of 1 row (2 when stereo), run(voice, samples), and if it likes setup(rate f32, voices) and start(voice). The sound part can reach nothing but these numbers")]
    async fn extensions(&self, Parameters(a): Parameters<Extensions>, call: Call) -> Out {
        self.run(call, move |s, by| {
            let mut t = String::new();
            use crate::desks::Told;
            let changes = a.remove.is_some() || a.install.is_some() || a.text.is_some();
            if changes && *by != Author::User && s.settings.get().no_installs { return fail("The user has turned off that assistants install things, under Settings. Ask them") }
            if let Some(n) = &a.panel {
                let e = kanade_core::extension::find(n).ok_or_else(|| Error(format!("There is no extension \"{n}\"")))?;
                if let Some(l) = &a.allow {
                    let all = e.about.wants.list();
                    let mut may = kanade_core::extension::Wants::default();
                    if l.iter().any(|x| x == "all") { may = e.about.wants.clone() } else {
                        for x in l { if all.iter().any(|w| w.0 == *x) { may.set(x, true) } else { return fail(format!("{n} does not want \"{x}\". It wants: {}", all.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(", "))) } }
                    }
                    s.allow(n, may, by)?;
                }
                let d = s.desk(n)?;
                if d.revision.load(std::sync::atomic::Ordering::Relaxed) == 1 { s.tell_desk(n, Told::Open, a.song)? }
                for (k, v) in a.settings { s.fill(n, &k, v, true)?; s.tell_desk(n, Told::Set(&k), a.song)? }
                // A choice can bring new fields, so those that are not there yet get another try.
                let mut left: Vec<(String, Value)> = a.fields.into_iter().collect();
                while !left.is_empty() {
                    let (before, mut wrong) = (left.len(), None);
                    let mut later = vec![];
                    for (k, v) in left {
                        match s.fill(n, &k, v.clone(), false) {
                            Ok(true) => s.tell_desk(n, Told::Press(&k), a.song)?,
                            Ok(false) => {}
                            Err(e) => { wrong = Some(e); later.push((k, v)) }
                        }
                    }
                    if later.len() == before && let Some(e) = wrong { return Err(e) }
                    left = later;
                }
                if let Some(id) = &a.press {
                    let mut there = false;
                    { let f = crate::lock(&d.face); for l in [&f.panel, &f.settings] { crate::desks::Item::each(l, &mut |i| there |= matches!(i, crate::desks::Item::Button { id: x, off: false, .. } | crate::desks::Item::Field { id: x, .. } if x == id)) } }
                    if !there { return fail(format!("There is no button \"{id}\" in the panel now")) }
                    s.tell_desk(n, Told::Press(id), a.song)?;
                }
                let f = crate::lock(&d.face).clone();
                let k = s.kept_of(&e);
                let _ = writeln!(t, "{}: {}", e.about.title(), e.about.about);
                for (key, what) in e.about.wants.list() { let _ = writeln!(t, "{} {key}: {what}", if k.may.list().iter().any(|m| m.0 == key) { "allowed" } else { "NOT ALLOWED" }); }
                if let Some(w) = &f.wrong { let _ = writeln!(t, "IT STOPPED: {w}"); }
                if !f.settings.is_empty() { let _ = write!(t, "\nSettings:\n{}", crate::desks::words(&f.settings, &s.shown_settings(&d, &k))); }
                let _ = write!(t, "\nPanel:\n{}", crate::desks::words(&f.panel, &f.fields));
                if let Some(h) = &f.hear { let _ = writeln!(t, "\nLets the user hear {}", h.display()); }
                for x in crate::lock(&s.desks.arrivals).iter() { let _ = writeln!(t, "\n{} lies in {}. It is a program, so only the user can start it, in Kanade under Settings > Extensions", x.title, x.file.display()); }
                return Ok(t.trim_end().to_owned().into());
            }
            if let Some(n) = &a.remove { s.uninstall(n)?; t = format!("Removed {n}\n") }
            for code in a.install.iter().map(|f| std::fs::read(f).map_err(|e| Error(format!("{}: {e}", f.display())))).chain(a.text.iter().map(|t| Ok(t.clone().into_bytes()))) { let e = s.install(&code?)?; let _ = writeln!(t, "Installed {}", e.about.name); }
            for e in kanade_core::extension::all() {
                let x = &e.about;
                let from = if crate::ready::comes_with_kanade(&e) { "comes with Kanade" } else if e.file.is_some() { "installed" } else { "came with a song" };
                let _ = writeln!(t, "{} ({from}{}{}{}): {}", x.name, if x.stereo { ", stereo" } else { "" }, if x.author.is_empty() { String::new() } else { format!(", by {}", x.author) }, if x.licence.is_empty() { String::new() } else { format!(", {}", x.licence) }, x.about);
                if x.desk() { let l = s.kept_of(&e).may.list(); let _ = writeln!(t, "  has {}. It wants: {}", if x.panel { "a panel" } else { "settings" }, x.wants.list().iter().map(|w| format!("{} ({})", w.0, if l.contains(w) { "allowed" } else { "not allowed" })).collect::<Vec<_>>().join(", ")); }
                for i in &x.inputs { let _ = writeln!(t, "  {} {} to {}, {} unless given. {}", i.name, i.low, i.high, i.value, i.about); }
            }
            for b in &s.broken { let _ = writeln!(t, "NOT USABLE {b}"); }
            let _ = write!(t, "They lie in {}", s.extensions.display());
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Real instruments, recorded note by note, such as violins, flutes, horns, harp and piano. None comes with Kanade: they are made from free collections of recordings (CC0), which the user can have fetched. Without anything, lists the collections, what each has and whether it is here. `fetch` asks the user in the window; look again later whether it has arrived")]
    async fn instruments(&self, Parameters(a): Parameters<Instruments>, call: Call) -> Out {
        self.run(call, move |s, by| {
            use crate::sources;
            if let Some(n) = &a.remove { let x = s.drop_source(n)?; return Ok(format!("The instruments of {} are gone from this computer", x.title).into()) }
            if let Some(n) = &a.look {
                let r = sources::all().iter().flat_map(|x| &x.instruments).find(|i| i.name.eq_ignore_ascii_case(n) || i.title.eq_ignore_ascii_case(n)).ok_or_else(|| Error(format!("There is no instrument \"{n}\"")))?;
                if r.names.is_empty() { return Ok(format!("{} is played like any instrument, from low to high", r.title).into()) }
                return Ok(format!("{}: {}", r.title, r.names.iter().map(|(k, x)| format!("{} ({k}) {x}", theory::note_name(*k, false))).collect::<Vec<_>>().join(", ")).into());
            }
            match (&a.fetch, &a.file) {
                (Some(n), Some(f)) => return Ok(format!("Here now: {}", s.fetch_source(n, Some(f), by)?.join(", ")).into()),
                (Some(n), None) => { let x = s.ask_for(n)?; return Ok(format!("Kanade's window now asks the user whether {} ({}) may be fetched. Tell them. If no window is open, they can start Kanade and look under Settings > Sound sources", x.title, x.large()).into()) }
                (None, Some(_)) => return fail("Say with `fetch` which collection that file is"),
                _ => {}
            }
            let mut t = String::new();
            for x in sources::all() {
                let state = if x.complete() { "here".into() } else if x.here() > 0 { format!("{} of {} instruments are here", x.here(), x.instruments.len()) } else { "NOT HERE".into() };
                let _ = writeln!(t, "{} ({state}): {}. {}. By {}, {}, {}. A download of {}, of which only the finished instruments are kept\n  {}", x.name, x.title, x.about, x.maker, x.licence, x.link, x.large(), x.instruments.iter().map(|i| i.title.as_str()).collect::<Vec<_>>().join("; "));
            }
            if s.is_fetching() { t += "Some are on their way right now\n" }
            let _ = write!(t, "They lie in {}", s.instruments.display());
            Ok(t.into())
        })
        .await
    }

    #[tool(description = "Neural networks as optional tools, such as one that hears the notes in a recording or a hummed tune and writes them into the song. Without anything, lists those Kanade knows and those installed. `install` one by name and `run` it on a sound file or a song; everything stays on this computer. Any other ONNX model can be added too: give `files` with their addresses, `licence`, `about` and a `script`. Its script calls kanade.sound(rate) for a buffer of 32-bit numbers and their count (or kanade.sound(rate, true) for left, right, count), kanade.run({ {shape = {1, n}, data = buffer} }) for a list of the same kind (`whole = true` for integers, a file name second if there are several), kanade.read(file) for a text beside it, kanade.give(name, rate, left, right) for sound it made, and returns a table: `notes`, a list of {start = , length = (seconds), pitch = , strength = (0 to 1)}, which can be written into a song, the rest is shown. Installing without a script first tells what goes in and out")]
    async fn models(&self, Parameters(a): Parameters<Models>, call: Call) -> Out {
        self.run(call, move |s, by| {
            use crate::models::{File, Model};
            finite(&[a.from, a.to, a.at, a.grid])?;
            let mut t = String::new();
            if let Some(n) = &a.remove { s.remove_model(n)?; let _ = writeln!(t, "Removed {n}"); }
            if let Some(n) = &a.install {
                let m = if a.files.is_empty() { s.model(n)? } else {
                    let need = |x: &Option<String>, what: &str| x.clone().filter(|x| !x.trim().is_empty()).ok_or_else(|| Error(format!("Give `{what}` for a model that Kanade does not know")));
                    Model { name: n.clone(), about: need(&a.about, "about")?, author: a.author.clone().unwrap_or_default(), licence: need(&a.licence, "licence")?, home: a.home.clone().unwrap_or_default(),
                        files: a.files.iter().map(|f| File { name: f.name.clone(), url: f.url.clone(), sum: f.sum.clone(), size: 0 }).collect(), script: a.script.clone().unwrap_or_default(), installed: false, known: false }
                };
                let (m, inside) = s.install_model(m, by)?;
                let _ = writeln!(t, "Installed {} ({:.1} MB, {}).\n{inside}", m.name, m.files.iter().map(|f| f.size).sum::<u64>() as f64 / 1e6, m.licence);
                if m.script.trim().is_empty() { t += "It has no script yet. Give one with `run` and `script`\n" }
            }
            let Some(n) = &a.run else {
                if a.install.is_none() && a.remove.is_none() || t.is_empty() {
                    for m in s.models() {
                        let _ = writeln!(t, "{} ({}{:.1} MB, by {}, {}): {}{}", m.name, if m.installed { "installed, " } else { "not installed, " }, m.files.iter().map(|f| f.size).sum::<u64>() as f64 / 1e6, if m.author.is_empty() { "?" } else { &m.author }, m.licence, m.about, if m.home.is_empty() { String::new() } else { format!(". {}", m.home) });
                        for x in crate::script::Script::new(&m.name, &m.script, true).args { let _ = writeln!(t, "  {} = {}: {}", x.name, x.value, x.about); }
                    }
                }
                return Ok(t.into());
            };
            if a.install.is_none() && let Some(text) = &a.script { s.set_model_script(n, text)? }
            let (sound, rate, begin) = match (&a.path, a.song) {
                (Some(f), _) => {
                    let x = kanade_engine::Sample::read(f)?;
                    let at = |v: f64| ((v.max(0.0) * x.rate as f64) as usize).min(x.len());
                    let (i, j) = (at(a.from.unwrap_or(0.0)), a.to.map_or(x.len(), at));
                    if j <= i { return fail("That part is empty") }
                    ([x.left[i..j].to_vec(), x.right[i..j].to_vec()], x.rate, 0.0)
                }
                (None, Some(song)) => {
                    let p = s.song(song)?.project();
                    let range = part(&p, a.from, a.to)?;
                    let only = a.tracks.iter().map(|w| track(&p, w)).collect::<Result<Vec<_>>>()?;
                    let r = s.render(song, &Request { range, tail: 0.5, ..Default::default() }, |p| p.tracks.iter_mut().filter(|t| only.contains(&t.id)).for_each(|t| t.solo = true))?;
                    (r.sound, r.rate, range.map_or(0.0, |r| r.0))
                }
                _ => return fail("Give a sound file with `path`, or a `song`"),
            };
            let seconds = sound[0].len() as f64 / rate as f64;
            if seconds > 1200.0 { return fail("That is longer than 20 minutes. Give `from` and `to`") }
            let found = s.run_model(n, sound, rate, &a.args)?;
            let _ = writeln!(t, "{n} worked on {} s", num((seconds * 10.0).round() / 10.0));
            if !found.notes.is_empty() {
                if let (Some(w), Some(song)) = (&a.into, a.song) {
                    let at = a.at.unwrap_or(begin);
                    if at < 0.0 || a.grid.is_some_and(|g| g <= 0.0) { return fail("`at` must be 0 or more, and `grid` more than 0") }
                    let (id, count) = s.write_heard(song, by, track(&s.song(song)?.project(), w)?, &found.notes, n, at, a.grid)?;
                    let _ = writeln!(t, "Wrote {count} notes as pattern {id} at beat {}", num(at));
                } else {
                    let _ = writeln!(t, "{} notes (second, length, note, strength):", found.notes.len());
                    for h in found.notes.iter().take(400) {
                        let _ = write!(t, "{:.2} {:.2} {} {:.2}", h.start, h.length, kanade_core::theory::note_name(h.pitch.round() as u8, false), h.strength);
                        if h.from != 0.0 { let _ = write!(t, " slides from {:+.1}", h.from); }
                        if h.vibrato != 0.0 { let _ = write!(t, " vibrato {:.0}", h.vibrato); }
                        t.push('\n');
                    }
                    if found.notes.len() > 400 { let _ = writeln!(t, "... and {} more", found.notes.len() - 400); }
                }
            } else if a.into.is_some() { t += "It found no notes\n" }
            for (name, x, rate) in &found.sounds { let _ = writeln!(t, "Made {}", s.keep_made(n, name, x, *rate)?.display()); }
            if !found.rest.is_empty() {
                let mut x = serde_json::Value::Object(found.rest).to_string();
                if x.len() > 20_000 { let cut = (0..=20_000).rev().find(|i| x.is_char_boundary(*i)).unwrap_or(0); x.truncate(cut); x += "... (cut off)" }
                t += &x;
            }
            Ok(t.trim_end().to_owned().into())
        })
        .await
    }
}

/// The track or effect whose nodes are meant.
fn nodes_of(p: &Project, on: Option<&Which>, effect: Option<Id>) -> Result<Id> {
    match (on, effect) { (Some(w), None) => track(p, w), (None, Some(e)) => Ok(e), _ => fail("Give either `track` or `effect`") }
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
    live.wake(of);
    let problems = live.ready();
    live.plugins.get(of).ok_or_else(|| Error(format!("[{of}] is not a running plugin. {}", problems.join("; "))))
}

pub use handler::Front;

mod handler {
    use rmcp::handler::server::tool::ToolCallContext;
    use rmcp::model::{CallToolRequestParams, CallToolResponse, DiscoverResult, Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig};
    use rmcp::service::RequestContext;
    use rmcp::{ErrorData, RoleServer, ServerHandler, tool_handler};

    use super::{GUIDE, Server};

    fn info() -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(GUIDE).with_server_info(Implementation::new("kanade", env!("CARGO_PKG_VERSION")))
    }

    #[tool_handler]
    impl ServerHandler for Server {
        async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
            Ok(ListToolsResult::with_all_items(crate::listing::tools()))
        }
        async fn call_tool(&self, mut request: CallToolRequestParams, mut context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
            self.prepare(&mut request, &mut context);
            if let Err(e) = Self::no_strangers(&request.name, request.arguments.as_ref().unwrap_or(&Default::default())) { return Ok(super::answer(Err(e)).into()) }
            Self::tool_router().call(ToolCallContext::new(self, request, context)).await
        }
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
            Ok(ListToolsResult::with_all_items(crate::listing::tools()))
        }
    }
}
