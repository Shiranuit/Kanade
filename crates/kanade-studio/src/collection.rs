//! A plain folder of songs that belong together, with what they share: themes, style sheets, sounds and recipes.
//! Everything in it is a readable file, to look at, copy and keep in git.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use kanade_core::theory::{self, Key};
use kanade_core::{Author, Content, Error, Id, Instrument, Note, PluginBlob, Project, Recipe, Result, Source, Track, compose, fail, file};
use kanade_export::{self as sound, listen};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::export::safe;
use crate::text::num;
use crate::{Studio, jobs, lock};

pub use kanade_export::listen::REGIONS;

/// The file that makes a folder a collection.
pub const FILE: &str = "collection.json";
/// Remembers beside exported files what they were made from.
const DONE: &str = "kanade-exported.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Head {
    pub name: String,
    pub notes: String,
}

/// A melody to use in several songs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub about: String,
    pub key: Option<String>,
    pub bpm: f64,
    pub beats_per_bar: u32,
    pub length: f64,
    /// One note a line: start, length, pitch, strength.
    pub notes: Vec<String>,
    /// How its loudness moves, as beats and dB.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loudness: Vec<(f64, f32)>,
}

/// What the songs of a mood or a place have in common.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub name: String,
    pub about: String,
    /// Slowest and fastest, in beats per minute.
    pub tempo: Option<[f64; 2]>,
    /// Scales such as "minor", or whole keys such as "D minor". Any when empty.
    pub keys: Vec<String>,
    pub beats_per_bar: Option<u32>,
    /// Words, one of which is in the name of every instrument. Any when empty.
    pub instruments: Vec<String>,
    /// Words that no instrument, effect or track has in its name, and rules in free words.
    pub avoid: Vec<String>,
    /// Quietest and loudest, in LUFS.
    pub loudness: Option<[f64; 2]>,
    /// Energy in each of the regions of hearing, in dB below the whole.
    pub tone: Option<[f32; 7]>,
}

/// An instrument with its effects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptSound {
    pub name: String,
    #[serde(default)]
    pub about: String,
    pub track: Track,
    /// Settings of plugins, by the number of their owner.
    #[serde(default)]
    pub plugins: BTreeMap<Id, (String, String)>,
}

/// Something kept in a folder of the collection, by its name.
pub trait Kind: Serialize + DeserializeOwned {
    const FOLDER: &str;
    const WORD: &str;
    fn name(&self) -> &str;
}
impl Kind for Theme { const FOLDER: &str = "themes"; const WORD: &str = "theme"; fn name(&self) -> &str { &self.name } }
impl Kind for Style { const FOLDER: &str = "styles"; const WORD: &str = "style sheet"; fn name(&self) -> &str { &self.name } }
impl Kind for KeptSound { const FOLDER: &str = "sounds"; const WORD: &str = "sound"; fn name(&self) -> &str { &self.name } }
impl Kind for Recipe { const FOLDER: &str = "recipes"; const WORD: &str = "recipe"; fn name(&self) -> &str { &self.name } }

#[derive(Debug, Clone, PartialEq)]
pub struct Collection {
    pub folder: PathBuf,
    pub head: Head,
}

/// How a theme is made to suit a song.
#[derive(Debug, Clone, Default)]
pub struct Fit {
    /// Instead of the key of the song.
    pub key: Option<Key>,
    /// Only move it, so that a melody in minor stays one.
    pub keep_scale: bool,
    /// Without a choice, those the instrument can play.
    pub octaves: Option<i32>,
    /// 2 is half as fast.
    pub stretch: Option<f64>,
}

/// What matters about a song among others.
#[derive(Debug, Clone)]
pub struct Facts {
    pub path: PathBuf,
    pub name: String,
    pub key: Option<Key>,
    pub bpm: f64,
    pub seconds: f64,
    pub style: Option<String>,
    pub themes: Vec<String>,
}

