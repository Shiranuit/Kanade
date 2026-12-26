//! Panels, settings and downloads of extensions. An extension says what its panel holds, and Kanade draws it; what it asks
//! for is done here, if the user allowed it. The window and assistants work with the same panel.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Weak};

use kanade_core::extension::{self, Extension, Wants};
use kanade_core::{Author, Error, Origin, Result, SongId, fail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::web::{self, Asked};
use crate::{Studio, jobs, lock};

/// The most an answer, one file of its folder, and all of them may hold.
const ANSWER: u64 = 16 << 20;
const FOLDER: u64 = 256 << 20;
/// The largest sound, or pack of sounds.
const SOUND: u64 = 4 << 30;

/// One thing in a panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    Heading { text: String },
    Text { text: String, #[serde(default)] quiet: bool },
    /// Text to type. Enter in it is told as `press` with its id.
    Field { id: String, #[serde(default)] label: String, #[serde(default)] value: String, #[serde(default)] hint: String, /** Is not shown, such as a key. */ #[serde(default)] secret: bool },
    /// Choosing is told as `press` with its id, and so is a tick in a check.
    Choice { id: String, #[serde(default)] label: String, #[serde(default)] value: String, options: Vec<String> },
    Check { id: String, label: String, #[serde(default)] value: bool },
    Slider { id: String, #[serde(default)] label: String, value: f64, low: f64, high: f64 },
    Button { id: String, label: String, /** The one that matters most. */ #[serde(default)] main: bool, #[serde(default)] hint: String, #[serde(default)] off: bool },
    /// Opens a page in the browser.
    Link { label: String, url: String },
    /// How far something is, 0 to 1.
    Progress { value: f32 },
    /// Beside each other.
    Row { items: Vec<Item> },
    /// Belonging together, in a frame.
    Card { items: Vec<Item> },
    Line,
}

impl Item {
    fn inner(&self) -> &[Item] {
        match self { Self::Row { items } | Self::Card { items } => items, _ => &[] }
    }
    /// Its name and first value, if it holds one.
    fn holds(&self) -> Option<(&str, Value)> {
        Some(match self {
            Self::Field { id, value, .. } | Self::Choice { id, value, .. } => (id, json!(value)),
            Self::Check { id, value, .. } => (id, json!(value)),
            Self::Slider { id, value, .. } => (id, json!(value)),
            _ => return None,
        })
    }
    /// Does this value suit it?
    fn takes(&self, v: &Value) -> bool {
        match self {
            Self::Field { .. } => v.as_str().is_some_and(|s| s.len() < 20_000),
            Self::Choice { options, .. } => v.as_str().is_some_and(|s| options.iter().any(|o| o == s)),
            Self::Check { .. } => v.is_boolean(),
            Self::Slider { low, high, .. } => v.as_f64().is_some_and(|x| (*low..=*high).contains(&x)),
            _ => false,
        }
    }
    pub fn each<'a>(l: &'a [Item], f: &mut dyn FnMut(&'a Item)) {
        for i in l { f(i); Self::each(i.inner(), f) }
    }
    fn check(l: &[Item], deep: usize, count: &mut usize) -> Result<()> {
        if deep > 5 { return fail("The panel is nested too deeply") }
        for i in l {
            *count += 1;
            if *count > 3000 { return fail("The panel holds more than 3000 things") }
            if let Self::Link { url, .. } = i { web::site(url)?; }
            if let Self::Slider { low, high, value, .. } = i && !(low < high && value.is_finite() && low.is_finite() && high.is_finite()) { return fail("A slider needs a `high` above its `low`") }
            Self::check(i.inner(), deep + 1, count)?;
        }
        Ok(())
    }
}

/// What an extension shows at the moment.
#[derive(Debug, Clone, Default)]
pub struct Face {
    pub panel: Vec<Item>,
    pub settings: Vec<Item>,
    /// What was typed and chosen in the panel. That of the settings is kept in [`Kept`].
    pub fields: Map<String, Value>,
    /// A sound it wants to be heard. The window takes it away.
    pub hear: Option<PathBuf>,
    /// Why it stopped.
    pub wrong: Option<String>,
}

/// What an extension is told.
#[derive(Debug, Clone, Copy)]
pub enum Told<'a> {
    /// It is shown, or what it may do has changed.
    Open,
    /// A button, or Enter in a field.
    Press(&'a str),
    /// A setting has a new value.
    Set(&'a str),
}

pub struct Desk {
    pub name: String,
    run: Mutex<Option<kanade_engine::desk::Desk>>,
    pub face: Mutex<Face>,
    /// Grows with every change of the face.
    pub revision: AtomicU64,
    /// Events it is busy with.
    pub busy: AtomicU32,
}

/// What Kanade remembers about an extension.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// What it may do, who said so, and for which program.
    pub may: Wants,
    pub by: String,
    pub sum: String,
    /// Names of the settings that the system keeps for it.
    pub keys: Vec<String>,
    pub settings: Map<String, Value>,
}

/// A program that an extension has fetched. Only the user can start it.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrival {
    pub file: PathBuf,
    pub title: String,
    pub maker: String,
    pub licence: String,
    pub site: String,
    pub by: String,
}

#[derive(Default)]
pub struct Desks {
    open: Mutex<BTreeMap<String, Arc<Desk>>>,
    kept: Mutex<Option<BTreeMap<String, Kept>>>,
    pub arrivals: Mutex<Vec<Arrival>>,
}

/// Names of the fields that hold keys.
fn secrets(l: &[Item]) -> Vec<String> {
    let mut out = vec![];
    Item::each(l, &mut |i| if let Item::Field { id, secret: true, .. } = i { out.push(id.clone()) });
    out
}

fn sum(code: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(code).iter().map(|b| format!("{b:02x}")).collect()
}

/// A file name of its own folder, without any way out of it.
fn inside(dir: &Path, name: &str) -> Result<PathBuf> {
    let plain = !name.is_empty() && name.len() <= 200 && name.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with(['.', ' ']) && p.chars().all(|c| c.is_alphanumeric() || " -_.,()&+'".contains(c)) && !device(p));
    if plain { Ok(dir.join(name)) } else { fail(format!("\"{name}\" is no name for a file of its folder. Use letters, digits, spaces, - _ . and / for folders")) }
}
/// Names that Windows takes for devices.
fn device(p: &str) -> bool {
    let p = p.split('.').next().unwrap_or("").trim().to_ascii_lowercase();
    matches!(p.as_str(), "con" | "prn" | "aux" | "nul") || (p.len() == 4 && (p.starts_with("com") || p.starts_with("lpt")))
}
fn weight(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| match e.metadata() { Ok(m) if m.is_dir() => weight(&e.path()), Ok(m) => m.len(), Err(_) => 0 }).sum()
}
fn listed(dir: &Path, under: &str, out: &mut Vec<Value>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = format!("{under}{}", e.file_name().to_string_lossy());
        match e.metadata() { Ok(m) if m.is_dir() => listed(&e.path(), &format!("{name}/"), out), Ok(m) => out.push(json!({"file": name, "size": m.len()})), Err(_) => {} }
    }
}

impl Studio {
    fn remembered<T>(&self, f: impl FnOnce(&mut BTreeMap<String, Kept>) -> T) -> Result<T> {
        let file = self.extensions.join("kept.json");
        let mut all = lock(&self.desks.kept);
        let all = all.get_or_insert_with(|| std::fs::read(&file).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default());
        let before = serde_json::to_vec_pretty(&*all).unwrap_or_default();
        let r = f(all);
        let after = serde_json::to_vec_pretty(&*all).map_err(|e| Error(e.to_string()))?;
        if before != after { std::fs::create_dir_all(&self.extensions)?; std::fs::write(&file, after)? }
        Ok(r)
    }
    /// What is remembered of an extension. What was allowed to another program of the same name does not count.
    pub fn kept_of(&self, e: &Extension) -> Kept {
        let now = sum(&e.code);
        let mut k = self.remembered(|all| all.get(&e.about.name).cloned().unwrap_or_default()).unwrap_or_default();
        k.may = if k.sum == now { k.may.within(&e.about.wants) } else { Wants::default() };
        k
    }
    /// Was it said what this very program may do?
    pub fn decided(&self, e: &Extension) -> bool {
        let now = sum(&e.code);
        self.remembered(|all| all.get(&e.about.name).is_some_and(|k| k.sum == now)).unwrap_or(false)
    }
    /// Says anew what an extension may do. Never more than it wants.
    pub fn allow(&self, name: &str, may: Wants, by: &Author) -> Result<()> {
        if *by != Author::User && self.settings.get().no_installs { return fail("The user has turned off that assistants install things and allow them more, under Settings. Ask them") }
        let e = extension::find(name).ok_or_else(|| Error(format!("There is no extension \"{name}\"")))?;
        if e.file.is_none() && !crate::ready::comes_with_kanade(&e) { return fail(format!("{name} only came with a song. Install it first")) }
        self.remembered(|all| { let k = all.entry(name.to_owned()).or_default(); (k.may, k.by, k.sum) = (may.within(&e.about.wants), by.to_string(), sum(&e.code)) })?;
        if let Some(d) = lock(&self.desks.open).get(name) { d.revision.fetch_add(1, Relaxed); }
        Ok(())
    }
    /// Its folder for files of its own.
    fn folder_of(&self, name: &str) -> PathBuf {
        self.extensions.join("files").join(name)
    }
    /// Where fetched sounds go.
    pub fn fetched(&self) -> PathBuf {
        self.downloads.join("sounds")
    }

    /// Closes a panel for good, such as before its extension changes or goes.
    pub(crate) fn close_desk(&self, name: &str, forget: bool) -> Result<()> {
        lock(&self.desks.open).remove(name);
        if forget {
            let kept = self.remembered(|all| all.remove(name))?;
            for id in kept.map(|k| k.keys).unwrap_or_default() { crate::vault::keep(name, &id, "")? }
            let d = self.folder_of(name);
            if d.is_dir() { std::fs::remove_dir_all(d)? }
        }
        Ok(())
    }

    /// The settings of an extension with its keys, as only it gets them.
    fn settings_of(&self, d: &Desk, kept: &Kept) -> Map<String, Value> {
        let mut all = kept.settings.clone();
        // Another program of the same name must not get what was given to the one before.
        let same = extension::find(&d.name).is_some_and(|e| self.decided(&e));
        for id in kept.keys.iter().cloned().chain(secrets(&lock(&d.face).settings)) { let v = if same { crate::vault::get(&d.name, &id) } else { None }; all.insert(id, json!(v.unwrap_or_default())); }
        all
    }
    /// The same for everybody else: of a key, only whether there is one.
    pub fn shown_settings(&self, d: &Desk, kept: &Kept) -> Map<String, Value> {
        let mut all = kept.settings.clone();
        for id in secrets(&lock(&d.face).settings) { let set = crate::vault::get(&d.name, &id).is_some(); all.insert(id, json!(if set { "(kept)" } else { "" })); }
        all
    }

    /// The panel of an extension, whether it was opened before or not.
    pub fn desk(&self, name: &str) -> Result<Arc<Desk>> {
        let Some(e) = extension::find(name) else { return fail(format!("There is no extension \"{name}\"")) };
        if !e.about.desk() { return fail(format!("{name} has neither a panel nor settings")) }
        if e.file.is_none() && !crate::ready::comes_with_kanade(&e) { return fail(format!("{name} only came with a song. Install it to open its panel")) }
        Ok(lock(&self.desks.open).entry(name.to_owned()).or_insert_with(|| Arc::new(Desk { name: name.to_owned(), run: Mutex::default(), face: Mutex::default(), revision: AtomicU64::new(1), busy: AtomicU32::new(0) })).clone())
    }

    /// Tells an extension that something has happened, and waits until it has dealt with it.
    pub fn tell_desk(self: &Arc<Self>, name: &str, what: Told, song: Option<SongId>) -> Result<()> {
        let d = self.desk(name)?;
        d.busy.fetch_add(1, Relaxed);
        let done = self.tell_now(&d, what, song);
        d.busy.fetch_sub(1, Relaxed);
        if let Err(e) = &done { lock(&d.face).wrong = Some(e.0.clone()) }
        d.revision.fetch_add(1, Relaxed);
        done
    }
    fn tell_now(self: &Arc<Self>, d: &Arc<Desk>, told: Told, song: Option<SongId>) -> Result<()> {
        let e = extension::find(&d.name).ok_or_else(|| Error("The extension is gone".into()))?;
        let mut run = lock(&d.run);
        lock(&d.face).wrong = None;
        let event = |what: &str, id: Option<&str>| {
            let mut v = json!({"event": what, "id": id, "fields": lock(&d.face).fields.clone(), "settings": self.settings_of(d, &self.kept_of(&e))});
            // What is open is only for those that may work on songs.
            if self.kept_of(&e).may.songs { v["song"] = song.and_then(|s| Some(json!({"song": s, "name": self.song(s).ok()?.project().name}))).unwrap_or(Value::Null) }
            v
        };
        let tell = |x: &mut kanade_engine::desk::Desk, v: Value| x.tell(&v).map_err(|e| Error(format!("{}: {}", d.name, e.0)));
        let r = (|| {
            if run.is_none() {
                let (studio, desk, ext) = (Arc::downgrade(self), Arc::downgrade(d), e.clone());
                *run = Some(kanade_engine::desk::Desk::new(&e.code, Box::new(move |q, sent| answer(&studio, &desk, &ext, song, q, sent)))?);
                let before = self.kept_of(&e).settings;
                tell(run.as_mut().unwrap(), event("open", None))?;
                // It has just described its settings, so now they have their first values.
                if self.kept_of(&e).settings != before { tell(run.as_mut().unwrap(), event("open", None))? }
                if let Told::Open = told { return Ok(()) }
            }
            tell(run.as_mut().unwrap(), match told { Told::Open => event("open", None), Told::Press(id) => event("press", Some(id)), Told::Set(id) => event("set", Some(id)) })
        })();
        // One that failed begins anew the next time.
        if r.is_err() { *run = None }
        r
    }

    /// Fills in a field of its panel, or one of its settings. Says whether the extension should be told now: always for
    /// settings, and in the panel for what is chosen, but not for what is typed.
    pub fn fill(&self, name: &str, id: &str, v: Value, setting: bool) -> Result<bool> {
        let d = self.desk(name)?;
        let mut chosen = false;
        {
            let mut f = lock(&d.face);
            let mut fits = None;
            Item::each(if setting { &f.settings } else { &f.panel }, &mut |i| if i.holds().is_some_and(|h| h.0 == id) { fits = Some(i.takes(&v)); chosen = matches!(i, Item::Choice { .. } | Item::Check { .. }) });
            match fits { None => return fail(format!("{name} has no {} \"{id}\" now", if setting { "setting" } else { "field" })), Some(false) => return fail(format!("{v} does not suit \"{id}\"")), Some(true) => {} }
            if !setting { f.fields.insert(id.to_owned(), v.clone()); }
        }
        if setting {
            if secrets(&lock(&d.face).settings).iter().any(|x| x == id) {
                let now = extension::find(name).map(|e| sum(&e.code)).unwrap_or_default();
                crate::vault::keep(name, id, v.as_str().unwrap_or("").trim())?;
                self.remembered(|all| {
                    let k = all.entry(name.to_owned()).or_default();
                    if !k.keys.iter().any(|x| x == id) { k.keys.push(id.to_owned()) }
                    // This program gets the key, but nothing that another one was allowed.
                    if k.sum != now { (k.sum, k.may) = (now, Wants::default()) }
                })?;
            }
            else { self.remembered(|all| all.entry(name.to_owned()).or_default().settings.insert(id.to_owned(), v))?; }
        }
        d.revision.fetch_add(1, Relaxed);
        Ok(setting || chosen)
    }

    /// Puts the plugins of a fetched archive into Kanade's own plugin folder. Only the user can ask for this.
    pub fn take_plugins(&self, a: &Arrival) -> Result<PathBuf> {
        let to = self.downloads.join("plugins").join(crate::export::safe(&a.title));
        let n = unpack(&a.file, &to, &|n| { let l = n.to_ascii_lowercase(); l.contains(".vst3/") || l.ends_with(".vst3") || l.ends_with(".dll") || l.contains("licen") || l.contains("readme") })?;
        if n == 0 { return fail("There is no plugin in it") }
        let all = self.downloads.join("plugins");
        self.settings.change(|x| if !x.plugin_folders.contains(&all) { x.plugin_folders.push(all) });
        Ok(to)
    }
}

/// Unpacks what `want` takes, without any way out of the folder. Returns how many files.
fn unpack(file: &Path, to: &Path, want: &dyn Fn(&str) -> bool) -> Result<usize> {
    let bad = |e: &dyn std::fmt::Display| Error(format!("The archive cannot be read: {e}"));
    let mut z = zip::ZipArchive::new(std::fs::File::open(file)?).map_err(|e| bad(&e))?;
    if z.len() > 60_000 { return fail("The archive holds too many files") }
    let (mut n, mut size) = (0, 0u64);
    let count = z.len();
    for i in 0..count {
        let mut f = z.by_index(i).map_err(|e| bad(&e))?;
        let Some(name) = f.enclosed_name() else { continue };
        if f.is_dir() || f.is_symlink() || !want(&f.name().replace('\\', "/")) || name.components().any(|c| device(&c.as_os_str().to_string_lossy())) { continue }
        size += f.size();
        if size > SOUND * 2 { return fail("The archive is too large when unpacked") }
        let out = to.join(&name);
        if let Some(d) = out.parent() { std::fs::create_dir_all(d)? }
        // No more than it says, whatever it holds.
        let said = f.size();
        std::io::copy(&mut std::io::Read::take(&mut f, said), &mut std::fs::File::create(&out)?)?;
        n += 1;
        if !jobs::tell(0.8 + 0.2 * i as f32 / count as f32) { return fail("Stopped") }
    }
    Ok(n)
}

/// Everything an extension can ask for.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Question {
    /// Draws its panel or its settings anew.
    Show { #[serde(default)] panel: Option<Vec<Item>>, #[serde(default)] settings: Option<Vec<Item>> },
    /// The answer of a site. Data that was sent along goes with it as POST.
    Fetch { url: String, #[serde(default)] headers: Map<String, Value> },
    Read { file: String },
    Write { file: String },
    List,
    Delete { file: String },
    /// Lets the user hear a sound, from a site or its folder.
    Play { #[serde(default)] url: Option<String>, #[serde(default)] file: Option<String> },
    /// Adds a sound for all songs, from a site or its folder. Archives are unpacked.
    AddSound { #[serde(default)] url: Option<String>, #[serde(default)] file: Option<String>, name: String, #[serde(flatten)] of: Made },
    /// Fetches a program, such as an instrument. The user decides whether to start it.
    AddProgram { url: String, name: String, #[serde(flatten)] of: Made },
    /// Uses one of the tools that assistants have.
    Tool { tool: String, #[serde(default)] args: Map<String, Value> },
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Made {
    title: String,
    maker: String,
    licence: String,
    link: String,
    note: String,
}

/// Tools that reach beyond songs. An extension has its own ways for some of that.
fn beyond(tool: &str) -> bool {
    crate::script::reaches_files(tool) || matches!(tool, "settings" | "script" | "jobs" | "plugin_window" | "plugins_list" | "extensions" | "models")
}

fn answer(studio: &Weak<Studio>, desk: &Weak<Desk>, e: &Arc<Extension>, song: Option<SongId>, q: Value, sent: Vec<u8>) -> Result<Vec<u8>> {
    let (Some(s), Some(d)) = (studio.upgrade(), desk.upgrade()) else { return fail("Kanade is closing") };
    if !jobs::go_on() { return fail("Stopped") }
    let q: Question = serde_json::from_value(q).map_err(|e| Error(format!("Kanade does not understand that: {e}")))?;
    let may = s.kept_of(e).may;
    let need = |ok: bool, what: &str| if ok { Ok(()) } else { fail(format!("{} is not allowed to {what}. The user can change that under Settings", e.about.name)) };
    let on = |site: &str| may.site(site);
    let dir = s.folder_of(&e.about.name);
    // Fetches into a file that has its name only when it is whole.
    let into = |url: &str, to: &Path, limit: u64| -> Result<()> {
        if let Some(d) = to.parent() { std::fs::create_dir_all(d)? }
        let part = to.with_extension("part");
        let mut out = std::fs::File::create(&part)?;
        let done = web::fetch(&Asked { url, body: None, headers: &[], limit }, &on, &mut |b, x| {
            if let Some(x) = x { jobs::tell(x * 0.8); }
            Ok(out.write_all(b)?)
        });
        drop(out);
        if let Err(e) = done { let _ = std::fs::remove_file(&part); return Err(e) }
        Ok(std::fs::rename(&part, to)?)
    };
    let ending = |n: &str| Path::new(n).extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let sound = |x: &str| crate::mapping::ENDINGS.contains(&x) || matches!(x, "sf2" | "sfz");
    Ok(match q {
        Question::Show { panel, settings } => {
            for l in [&panel, &settings].into_iter().flatten() { Item::check(l, 0, &mut 0)? }
            if panel.as_ref().is_some_and(|l| !secrets(l).is_empty()) { return fail("Fields for keys (`secret`) belong into the settings") }
            let kept = s.kept_of(e).settings;
            let mut f = lock(&d.face);
            if let Some(l) = panel {
                Item::each(&l, &mut |i| if let Some((id, v)) = i.holds() && !f.fields.get(id).is_some_and(|x| i.takes(x)) { f.fields.insert(id.to_owned(), v); });
                f.panel = l;
            }
            if let Some(l) = settings {
                let mut new = vec![];
                // Keys lie elsewhere, and have no first value.
                Item::each(&l, &mut |i| if !matches!(i, Item::Field { secret: true, .. }) && let Some((id, v)) = i.holds() && !kept.get(id).is_some_and(|x| i.takes(x)) { new.push((id.to_owned(), v)) });
                f.settings = l;
                if !new.is_empty() { s.remembered(|all| all.entry(e.about.name.clone()).or_default().settings.extend(new))? }
            }
            drop(f);
            d.revision.fetch_add(1, Relaxed);
            vec![]
        }
        Question::Fetch { url, headers } => {
            let at = web::site(&url)?;
            need(on(&at), &format!("reach {at}"))?;
            let headers: Vec<(String, String)> = headers.into_iter().filter_map(|(k, v)| Some((k, v.as_str()?.to_owned()))).collect();
            let mut out = vec![];
            web::fetch(&Asked { url: &url, body: (!sent.is_empty()).then_some(&sent[..]), headers: &headers, limit: ANSWER }, &on, &mut |b, _| { out.extend_from_slice(b); Ok(()) })?;
            out
        }
        Question::Read { file } => {
            need(may.files, "keep files")?;
            let f = inside(&dir, &file)?;
            std::fs::read(&f).map_err(|_| Error(format!("There is no file \"{file}\"")))?
        }
        Question::Write { file } => {
            need(may.files, "keep files")?;
            let f = inside(&dir, &file)?;
            if weight(&dir) + sent.len() as u64 > FOLDER { return fail("Its folder is full (256 MB)") }
            if let Some(d) = f.parent() { std::fs::create_dir_all(d)? }
            std::fs::write(f, sent)?;
            vec![]
        }
        Question::List => {
            need(may.files, "keep files")?;
            let mut l = vec![];
            listed(&dir, "", &mut l);
            Value::Array(l).to_string().into_bytes()
        }
        Question::Delete { file } => {
            need(may.files, "keep files")?;
            std::fs::remove_file(inside(&dir, &file)?).map_err(|_| Error(format!("There is no file \"{file}\"")))?;
            vec![]
        }
        Question::Play { url, file } => {
            let f = match (url, file) {
                (Some(u), None) => {
                    let at = web::site(&u)?;
                    need(on(&at), &format!("reach {at}"))?;
                    let end = ending(u.split(['?', '#']).next().unwrap_or(""));
                    if !sound(&end) { return fail("That is no sound file") }
                    let f = std::env::temp_dir().join("kanade-heard").join(format!("{}.{end}", &sum(u.as_bytes())[..24]));
                    if !f.is_file() { into(&u, &f, 64 << 20)? }
                    f
                }
                (None, Some(n)) => { need(may.files, "keep files")?; inside(&dir, &n)? }
                _ => return fail("Give either `url` or `file`"),
            };
            kanade_engine::Sample::read(&f)?;
            lock(&d.face).hear = Some(f.clone());
            d.revision.fetch_add(1, Relaxed);
            vec![]
        }
        Question::AddSound { url, file, name, of } => {
            need(may.sounds, "add sounds")?;
            let end = ending(&name);
            if !sound(&end) && end != "zip" { return fail(format!("\"{name}\" does not end like a sound (.wav, .flac, .ogg, .mp3 ...), or .zip")) }
            if of.licence.trim().is_empty() { return fail("Say under which `licence` the sound is, or \"unknown\"") }
            let folder = s.fetched().join(crate::export::safe(&e.about.title()));
            let base = crate::export::safe(Path::new(&name).file_stem().unwrap_or_default().to_string_lossy().as_ref());
            let place = |n: usize, end: &str| folder.join(if n == 1 { format!("{base}{end}") } else { format!("{base} {n}{end}") });
            let free = |end: &str| (1..).map(|n| place(n, end)).find(|f| !f.exists()).ok_or_else(|| Error("No free name".into()));
            let to = if end == "zip" { free("")? } else { free(&format!(".{end}"))? };
            let part = if end == "zip" { folder.join(format!("{base}.fetched")) } else { to.clone() };
            match (&url, &file) {
                (Some(u), None) => { let at = web::site(u)?; need(on(&at), &format!("reach {at}"))?; into(u, &part, SOUND)? }
                (None, Some(n)) => { need(may.files, "keep files")?; std::fs::create_dir_all(&folder)?; std::fs::copy(inside(&dir, n)?, &part)?; }
                _ => return fail("Give either `url` or `file`"),
            }
            if end == "zip" {
                let n = unpack(&part, &to, &|n| { let x = ending(n); sound(&x) || matches!(x.as_str(), "txt" | "md" | "pdf") });
                let _ = std::fs::remove_file(&part);
                if n? == 0 { return fail("There are no sounds in it") }
            } else if !matches!(end.as_str(), "sf2" | "sfz") && let Err(e) = kanade_engine::Sample::read(&to) {
                let _ = std::fs::remove_file(&to);
                return Err(e);
            }
            s.everywhere_from(&to, Origin { of: vec![], title: if of.title.is_empty() { base } else { of.title }, maker: of.maker, licence: of.licence, link: of.link, note: of.note })?;
            let all = s.fetched();
            s.settings.change(|x| if !x.folders.contains(&all) { x.folders.push(all) });
            to.display().to_string().into_bytes()
        }
        Question::AddProgram { url, name, of } => {
            need(may.programs, "fetch programs")?;
            let at = web::site(&url)?;
            need(on(&at), &format!("reach {at}"))?;
            let end = ending(&name);
            if !matches!(end.as_str(), "exe" | "msi" | "zip") { return fail("A program ends in .exe, .msi or .zip") }
            let to = s.downloads.join("programs").join(format!("{}.{end}", crate::export::safe(Path::new(&name).file_stem().unwrap_or_default().to_string_lossy().as_ref())));
            into(&url, &to, SOUND)?;
            // Windows then looks at it before it starts, as at all that a browser has fetched.
            #[cfg(windows)]
            let _ = std::fs::write(format!("{}:Zone.Identifier", to.display()), format!("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={url}\r\n"));
            let a = Arrival { file: to.clone(), title: if of.title.is_empty() { name } else { of.title }, maker: of.maker, licence: of.licence, site: at, by: e.about.title() };
            let mut l = lock(&s.desks.arrivals);
            l.retain(|x| x.file != a.file);
            l.push(a);
            to.display().to_string().into_bytes()
        }
        Question::Tool { tool, mut args } => {
            need(may.songs, "work on songs")?;
            if beyond(&tool) { return fail(format!("Extensions cannot use the tool {tool}")) }
            if let Some(n) = song && !args.contains_key("song") && crate::tools::Server::takes_song(&tool) { args.insert("song".into(), json!(n)); }
            crate::tools::Server::new(s.clone()).direct(&tool, args, &Author::Agent(e.about.title().into()))?.text.into_bytes()
        }
    })
}

/// The panel as text, for assistants. What can be used is in brackets, with its name.
pub fn words(l: &[Item], values: &Map<String, Value>) -> String {
    fn line(i: &Item, v: &Map<String, Value>, deep: usize, out: &mut String) {
        let now = |id: &str| v.get(id).map_or("?".into(), |x| x.as_str().map_or_else(|| x.to_string(), |s| format!("\"{s}\"")));
        let pad = "  ".repeat(deep);
        let named = |l: &str| if l.is_empty() { String::new() } else { format!(" {l}") };
        let t = match i {
            Item::Heading { text } => format!("## {text}"),
            Item::Text { text, .. } => text.clone(),
            Item::Field { id, label, hint, secret, .. } => format!("[field {id}]{} = {}{}", named(label), if *secret { if now(id).len() > 2 { "(set, not shown)".into() } else { "(empty)".to_owned() } } else { now(id) }, if hint.is_empty() { String::new() } else { format!(" ({hint})") }),
            Item::Choice { id, label, options, .. } => format!("[choice {id}]{} = {}, of {}", named(label), now(id), options.join(" | ")),
            Item::Check { id, label, .. } => format!("[check {id}] {label} = {}", now(id)),
            Item::Slider { id, label, low, high, .. } => format!("[slider {id}]{} = {}, {low} to {high}", named(label), now(id)),
            Item::Button { id, label, off, hint, .. } => format!("[button {id}] {label}{}{}", if *off { " (off)" } else { "" }, if hint.is_empty() { String::new() } else { format!(" ({hint})") }),
            Item::Link { label, url } => format!("{label}: {url}"),
            Item::Progress { value } => format!("{:.0} % done", value * 100.0),
            Item::Line => "---".into(),
            Item::Row { items } | Item::Card { items } => {
                let mut inner = String::new();
                items.iter().for_each(|x| line(x, v, 0, &mut inner));
                // What lies beside each other stays on one line.
                let sep = if matches!(i, Item::Row { .. }) { "   " } else { "\n" };
                let l: Vec<&str> = inner.lines().collect();
                let body = l.join(sep).replace('\n', &format!("\n{pad}  "));
                if matches!(i, Item::Card { .. }) { format!("* {body}") } else { body }
            }
        };
        out.push_str(&pad);
        out.push_str(&t);
        out.push('\n');
    }
    let mut out = String::new();
    l.iter().for_each(|i| line(i, values, 0, &mut out));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_folder_has_no_way_out() {
        let d = Path::new("x");
        assert!(inside(d, "cache/list 1.json").is_ok() && inside(d, "Ä.txt").is_ok());
        for bad in ["", "../a", "a/../b", "/a", "a//b", "c:/a", "a\\b", ".hidden", "nul", "con.txt", "a/com1", "a.", "a "] { assert!(inside(d, bad).is_err(), "{bad}") }
    }

    #[test]
    fn a_panel_is_read_as_text() {
        let l: Vec<Item> = serde_json::from_value(json!([
            {"kind": "heading", "text": "Sounds"}, {"kind": "field", "id": "q", "label": "Search"}, {"kind": "field", "id": "key", "label": "Key", "secret": true},
            {"kind": "card", "items": [{"kind": "text", "text": "Taiko"}, {"kind": "row", "items": [{"kind": "button", "id": "hear:1", "label": "Listen"}, {"kind": "button", "id": "get:1", "label": "Download"}]}]}
        ])).unwrap();
        let t = words(&l, &Map::from_iter([("q".to_owned(), json!("drum")), ("key".to_owned(), json!("abc123"))]));
        assert_eq!(t, "## Sounds\n[field q] Search = \"drum\"\n[field key] Key = (set, not shown)\n* Taiko\n  [button hear:1] Listen   [button get:1] Download\n");
        assert!(Item::check(&[Item::Link { label: "x".into(), url: "file:///c:/".into() }], 0, &mut 0).is_err());
    }
}
