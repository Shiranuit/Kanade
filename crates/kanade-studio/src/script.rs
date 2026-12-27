//! Small programs in Luau that work on songs with the same tools as assistants. They work on a copy, which takes the
//! place of the song at the end, as one step. They never run where sound is calculated.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kanade_core::{Author, Dice, Error, Project, Result, SongId, differences, fail, file, theory};
use mlua::{Lua, LuaOptions, MultiValue, StdLib, Table, Value as Lv, VmState};
use serde_json::{Map, Value};

use crate::jobs::{self, Reply};
use crate::models::{Block, Runner, resample};
use kanade_engine::render::Stereo;
use crate::tools::Server;
use crate::{Studio, drafts};

/// How long a script may calculate without using a tool.
const LONGEST: Duration = Duration::from_secs(20);
const MEMORY: usize = 256 << 20;
const MOST_TEXT: usize = 200_000;

/// Tools that read or write files, or change what is outside the song.
const FILES: [&str; 14] = ["models", "instruments", "song_open", "song_save", "export", "midi_import", "midi_export", "collection_change", "collection_export", "collection_place", "sound_keep", "extensions", "record", "settings"];
pub(crate) fn reaches_files(tool: &str) -> bool {
    FILES.contains(&tool)
}
/// Tools that mean the song itself and not the copy a script works on.
const ITSELF: [&str; 11] = ["song_save", "song_close", "version", "playback", "history", "record", "proposal", "show", "plugin_window", "jobs", "comment_write"];

const LIBRARY: [(&str, &str); 8] = [
    ("Repeat in the distance", include_str!("../scripts/repeat in the distance.luau")),
    ("Broken chords", include_str!("../scripts/broken chords.luau")),
    ("Even rhythm", include_str!("../scripts/even rhythm.luau")),
    ("Swell", include_str!("../scripts/swell.luau")),
    ("Plucked string", include_str!("../scripts/plucked string.luau")),
    ("Glass bell", include_str!("../scripts/glass bell.luau")),
    ("Moving filter", include_str!("../scripts/moving filter.luau")),
    ("Export in several keys", include_str!("../scripts/export in several keys.luau")),
];

/// A script and what its first lines say about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub name: String,
    pub about: String,
    pub args: Vec<Arg>,
    pub text: String,
    /// Comes with Kanade, so it cannot be changed, only copied.
    pub built_in: bool,
}

/// `-- @name = value  What it is for`
#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    pub name: String,
    pub value: Value,
    pub about: String,
}

impl Script {
    pub fn new(name: &str, text: &str, built_in: bool) -> Self {
        let (mut about, mut args) = (vec![], vec![]);
        for l in text.trim_start().lines().map_while(|l| l.trim().strip_prefix("--")) {
            let l = l.trim();
            let Some((n, rest)) = l.strip_prefix('@').and_then(|l| l.split_once('=')) else { about.push(l); continue };
            let (value, words) = rest.trim().split_once("  ").unwrap_or((rest.trim(), ""));
            // What is no number, truth value or text in quotes is text as it stands.
            let value = serde_json::from_str(value.trim()).unwrap_or_else(|_| value.trim().into());
            args.push(Arg { name: n.trim().into(), value, about: words.trim().into() });
        }
        Self { name: name.into(), about: about.join(" ").trim().into(), args, text: text.into(), built_in }
    }
}

/// What a script is given and allowed.
#[derive(Debug, Clone, Default)]
pub struct Given {
    pub args: Map<String, Value>,
    pub seed: u64,
    /// It may read and write files.
    pub files: bool,
    /// Bytes it may use. As usual when `None`.
    pub memory: Option<usize>,
}