impl Theme {
    pub fn of(p: &Project, pattern: Id, name: &str) -> Result<Self> {
        let q = p.pattern(pattern)?;
        if q.notes.is_empty() { return fail(format!("{} has no notes", q.name)) }
        let key = p.key.or_else(|| theory::guess_keys(&q.notes).first().map(|k| k.0));
        let flats = key.is_some_and(|k| k.flats());
        let row = |n: &Note| format!("{} {} {} {} {}", exact(n.start), exact(n.length), theory::note_name(n.pitch, flats), n.velocity, n.bend.word()).trim_end().to_owned();
        Ok(Self { name: name.into(), about: String::new(), key: key.map(|k| k.name()), bpm: p.bpm(), beats_per_bar: p.beats_per_bar, length: q.length, notes: q.notes.iter().map(row).collect(), loudness: q.swell.clone() })
    }
    pub fn read_notes(&self) -> Result<Vec<Note>> {
        self.notes.iter().map(|l| {
            let bad = || Error(format!("\"{l}\" in the theme {} is not a note", self.name));
            let mut w: Vec<&str> = l.split_whitespace().collect();
            let bend = if w.len() == 5 { kanade_core::Bend::from_word(w.remove(4))? } else { Default::default() };
            let [start, length, pitch, strength] = w[..] else { return Err(bad()) };
            let n = |t: &str| t.parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(bad);
            Ok(Note { bend, ..Note::new(n(start)?, n(length)?.max(0.01), theory::parse_note(pitch)?, n(strength)?.clamp(1.0, 127.0) as u8) })
        }).collect()
    }
    /// The notes in another key.
    pub fn fitted(&self, to: Option<Key>, keep_scale: bool, octaves: i32) -> Result<Vec<Note>> {
        let mut notes = self.read_notes()?;
        if let (Some(from), Some(to)) = (self.key.as_deref().and_then(|k| Key::parse(k).ok()), to) { compose::fit(&mut notes, from, to, keep_scale) }
        notes.iter_mut().for_each(|n| n.pitch = (n.pitch as i32 + octaves * 12).clamp(0, 127) as u8);
        Ok(notes)
    }
}

/// A number as short as it can be without losing anything that matters.
fn exact(x: f64) -> String {
    let t = format!("{x:.6}");
    t.trim_end_matches('0').trim_end_matches('.').to_owned()
}

impl KeptSound {
    /// Files inside the collection are named from its folder, so that it can move.
    fn of(c: &Collection, p: &Project, track: Id, name: &str) -> Result<Self> {
        let mut t = p.track(track)?.clone();
        if t.is_bus() && track == kanade_core::MASTER { return fail("Master belongs to its song") }
        (t.mute, t.solo, t.frozen, t.layer) = (false, false, false, None);
        t.sends.clear();
        t.output = None;
        let mut q = Project { tracks: vec![t], ..Default::default() };
        file::each_path(&mut q, |f| if let Ok(r) = f.strip_prefix(&c.folder) { *f = r.to_owned() });
        let text = |b: &[u8]| base64::prelude::BASE64_STANDARD.encode(b);
        let plugins = file::plugins(&q).into_iter().map(|(id, r)| (id, (text(&r.state.component), text(&r.state.controller)))).collect();
        Ok(Self { name: name.into(), about: String::new(), track: q.tracks.remove(0), plugins })
    }
    /// Puts the sound on a track, or on a new one.
    pub fn put(&self, c: &Collection, p: &mut Project, onto: Option<Id>) -> Result<Id> {
        let mut q = Project { tracks: vec![self.track.clone()], ..Default::default() };
        file::each_path(&mut q, |f| if f.is_relative() { *f = c.folder.join(&*f) });
        for (id, (a, b)) in &self.plugins {
            let bytes = |t: &str| base64::prelude::BASE64_STANDARD.decode(t).map_err(|_| Error(format!("The settings of the sound {} are damaged", self.name)));
            file::set_plugin_state(&mut q, *id, Arc::new(PluginBlob { component: bytes(a)?, controller: bytes(b)? }));
        }
        let t = q.tracks.remove(0);
        let id = match (onto, &t.source) {
            (Some(id), Source::Instrument(i)) => {
                if p.track(id)?.instrument().is_none() { return fail(format!("{} holds no instrument, so it cannot take this sound", p.track(id)?.name)) }
                p.set_sound(id, (**i).clone())?;
                id
            }
            (Some(id), _) => { p.track(id)?; id }
            (None, _) => p.add_track(&p.free_track_name(&self.name), t.source.clone()),
        };
        let ids: Vec<Id> = t.effects.iter().map(|_| p.new_id()).collect();
        let k = p.track_mut(id)?;
        k.effects = t.effects;
        k.effects.iter_mut().zip(ids).for_each(|(e, id)| e.id = id);
        (k.gain_db, k.pan) = (t.gain_db, t.pan);
        p.tidy();
        Ok(id)
    }
}