impl Studio {
    fn script_file(&self, name: &str) -> Result<PathBuf> {
        let name = name.trim();
        if name.is_empty() || name.len() > 80 || !name.chars().all(|c| c.is_alphanumeric() || " -_".contains(c)) { return fail("Name a script with letters, digits, spaces, - and _") }
        Ok(self.scripts.join(format!("{name}.luau")))
    }
    /// The ones that come with Kanade, and the user's.
    pub fn scripts(&self) -> Vec<Script> {
        let mut own: Vec<Script> = std::fs::read_dir(&self.scripts).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("luau")))
            .filter_map(|p| Some(Script::new(&p.file_stem()?.to_string_lossy(), &std::fs::read_to_string(&p).ok()?, false))).collect();
        own.sort_by_key(|s| s.name.to_lowercase());
        own.extend(LIBRARY.iter().map(|(n, t)| Script::new(n, t, true)));
        own
    }
    pub fn script(&self, name: &str) -> Result<Script> {
        let all = self.scripts();
        all.iter().find(|s| s.name.eq_ignore_ascii_case(name.trim())).cloned().ok_or_else(|| Error(format!("There is no script \"{name}\". There are: {}", all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "))))
    }
    pub fn save_script(&self, name: &str, text: &str) -> Result<()> {
        let f = self.script_file(name)?;
        if LIBRARY.iter().any(|l| l.0.eq_ignore_ascii_case(name.trim())) { return fail("A script that comes with Kanade has this name. Choose another") }
        if text.len() > MOST_TEXT { return fail("The script is too long") }
        correct(name, text)?;
        std::fs::create_dir_all(&self.scripts)?;
        std::fs::write(f, text)?;
        Ok(())
    }
    pub fn remove_script(&self, name: &str) -> Result<()> {
        if self.script(name)?.built_in { return fail("This script comes with Kanade") }
        std::fs::remove_file(self.script_file(name)?)?;
        Ok(())
    }

    /// Runs a script on a song, or on none. All it does to the song is one step, and nothing is changed if it fails.
    pub fn run_script(self: &Arc<Self>, by: &Author, song: Option<SongId>, name: &str, text: &str, given: &Given) -> Result<Reply> {
        let work = Rc::new(Work::begin(self.clone(), by.clone(), song, name, given.files)?);
        let pictures = Rc::new(RefCell::new(vec![]));
        let said = Rc::new(RefCell::new(String::new()));
        let done = run(name, text, given, &said, |lua, kanade| {
            for tool in Server::NAMES {
                let (work, pictures) = (work.clone(), pictures.clone());
                kanade.set(*tool, lua.create_function(move |lua, a: Option<Table>| {
                    let args = match a { Some(t) => json(&Lv::Table(t), 0)?, None => Value::Null };
                    let args = match args { Value::Object(o) => o, Value::Null => Map::new(), Value::Array(l) if l.is_empty() => Map::new(), _ => return Err(mlua::Error::runtime(format!("{tool} wants names: {tool}{{track = \"Flute\"}}"))) };
                    let r = work.call(tool, args).map_err(|e| mlua::Error::runtime(e.0))?;
                    lua.app_data_ref::<Clock>().inspect(|c| c.0.set(Instant::now()));
                    pictures.borrow_mut().extend(r.pictures);
                    // Most answers name what was made first: "Track [13] Flute".
                    let id = r.text.split_once('[').and_then(|x| x.1.split_once(']')).and_then(|x| x.0.parse::<f64>().ok());
                    Ok((r.text, id))
                })?)?;
            }
            sharing(lua, kanade, self.scripts())?;
            let w = work.clone();
            kanade.set("song", lua.create_function(move |lua, ()| table(lua, &w.read().map_err(|e| mlua::Error::runtime(e.0))?))?)?;
            let w = work.clone();
            kanade.set("set", lua.create_function(move |_, t: Table| w.write(json(&Lv::Table(t), 0)?).map_err(|e| mlua::Error::runtime(e.0)))?)?;
            Ok(())
        });
        let done = done.and_then(|v| work.finish().map(|()| v));
        work.end();
        let value = done.map_err(|e| Error(if said.borrow().is_empty() { e.0 } else { format!("{}\nIt had said:\n{}", e.0, said.borrow()) }))?;
        let mut text = said.borrow().clone();
        match value { Value::Null => {} Value::String(s) => text += &s, v => text += &serde_json::to_string_pretty(&v).unwrap_or_default() }
        if text.is_empty() { text = "Done".into() }
        let pictures = pictures.borrow_mut().drain(..).collect();
        Ok(Reply { text, pictures })
    }

    /// Gives something to a script that has no tools, and takes what it returns.
    pub fn reshape(&self, name: &str, value: &Value) -> Result<Value> {
        let s = self.script(name)?;
        let args = match value { Value::Object(o) => o.clone(), v => Map::from_iter([("value".to_owned(), v.clone())]) };
        run(name, &s.text, &Given { args, seed: 1, files: false, memory: None }, &Rc::default(), |lua, kanade| sharing(lua, kanade, self.scripts()))
    }
}

/// `kanade.use("Name")` runs another kept script once and gives what it returns, usually a table of functions.
fn sharing(lua: &Lua, kanade: &Table, all: Vec<Script>) -> mlua::Result<()> {
    let known = lua.create_table()?;
    let begun = RefCell::new(vec![]);
    kanade.set("use", lua.create_function(move |lua, name: String| {
        let Some(s) = all.iter().find(|s| s.name.eq_ignore_ascii_case(name.trim())) else { return Err(mlua::Error::runtime(format!("There is no script \"{name}\" to use. There are: {}", all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")))) };
        let old: Lv = known.get(s.name.as_str())?;
        if !old.is_nil() { return Ok(old) }
        if begun.borrow().contains(&s.name) { return Err(mlua::Error::runtime(format!("{} uses itself, over others or directly", s.name))) }
        begun.borrow_mut().push(s.name.clone());
        let v = lua.load(s.text.as_str()).set_name(s.name.as_str()).eval::<Lv>();
        begun.borrow_mut().retain(|n| n != &s.name);
        let v = v?;
        if v.is_nil() { return Err(mlua::Error::runtime(format!("{} returns nothing, so there is nothing to use. End it with `return` and a table of functions", s.name))) }
        known.set(s.name.as_str(), v.clone())?;
        Ok(v)
    })?)
}

/// Looks for writing mistakes without running anything.
pub fn correct(name: &str, text: &str) -> Result<()> {
    let lua = Lua::new_with(StdLib::NONE, LuaOptions::default()).map_err(|e| trouble(&e))?;
    lua.load(text).set_name(name).into_function().map(|_| ()).map_err(|e| trouble(&e))
}

/// When the script last used a tool.
struct Clock(Cell<Instant>);

fn trouble(e: &mlua::Error) -> Error {
    // What a tool refuses has no place of its own, but the way there says which line used it.
    let (mut e, mut way) = (e, None);
    while let mlua::Error::CallbackError { cause, traceback } = e {
        way = way.or_else(|| traceback.lines().filter_map(|l| l.trim().strip_prefix("[string \"")?.split_once("\"]:")).find_map(|(n, r)| Some((n.to_owned(), r.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u32>().ok()?))));
        e = cause;
    }
    let t = e.to_string();
    let t = t.split("\nstack traceback").next().unwrap_or(&t).trim().trim_start_matches("runtime error: ").trim_start_matches("syntax error: ").to_owned();
    // `[string "Name"]:12: what` is hard to read.
    Error(match t.strip_prefix("[string \"").and_then(|r| r.split_once("\"]:")).and_then(|(n, r)| Some((n, r.split_once(':')?))) { Some((n, (line, what))) => format!("{n}, line {line}:{what}"), None => match way { Some((n, line)) => format!("{n}, line {line}: {t}"), None => t } })
}

fn run(name: &str, text: &str, given: &Given, said: &Rc<RefCell<String>>, more: impl FnOnce(&Lua, &Table) -> mlua::Result<()>) -> Result<Value> {
    if text.len() > MOST_TEXT { return fail("The script is too long") }
    let go = || -> mlua::Result<Value> {
        let lua = Lua::new_with(StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::BIT | StdLib::UTF8 | StdLib::COROUTINE | StdLib::BUFFER | StdLib::VECTOR, LuaOptions::default())?;
        lua.set_memory_limit(given.memory.unwrap_or(MEMORY))?;
        lua.set_app_data(Clock(Cell::new(Instant::now())));
        let g = lua.globals();
        for gone in ["require", "loadstring", "collectgarbage", "getfenv", "setfenv"] { g.set(gone, Lv::Nil)? }
        let out = said.clone();
        g.set("print", lua.create_function(move |_, a: MultiValue| {
            let mut s = out.borrow_mut();
            if s.len() < 40_000 { *s += &(a.iter().map(|v| v.to_string()).collect::<mlua::Result<Vec<_>>>()?.join(" ") + "\n") }
            Ok(())
        })?)?;
        // Chance is the same for the same seed.
        let dice = Rc::new(RefCell::new(Dice::new(given.seed)));
        let math: Table = g.get("math")?;
        math.set("random", lua.create_function(move |_, (a, b): (Option<f64>, Option<f64>)| {
            let x = dice.borrow_mut().roll();
            let (low, high) = match (a, b) { (None, _) => return Ok(x), (Some(n), None) => (1.0, n), (Some(a), Some(b)) => (a, b) };
            let (low, high) = (low.ceil(), high.floor());
            if high < low { return Err(mlua::Error::runtime("math.random: the range is empty")) }
            Ok(low + (x * (high - low + 1.0)).floor())
        })?)?;
        math.set("randomseed", lua.create_function(|_, _: MultiValue| Ok(()))?)?;

        let kanade = lua.create_table()?;
        kanade.set("pitch", lua.create_function(|_, n: String| theory::parse_note(&n).map(|p| p as f64).map_err(|e| mlua::Error::runtime(e.0)))?)?;
        kanade.set("name", lua.create_function(|_, (n, flats): (f64, Option<bool>)| Ok(theory::note_name(n.clamp(0.0, 127.0) as u8, flats.unwrap_or(false))))?)?;
        kanade.set("tell", lua.create_function(|_, x: f32| { jobs::tell(x); Ok(()) })?)?;
        // Points for automation_set: `f` gets the place from 0 to 1, and the beat.
        kanade.set("curve", lua.create_function(|lua, (from, to, step, f): (f64, f64, f64, mlua::Function)| {
            if !(step > 0.0 && to >= from) || (to - from) / step > 20_000.0 { return Err(mlua::Error::runtime("kanade.curve(from, to, step, f) wants a range and a step above 0")) }
            let t = lua.create_table()?;
            let n = ((to - from) / step).ceil().max(1.0) as usize;
            for i in 0..=n {
                let b = (from + i as f64 * step).min(to);
                let v: f64 = f.call((if to > from { (b - from) / (to - from) } else { 0.0 }, b))?;
                t.push(lua.create_sequence_from([b, v])?)?;
            }
            Ok(t)
        })?)?;
        more(&lua, &kanade)?;
        g.set("kanade", kanade)?;
        g.set("args", table(&lua, &Value::Object(given.args.clone()))?)?;
        g.set("seed", given.seed as f64)?;
        lua.set_interrupt(|lua| {
            if !jobs::go_on() { return Err(mlua::Error::runtime("Stopped")) }
            if lua.app_data_ref::<Clock>().is_some_and(|c| c.0.get().elapsed() > LONGEST) { return Err(mlua::Error::runtime(format!("The script calculated for more than {} seconds without using a tool, so it was ended", LONGEST.as_secs()))) }
            Ok(VmState::Continue)
        });
        lua.sandbox(true)?;
        let v: Lv = lua.load(text).set_name(name).eval()?;
        json(&v, 0)
    };
    go().map_err(|e| trouble(&e))
}

/// Runs the script that belongs to a model. It gets the sound and the model, and nothing else. Returns what it returns, and
/// the sounds it has made.
#[allow(clippy::type_complexity)]
pub(crate) fn with_model(name: &str, text: &str, args: Map<String, Value>, sound: Stereo, rate: u32, runner: Runner) -> Result<(Value, Vec<(String, Stereo, u32)>)> {
    let said = Rc::new(RefCell::new(String::new()));
    let made = Rc::new(RefCell::new(vec![]));
    let given = Given { args, memory: Some(1 << 30), ..Default::default() };
    let words = |e: Error| mlua::Error::runtime(e.0);
    // What the model or the sound takes does not count as the script's own calculating.
    let fresh = |lua: &Lua| if let Some(c) = lua.app_data_ref::<Clock>() { c.0.set(Instant::now()) };
    let floats = |b: &mlua::Buffer| b.to_vec().chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect::<Vec<f32>>();
    let bytes = |x: &[f32]| x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let (runner, sound) = (Rc::new(runner), Rc::new(sound));
    let made_ = made.clone();
    let value = run(name, text, &given, &said, move |lua, kanade| {
        // The sound at a rate: one channel, or left and right with `true`. Returns buffers of 32-bit numbers and how many they hold.
        let s = sound.clone();
        kanade.set("sound", lua.create_function(move |lua, (to, both): (u32, Option<bool>)| {
            if !(1000..=192_000).contains(&to) { return Err(mlua::Error::runtime("kanade.sound(rate) wants 1000 to 192000 samples a second")) }
            let mut l = if both == Some(true) { vec![resample(&s[0], rate, to), resample(&s[1], rate, to)] } else { vec![resample(&s[0].iter().zip(&s[1]).map(|(a, b)| (a + b) * 0.5).collect::<Vec<_>>(), rate, to)] };
            let n = l[0].len();
            let mut out = MultiValue::new();
            for x in l.drain(..) { out.push_back(Lv::Buffer(lua.create_buffer(bytes(&x))?)); }
            out.push_back(Lv::Number(n as f64));
            fresh(lua);
            Ok(out)
        })?)?;
        let r = runner.clone();
        kanade.set("run", lua.create_function(move |lua, (l, file): (Table, Option<String>)| {
            if !jobs::go_on() { return Err(mlua::Error::runtime("Stopped")) }
            let blocks = l.sequence_values::<Table>().map(|t| {
                let t = t?;
                Ok(Block { shape: t.get::<Table>("shape")?.sequence_values::<usize>().collect::<mlua::Result<_>>()?, data: floats(&t.get::<mlua::Buffer>("data")?), whole: t.get::<Option<bool>>("whole")?.unwrap_or(false) })
            }).collect::<mlua::Result<Vec<_>>>()?;
            let out = lua.create_table()?;
            for b in r.run(file.as_deref(), blocks).map_err(words)? {
                let t = lua.create_table()?;
                t.set("shape", b.shape)?;
                t.set("data", lua.create_buffer(bytes(&b.data))?)?;
                out.push(t)?;
            }
            fresh(lua);
            Ok(out)
        })?)?;
        let r = runner.clone();
        kanade.set("read", lua.create_function(move |lua, file: String| {
            if file.contains(['/', '\\', ':']) || file.starts_with('.') { return Err(mlua::Error::runtime("kanade.read wants the name of a file of this model")) }
            lua.create_string(std::fs::read(r.dir.join(&file)).map_err(|_| mlua::Error::runtime(format!("The model has no file \"{file}\"")))?)
        })?)?;
        kanade.set("give", lua.create_function(move |_, (name, rate, left, right): (String, u32, mlua::Buffer, Option<mlua::Buffer>)| {
            let left = floats(&left);
            let right = right.map_or_else(|| left.clone(), |b| floats(&b));
            if left.len() != right.len() || !(1000..=192_000).contains(&rate) || left.iter().chain(&right).any(|x| !x.is_finite()) { return Err(mlua::Error::runtime("kanade.give(name, rate, left, right) wants a usual rate, two equally long sides and finite numbers")) }
            made_.borrow_mut().push((name, [left, right], rate));
            Ok(())
        })?)?;
        Ok(())
    })?;
    let made = made.borrow_mut().drain(..).collect();
    Ok((value, made))
}

fn json(v: &Lv, deep: usize) -> mlua::Result<Value> {
    let no = |t: &str| Err(mlua::Error::runtime(t.to_owned()));
    if deep > 40 { return no("A table is nested too deeply, or holds itself") }
    Ok(match v {
        Lv::Nil => Value::Null,
        Lv::Boolean(b) => (*b).into(),
        Lv::Integer(i) => (*i).into(),
        // Whole numbers stay whole, since many settings want them so.
        Lv::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => (*n as i64).into(),
        Lv::Number(n) if n.is_finite() => (*n).into(),
        Lv::Number(_) => return no("A number is not finite. Was something divided by 0?"),
        Lv::String(s) => s.to_str()?.to_owned().into(),
        Lv::Table(t) => {
            let n = t.raw_len();
            let mut o = Map::new();
            if n > 0 {
                if t.pairs::<Lv, Lv>().filter_map(|p| p.ok()).any(|(k, _)| matches!(k, Lv::String(_))) { return no("A table mixes a list with names") }
                return (1..=n).map(|i| json(&t.raw_get::<Lv>(i)?, deep + 1)).collect::<mlua::Result<Vec<_>>>().map(Value::Array);
            }
            for p in t.pairs::<Lv, Lv>() {
                let (k, v) = p?;
                let k = match k { Lv::String(s) => s.to_str()?.to_owned(), k => k.to_string()? };
                o.insert(k, json(&v, deep + 1)?);
            }
            if o.is_empty() { Value::Array(vec![]) } else { Value::Object(o) }
        }
        _ => return no("Functions and the like cannot be handed to a tool or returned"),
    })
}

fn table(lua: &Lua, v: &Value) -> mlua::Result<Lv> {
    Ok(match v {
        Value::Null => Lv::Nil,
        Value::Bool(b) => Lv::Boolean(*b),
        Value::Number(n) => Lv::Number(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => Lv::String(lua.create_string(s)?),
        Value::Array(l) => Lv::Table(lua.create_sequence_from(l.iter().map(|x| table(lua, x)).collect::<mlua::Result<Vec<_>>>()?)?),
        Value::Object(o) => {
            let t = lua.create_table()?;
            for (k, v) in o { t.set(k.as_str(), table(lua, v)?)? }
            Lv::Table(t)
        }
    })
}

/// The song a script works on, and its copy.
struct Work {
    studio: Arc<Studio>,
    server: Server,
    by: Author,
    files: bool,
    label: String,
    gesture: String,
    /// The song, the copy, and the song as the copy knows it.
    on: Option<(SongId, SongId, RefCell<Arc<Project>>)>,
}

impl Work {
    fn begin(studio: Arc<Studio>, by: Author, song: Option<SongId>, name: &str, files: bool) -> Result<Self> {
        let on = match song {
            None => None,
            Some(id) => {
                let p = studio.current(id)?;
                let copy = studio.workspace.create_draft((*p).clone(), id);
                Some((id, copy.id, RefCell::new(p)))
            }
        };
        let gesture = format!("script {}", jobs::here().map_or_else(|| Instant::now().elapsed().as_nanos() as u64, |j| j.id));
        Ok(Self { server: Server::new(studio.clone()), studio, by, files, label: format!("Script: {name}"), gesture, on })
    }

    /// Puts what the copy has become into the song.
    fn finish(&self) -> Result<()> {
        let Some((song, copy, base)) = &self.on else { return Ok(()) };
        let new = self.studio.current(*copy)?;
        let old = base.borrow().clone();
        if new != old {
            let song = self.studio.song(*song)?;
            song.lock().drag(self.by.clone(), &self.gesture, &self.label, |p| {
                if *p == *old { *p = (*new).clone(); return Ok(()) }
                // The song was changed meanwhile, so only what differs is brought over.
                differences(&old, &new).iter().try_for_each(|c| p.take_over(&old, &new, &c.part))
            })?;
        }
        self.renew()
    }
    fn renew(&self) -> Result<()> {
        let Some((song, copy, base)) = &self.on else { return Ok(()) };
        let now = self.studio.song(*song)?.project();
        let copy = self.studio.song(*copy)?;
        if copy.project() != now { copy.lock().replace((*now).clone(), None) }
        *base.borrow_mut() = now;
        Ok(())
    }
    fn end(&self) {
        if let Some((song, copy, _)) = &self.on {
            if let Ok(s) = self.studio.song(*song) { s.lock().end_drag() }
            self.studio.drop_copy_song(*copy);
        }
    }

    fn read(&self) -> Result<Value> {
        let Some((_, copy, _)) = &self.on else { return fail("The script was not given a song") };
        serde_json::to_value(&*self.studio.current(*copy)?).map_err(|e| Error(e.to_string()))
    }
    fn write(&self, v: Value) -> Result<()> {
        let Some((_, copy, _)) = &self.on else { return fail("The script was not given a song") };
        let old = self.studio.current(*copy)?;
        let mut new: Project = serde_json::from_value(v).map_err(|e| Error(format!("This is no song: {e}")))?;
        if !self.files {
            let known = |p: &Project| { let mut l = vec![]; file::each_path(&mut p.clone(), |f| l.push(f.clone())); l };
            let had = known(&old);
            if let Some(f) = known(&new).iter().find(|f| !had.contains(f)) { return fail(format!("The script may not use files, such as {}. Allow it with `files`", f.display())) }
        }
        if !old.ask || self.by == Author::User {} else { new.ask = true }
        for (id, r) in file::plugins(&old) { file::set_plugin_state(&mut new, id, r.state.clone()); }
        new.versions = old.versions.clone();
        new.next_id = new.next_id.max(old.next_id);
        new.tidy();
        file::valid(&new)?;
        self.studio.edit(*copy, &self.by, "Set the song", |p| { *p = new; Ok(()) })
    }

    fn call(&self, tool: &str, mut args: Map<String, Value>) -> Result<Reply> {
        if !jobs::go_on() { return fail("Stopped") }
        if tool == "script" { return fail("A script cannot start another one") }
        if !self.files && (FILES.contains(&tool) || names_files(&args)) { return fail(format!("{tool}: the script may not use files. Allow it with `files`")) }
        args.remove("background");
        let own = self.on.as_ref().filter(|o| args.get("song").is_none_or(|s| s.is_null() || s.as_u64().is_some_and(|n| n == o.0 as u64 || n == o.1 as u64 || n == self.studio.main_of(o.0) as u64)));
        if let Some((song, copy, _)) = own {
            let itself = ITSELF.contains(&tool);
            if itself { self.finish()? }
            let on = if !itself { *copy } else if drafts::ITSELF.contains(&tool) { self.studio.main_of(*song) } else { *song };
            // Tools that know no song, such as `settings`, are not told of one.
            if Server::takes_song(tool) { args.insert("song".into(), on.into()); }
            let r = self.server.direct(tool, args, &self.by)?;
            if itself && self.studio.song(*song).is_ok() { self.renew()? }
            return Ok(r);
        }
        if let Some(id) = args.get("song").and_then(|s| s.as_u64()) {
            let looks = Server::looks(tool);
            args.insert("song".into(), self.studio.place_of_work(id as SongId, &self.by, 0, tool, looks).into());
        }
        self.server.direct(tool, args, &self.by)
    }
}

/// Does any argument name a file or folder?
fn names_files(args: &Map<String, Value>) -> bool {
    args.iter().any(|(k, v)| (matches!(k.as_str(), "path" | "files" | "file" | "folder" | "everywhere") && !v.is_null()) || match v {
        Value::Object(o) => names_files(o),
        Value::Array(l) => l.iter().any(|x| x.as_object().is_some_and(names_files)),
        _ => false,
    })
}