impl Collection {
    pub fn open(folder: &Path) -> Result<Self> {
        let d = std::fs::read(folder.join(FILE)).map_err(|_| Error(format!("{} is not a collection: it has no {FILE}", folder.display())))?;
        Ok(Self { folder: folder.to_owned(), head: serde_json::from_slice(&d).map_err(|e| Error(format!("{FILE} in {} cannot be read: {e}", folder.display())))? })
    }
    pub fn create(folder: &Path, name: &str) -> Result<Self> {
        if folder.join(FILE).exists() { return fail(format!("{} is a collection already", folder.display())) }
        if !folder.is_absolute() { return fail("Give a full path") }
        std::fs::create_dir_all(folder)?;
        let name = if name.trim().is_empty() { folder.file_name().unwrap_or_default().to_string_lossy().into_owned() } else { name.trim().into() };
        let c = Self { folder: folder.to_owned(), head: Head { name, notes: String::new() } };
        c.save()?;
        Ok(c)
    }
    pub fn save(&self) -> Result<()> {
        put(&self.folder.join(FILE), &self.head)
    }
    /// The collection a file lies in.
    pub fn around(path: &Path) -> Option<Self> {
        path.ancestors().skip(1).find(|f| f.join(FILE).is_file()).and_then(|f| Self::open(f).ok())
    }

    /// Every song in the folder and those below.
    pub fn songs(&self) -> Vec<PathBuf> {
        fn look(folder: &Path, deep: usize, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') { continue }
                if file::is_song(&path) { out.push(path) } else if path.is_dir() && deep > 0 { look(&path, deep - 1, out) }
            }
        }
        let mut out = vec![];
        look(&self.folder, 6, &mut out);
        out.sort();
        out
    }

    pub fn list<T: Kind>(&self) -> Vec<T> {
        let mut out: Vec<T> = std::fs::read_dir(self.folder.join(T::FOLDER)).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()).collect();
        out.sort_by_key(|x| x.name().to_lowercase());
        out
    }
    pub fn get<T: Kind>(&self, name: &str) -> Result<T> {
        let path = self.place::<T>(name);
        if let Ok(d) = std::fs::read(&path) { return serde_json::from_slice(&d).map_err(|e| Error(format!("{} cannot be read: {e}", path.display()))) }
        let all = self.list::<T>();
        let names: Vec<String> = all.iter().map(|x| x.name().to_owned()).collect();
        all.into_iter().find(|x| x.name().eq_ignore_ascii_case(name)).ok_or_else(|| Error(format!("The collection has no {} \"{name}\". There are: {}", T::WORD, if names.is_empty() { "none".into() } else { names.join(", ") })))
    }
    pub fn keep<T: Kind>(&self, x: &T) -> Result<()> {
        if x.name().trim().is_empty() { return fail(format!("The {} needs a name", T::WORD)) }
        put(&self.place::<T>(x.name()), x)
    }
    pub fn remove<T: Kind>(&self, name: &str) -> Result<()> {
        let x: T = self.get(name)?;
        Ok(std::fs::remove_file(self.place::<T>(x.name()))?)
    }
    fn place<T: Kind>(&self, name: &str) -> PathBuf {
        self.folder.join(T::FOLDER).join(format!("{}.json", safe(name)))
    }
}

fn put(path: &Path, x: &impl Serialize) -> Result<()> {
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)? }
    let mut d = serde_json::to_vec_pretty(x).map_err(|e| Error(e.to_string()))?;
    d.push(b'\n');
    Ok(std::fs::write(path, d)?)
}

/// The words by which instruments are recognised: names of the track, the instrument, its file and its effects.
fn names_in(p: &Project, t: &Track) -> String {
    let sound = match &t.source { Source::Instrument(i) => crate::text::instrument(i), _ => String::new() };
    let mut q = Project { tracks: vec![t.clone()], ..Default::default() };
    let mut files = String::new();
    file::each_path(&mut q, |f| files += &format!(" {}", f.file_stem().unwrap_or_default().to_string_lossy()));
    let clips = p.clips.iter().filter(|c| c.track == t.id).filter_map(|c| if let Content::Audio { path, .. } = &c.content { path.file_stem() } else { None }).map(|f| f.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
    format!("{} {sound}{files} {clips} {}", t.name, t.effects.iter().map(|e| e.kind.name()).collect::<Vec<_>>().join(" ")).to_lowercase()
}

impl Style {
    /// What of a song does not fit, in words, with the tracks it is about. `sound` is the finished song.
    pub fn compare(&self, p: &Project, heard: Option<(&kanade_engine::render::Stereo, u32)>) -> Result<Vec<(String, Vec<Id>)>> {
        let mut out = vec![];
        let own = format!("the style {}", self.name);
        if let Some([a, b]) = self.tempo && let Some(t) = p.tempo.iter().find(|t| t.bpm < a - 0.05 || t.bpm > b + 0.05) {
            out.push((format!("The tempo of {} lies outside {own}: {} to {}", num(t.bpm), num(a), num(b)), vec![]));
        }
        if let Some(k) = p.key.filter(|_| !self.keys.is_empty()) {
            let fits = |t: &String| Key::parse(t).is_ok_and(|x| x == k) || Key::parse(&format!("C {t}")).is_ok_and(|x| x.scale == k.scale);
            if !self.keys.iter().any(fits) { out.push((format!("The key {} is not one of {own}: {}", k.name(), self.keys.join(", ")), vec![])) }
        }
        if let Some(n) = self.beats_per_bar.filter(|n| *n != p.beats_per_bar) { out.push((format!("Bars have {} beats, in {own} {n}", p.beats_per_bar), vec![])) }
        let has = |w: &str, list: &[String]| list.iter().find(|x| x.len() > 2 && w.contains(&x.to_lowercase())).cloned();
        for t in p.rows() {
            let w = names_in(p, t);
            if let Some(x) = has(&w, &self.avoid) { out.push((format!("{} uses \"{x}\", which {own} avoids", t.name), vec![t.id])) }
            else if !self.instruments.is_empty() && has(&w, &self.instruments).is_none() { out.push((format!("{} is not among the instruments of {own}: {}", t.name, self.instruments.join(", ")), vec![t.id])) }
        }
        if let Some((x, rate)) = heard {
            let l = sound::loudness(x, rate)?.integrated;
            if let Some([a, b]) = self.loudness && (l < a - 0.5 || l > b + 0.5) { out.push((format!("The loudness of {l:.1} LUFS lies outside {own}: {} to {}", num(a), num(b)), vec![])) }
            if let Some(tone) = &self.tone {
                let mine = listen::balance(x, rate);
                let off: Vec<String> = listen::REGIONS.iter().zip(mine.iter().zip(tone)).filter(|(_, (a, b))| a.max(**b) > -30.0 && (*a - *b).abs() > 6.0).map(|(r, (a, b))| format!("{} {:+.0} dB", r.0, a - b)).collect();
                if !off.is_empty() { out.push((format!("The tone differs from {own}: {}", off.join(", ")), vec![])) }
            }
        }
        Ok(out)
    }
}

/// How well one song follows another: smaller is better. And why, in words.
pub fn follows(a: &Facts, b: &Facts) -> (f64, String) {
    let speed = (b.bpm / a.bpm).log2();
    // Twice as fast feels like the same walk.
    let double = if (speed - speed.round()).abs() < 0.12 { speed.round() } else { 0.0 };
    let step = speed - double;
    let tempo = match (double as i32, ((2f64.powf(step) - 1.0) * 100.0).round() as i32) {
        (0, 0) => "same tempo".into(),
        (0, x) => format!("{}% {}", x.abs(), if x > 0 { "faster" } else { "slower" }),
        (n, _) => if n > 0 { "about twice the tempo".into() } else { "about half the tempo".into() },
    };
    let (far, key) = match (a.key, b.key) {
        (Some(x), Some(y)) => {
            let d = (y.major() as i32 - x.major() as i32) * 7 % 12;
            let d = d.rem_euclid(12).min((-d).rem_euclid(12));
            (d as f64, match d { 0 if x == y => "same key".into(), 0 => "same notes".into(), 1 => "a close key".into(), 2 => "a fairly close key".into(), _ => "a distant key".to_owned() })
        }
        _ => (2.5, "key unknown".into()),
    };
    (far + step.abs() * 14.0 + if double != 0.0 { 1.0 } else { 0.0 }, format!("{key}, {tempo}"))
}

/// When a song was changed and its size. For a folder of text, the newest and all of its files.
fn age(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    if m.is_file() { return Some((m.modified().ok()?, m.len())) }
    let inside = [path.to_owned(), path.join("tracks"), path.join("patterns")].into_iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file());
    inside.filter_map(|m| Some((m.modified().ok()?, m.len()))).fold(None, |a: Option<(std::time::SystemTime, u64)>, b| Some(a.map_or(b, |a| (a.0.max(b.0), a.1 + b.1))))
}

impl Studio {
    /// The song in a file, as it is on screen if it is open.
    pub fn look(&self, path: &Path) -> Result<Arc<Project>> {
        match self.workspace.at(path) { Some(s) => self.current(s.id), None => Ok(Arc::new(self.workspace.read(path)?)) }
    }

    pub fn facts(&self, c: &Collection) -> Vec<Facts> {
        c.songs().into_iter().filter_map(|path| {
            let m = age(&path)?;
            let open = self.workspace.at(&path);
            if open.is_none() && let Some(x) = lock(&self.facts).get(&path).filter(|x| (x.0, x.1) == m) { return Some(x.2.clone()) }
            let p = match &open { Some(s) => s.project(), None => Arc::new(self.workspace.read(&path).ok()?) };
            let mut themes: Vec<String> = p.patterns.iter().filter_map(|q| q.theme.clone()).collect();
            themes.sort();
            themes.dedup();
            let guess = || theory::guess_keys(&kanade_core::midi::heard(&p)).first().map(|k| k.0);
            let f = Facts { name: p.name.clone(), key: p.key.or_else(guess), bpm: p.bpm(), seconds: p.clock().seconds(p.end()), style: p.style.clone(), themes, path: path.clone() };
            if open.is_none() { lock(&self.facts).insert(path, (m.0, m.1, f.clone())); }
            Some(f)
        }).collect()
    }

    /// The collection a song belongs to, once it is saved there.
    pub fn collection_of(&self, song: kanade_core::SongId) -> Result<Collection> {
        let path = self.song(self.main_of(song))?.lock().path.clone();
        path.as_deref().and_then(Collection::around).ok_or_else(|| Error("This song is in no collection. Save it into the folder of one first".into()))
    }
    /// The style sheet a song follows, if its collection has it.
    pub fn style_of(&self, song: kanade_core::SongId, p: &Project) -> Option<Style> {
        self.collection_of(song).ok()?.get(p.style.as_ref()?).ok()
    }

    /// Keeps a pattern as a theme. The pattern remembers it.
    pub fn keep_theme(&self, by: &Author, c: &Collection, song: kanade_core::SongId, pattern: Id, name: &str, about: &str) -> Result<()> {
        let mut t = Theme::of(&*self.song(song)?.project(), pattern, name)?;
        t.about = about.into();
        c.keep(&t)?;
        self.edit(song, by, &format!("Keep the theme {name}"), |p| { p.pattern_mut(pattern)?.theme = Some(name.into()); Ok(()) })
    }
    /// Places a theme at a beat, fitted to the song. Returns the new pattern and its clip.
    pub fn place_theme(&self, by: &Author, c: &Collection, song: kanade_core::SongId, name: &str, track: Id, beat: f64, fit: &Fit) -> Result<(Id, Id)> {
        let t: Theme = c.get(name)?;
        self.edit(song, by, &format!("Place the theme {}", t.name), |p| {
            let Some(i) = p.track(track)?.instrument() else { return fail(format!("{} holds no instrument, so it plays no melody", p.track(track)?.name)) };
            // Twice as fast or slow when that keeps its pace better.
            let ratio = p.clock().bpm_at(beat) / if t.bpm > 0.0 { t.bpm } else { p.bpm() };
            let stretch = fit.stretch.unwrap_or(if ratio > 1.5 { 2.0 } else if ratio < 0.67 { 0.5 } else { 1.0 });
            if !(stretch > 0.01 && stretch < 100.0) { return fail("`stretch` must lie between 0.01 and 100") }
            let mut notes = t.fitted(fit.key.or(p.key), fit.keep_scale, fit.octaves.unwrap_or(0))?;
            if fit.octaves.is_none() && let Instrument::Sampler { zones, .. } = &**i {
                let missed = |o: i32| notes.iter().filter(|n| { let k = n.pitch as i32 + o * 12; !zones.iter().any(|z| (z.low_key as i32..=z.high_key as i32).contains(&k)) }).count();
                let o = [0, 1, -1, 2, -2, 3, -3].into_iter().min_by_key(|o| missed(*o)).unwrap_or(0);
                notes.iter_mut().for_each(|n| n.pitch = (n.pitch as i32 + o * 12).clamp(0, 127) as u8);
            }
            notes.iter_mut().for_each(|n| (n.start, n.length) = (n.start * stretch, n.length * stretch));
            let length = (t.length * stretch).max(0.25);
            let id = p.add_pattern(&p.free_name(&t.name), length);
            let q = p.pattern_mut(id)?;
            (q.notes, q.theme) = (notes, Some(t.name.clone()));
            q.set_swell(t.loudness.iter().map(|x| (x.0 * stretch, x.1)).collect())?;
            q.sort();
            let clip = p.add_clip(track, beat, length, Content::Pattern { pattern: id })?;
            Ok((id, clip))
        })
    }

    /// A style sheet that describes a song.
    pub fn style_like(&self, song: kanade_core::SongId, name: &str) -> Result<Style> {
        let p = self.current(song)?;
        let r = self.render(song, &kanade_engine::Request { rate: 48000, ..Default::default() }, |_| {})?;
        let l = sound::loudness(&r.sound, r.rate)?.integrated.round();
        let (a, b) = p.tempo.iter().fold((f64::MAX, 0f64), |x, t| (x.0.min(t.bpm), x.1.max(t.bpm)));
        let mut instruments: Vec<String> = p.rows().map(|t| t.name.clone()).collect();
        instruments.dedup();
        Ok(Style {
            name: name.into(),
            about: String::new(),
            tempo: Some([(a * 0.9).round(), (b * 1.1).round()]),
            keys: p.key.iter().map(|k| k.scale.name().to_owned()).collect(),
            beats_per_bar: Some(p.beats_per_bar),
            instruments,
            avoid: vec![],
            loudness: Some([l - 3.0, l + 3.0]).filter(|_| l > -70.0),
            tone: Some(listen::balance(&r.sound, r.rate).map(|x| (x * 10.0).round() / 10.0)),
        })
    }
    pub fn keep_sound(&self, c: &Collection, song: kanade_core::SongId, track: Id, name: &str, about: &str) -> Result<()> {
        let mut x = KeptSound::of(c, &*self.current(song)?, track, name)?;
        x.about = about.into();
        c.keep(&x)
    }

    /// Writes every song that has changed since it was last written there. Returns what was done, in words.
    pub fn export_collection(&self, c: &Collection, to: &Path, recipe: Option<&str>, all: bool) -> Result<String> {
        if !to.is_absolute() { return fail("Give a full path") }
        let shared = recipe.map(|n| c.get::<Recipe>(n));
        std::fs::create_dir_all(to)?;
        let list = to.join(DONE);
        let mut done: BTreeMap<String, String> = std::fs::read(&list).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let songs = c.songs();
        if songs.is_empty() { return fail("The collection has no songs yet") }
        let (mut t, mut same) = (String::new(), 0);
        for (i, path) in songs.iter().enumerate() {
            let n = songs.len() as f32;
            if !jobs::tell(i as f32 / n) { return fail("Stopped") }
            let name = path.strip_prefix(&c.folder).unwrap_or(path).with_extension("").to_string_lossy().replace(['\\', '/'], " - ");
            let one = || -> Result<Option<String>> {
                let p = self.look(path)?;
                let r = match (&shared, recipe) {
                    (Some(Ok(r)), _) => r.clone(),
                    // Not in the collection, but perhaps in the song.
                    (Some(Err(e)), Some(n)) => p.recipes.iter().find(|r| r.name.eq_ignore_ascii_case(n)).cloned().ok_or_else(|| e.clone())?,
                    _ => p.recipes.first().cloned().unwrap_or_default(),
                };
                let mut q = (*p).clone();
                q.comments.clear();
                let mut h = DefaultHasher::new();
                (serde_json::to_string(&q).unwrap_or_default(), serde_json::to_string(&r).unwrap_or_default(), env!("CARGO_PKG_VERSION")).hash(&mut h);
                file::plugins(&q).iter().for_each(|(_, r)| (&r.state.component, &r.state.controller).hash(&mut h));
                let mark = format!("{:016x}", h.finish());
                let out = to.join(format!("{name}.{}", r.ending));
                if !all && done.get(&name) == Some(&mark) && (out.exists() || !r.mix) { return Ok(None) }
                crate::export::export_project(self, &p, &r, &out, true, |x| jobs::tell((i as f32 + x) / n))?;
                Ok(Some(mark))
            };
            match one() {
                Ok(Some(mark)) => {
                    t += &format!("Wrote {name}\n");
                    done.insert(name, mark);
                    put(&list, &done)?;
                }
                Ok(None) => same += 1,
                Err(_) if !jobs::go_on() => return fail("Stopped"),
                Err(e) => t += &format!("PROBLEM with {name}: {e}\n"),
            }
        }
        if same > 0 { t += &format!("{same} had not changed") }
        Ok(t)
    }
}


/// The best songs to play after this one, best first, with the reason.
pub fn next<'a>(songs: &'a [Facts], after: &Facts) -> Vec<(&'a Facts, String)> {
    let mut list: Vec<(&Facts, f64, String)> = songs.iter().filter(|x| x.path != after.path).map(|x| { let (f, why) = follows(after, x); (x, f, why) }).collect();
    list.sort_by(|a, b| a.1.total_cmp(&b.1));
    list.into_iter().map(|x| (x.0, x.2)).collect()
}

/// In words, for agents.
pub fn words(s: &Studio, c: &Collection, song: Option<&Path>) -> String {
    let songs = s.facts(c);
    let mut t = format!("{} ({})\n", c.head.name, c.folder.display());
    if !c.head.notes.is_empty() { t += &format!("Notes: {}\n", c.head.notes) }
    t += "SONGS\n";
    for x in &songs {
        t += &format!("  {}: {}, {} bpm, {} s{}{}  {}\n", x.name, x.key.map_or("key unknown".into(), Key::name), num(x.bpm), num(x.seconds.round()), x.style.as_ref().map_or(String::new(), |n| format!(", style {n}")), if x.themes.is_empty() { String::new() } else { format!(", themes {}", x.themes.join(", ")) }, x.path.strip_prefix(&c.folder).unwrap_or(&x.path).display());
    }
    for x in &songs {
        if song.is_some_and(|p| p != x.path) { continue }
        let list: Vec<String> = next(&songs, x).into_iter().take(if song.is_some() { 6 } else { 2 }).map(|(y, why)| format!("{} ({why})", y.name)).collect();
        if !list.is_empty() { t += &format!("  After {}: {}\n", x.name, list.join("; ")) }
    }
    let about = |t: &str| if t.is_empty() { String::new() } else { format!(". {t}") };
    let some = |t: &mut String, title: &str, list: Vec<String>| if !list.is_empty() { *t += &format!("{title}\n{}\n", list.join("\n")) };
    some(&mut t, "THEMES", c.list::<Theme>().iter().map(|x| {
        let used: Vec<&str> = songs.iter().filter(|s| s.themes.contains(&x.name)).map(|s| s.name.as_str()).collect();
        let first: Vec<&str> = x.notes.iter().take(8).filter_map(|n| n.split(' ').nth(2)).collect();
        format!("  {}: {}, {} beats at {} bpm, begins {}{}{}", x.name, x.key.as_deref().unwrap_or("key unknown"), num(x.length), num(x.bpm), first.join(" "), if used.is_empty() { String::new() } else { format!(", used in {}", used.join(", ")) }, about(&x.about))
    }).collect());
    some(&mut t, "SOUNDS", c.list::<KeptSound>().iter().map(|x| format!("  {}: {}{}{}", x.name, match &x.track.source { Source::Instrument(i) => crate::text::instrument(i), Source::Recordings => "for recordings".into(), Source::Bus => "shared track".into() }, x.track.effects.iter().map(|e| format!(", {}", e.kind.name())).collect::<String>(), about(&x.about))).collect());
    some(&mut t, "STYLE SHEETS", c.list::<Style>().iter().map(|x| {
        let mut v = serde_json::to_value(x).unwrap_or_default();
        crate::text::round(&mut v);
        if let Some(o) = v.as_object_mut() { o.retain(|k, v| k != "name" && !v.is_null() && v.as_array().is_none_or(|l| !l.is_empty()) && v.as_str() != Some("")) }
        format!("  {}: {v}", x.name)
    }).collect());
    some(&mut t, "RECIPES", c.list::<Recipe>().iter().map(|x| format!("  {}", x.name)).collect());
    t
}
