//! Sounds that are ready to use: those that come with Kanade, those the user keeps, and installed extensions.
//! All of them are patches, so each can be opened, looked at and changed.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use kanade_core::extension::{self, Extension};
use kanade_core::{Content, EffectKind, Error, Id, Instrument, Note, Patch, Project, Result, Source, fail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Studio, lock};

#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    pub group: String,
    /// Within a collection of recordings: strings, winds and so on.
    pub family: String,
    pub effect: bool,
    pub patch: Patch,
    /// Its file, when the user kept it.
    pub own: Option<PathBuf>,
}

/// How a kept sound lies on the disk.
#[derive(Serialize, Deserialize)]
struct Kept {
    #[serde(default)]
    effect: bool,
    sound: Patch,
}

pub const OWN: &str = "Your own";

macro_rules! library {
    ($($name:literal, $file:literal, $effect:literal;)*) => { [$(($name, include_str!(concat!("../../../library/", $file, ".json")), $effect)),*] };
}
/// Real instruments, whose recordings may have to be fetched, and what comes with Kanade. The groups are in this order in the browser.
static LIBRARY: LazyLock<Vec<Ready>> = LazyLock::new(|| {
    let all = library! {
        "Keys", "keys", false;
        "Plucked strings", "plucks", false;
        "Bowed strings", "strings", false;
        "Winds", "winds", false;
        "Voices", "voices", false;
        "Bells and metal", "bells", false;
        "Pads", "pads", false;
        "Leads", "leads", false;
        "Basses", "basses", false;
        "Drums", "drums", false;
        "Game sounds", "game", false;
        "Space and echo", "space", true;
        "Colour and movement", "colour", true;
    };
    let real = crate::sources::all().iter().flat_map(|s| s.instruments.iter().map(|i| Ready { group: s.title.clone(), family: i.family.clone(), effect: false, patch: i.sound(), own: None }));
    real.chain(all.into_iter().flat_map(|(group, text, effect)| {
        let list: Vec<Patch> = serde_json::from_str(text).unwrap_or_default();
        list.into_iter().map(move |patch| Ready { group: group.into(), family: String::new(), effect, patch, own: None })
    })).collect()
});

/// The extensions that come with Kanade.
const PROGRAMS: [(&str, &[u8]); 3] = [("sound_finder", include_bytes!("../../../extensions/ready/sound_finder.wasm")), ("free_instruments", include_bytes!("../../../extensions/ready/free_instruments.wasm")), ("fold", include_bytes!("../../../extensions/ready/fold.wasm"))];

impl Ready {
    pub fn instrument(&self) -> Option<Instrument> {
        (!self.effect).then(|| Instrument::Patch(self.patch.clone()))
    }
    pub fn kind(&self) -> Option<EffectKind> {
        self.effect.then(|| EffectKind::Patch(self.patch.clone()))
    }
    /// The lowest and highest key it was recorded for, if it plays recordings.
    pub fn keys(&self) -> Option<(u8, u8)> {
        self.patch.parts.iter().filter_map(|q| Some(kanade_engine::packs::about(q.kind.set()?)?.keys())).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }
    /// Does it have all of these words, in small letters, somewhere in what is said about it?
    pub fn fits(&self, words: &[String]) -> bool {
        let text = format!("{} {} {} {} {}", self.patch.name, self.group, self.family, self.patch.about, self.patch.tags.join(" ")).to_lowercase();
        words.iter().all(|w| text.contains(w.as_str()))
    }
}

fn file_name(name: &str) -> Result<String> {
    let n: String = name.trim().chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c }).take(80).collect();
    let n = n.trim_matches([' ', '.']).to_owned();
    if n.is_empty() { fail("Give the sound a name") } else { Ok(n) }
}

/// Makes the extensions usable that come with Kanade and those in the user's folder. What is wrong with any is said.
pub(crate) fn prepare(folder: &Path) -> Vec<String> {
    kanade_engine::extension::prepare();
    let mut wrong: Vec<String> = PROGRAMS.iter().filter_map(|(n, code)| extension::put(code, None).err().map(|e| format!("{n}: {e}"))).collect();
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wasm" || e == "wat")).collect();
    files.sort();
    for f in files {
        if let Err(e) = std::fs::read(&f).map_err(Error::from).and_then(|code| extension::put(&code, Some(f.clone()))) { wrong.push(format!("{}: {e}", f.display())) }
    }
    wrong
}

pub fn comes_with_kanade(e: &Extension) -> bool {
    e.file.is_none() && PROGRAMS.iter().any(|p| p.0 == e.about.name)
}

/// The patch of a track or an effect, and whether it is an effect.
pub fn patch_of(p: &Project, owner: Id) -> Result<(&Patch, bool)> {
    if let Ok(t) = p.track(owner) {
        return match t.instrument().map(|i| &**i) { Some(Instrument::Patch(x)) => Ok((x, false)), _ => fail(format!("{} is not made of boxes", t.name)) };
    }
    match p.effects().find(|e| e.id == owner).map(|e| &*e.kind) { Some(EffectKind::Patch(x)) => Ok((x, true)), Some(k) => fail(format!("{} is not made of boxes", k.name())), None => fail(format!("There is no track or effect {owner}")) }
}
pub fn patch_mut(p: &mut Project, owner: Id) -> Result<(&mut Patch, bool)> {
    patch_of(p, owner)?;
    if p.track(owner).is_ok() {
        return match p.sound_mut(owner)? { Instrument::Patch(x) => Ok((x, false)), _ => fail("This sound is not made of boxes") };
    }
    match Arc::make_mut(&mut p.effect_mut(owner)?.kind) { EffectKind::Patch(x) => Ok((x, true)), _ => fail("This effect is not made of boxes") }
}

/// A tiny song that shows what a sound is like: a few notes that suit it, or a plain tune through an effect.
pub fn taste(r: &Ready) -> Result<Project> {
    let mut p = Project::default();
    for x in &mut p.tempo { x.bpm = 96.0 }
    let kit = r.patch.name.contains("kit");
    // Start, length and key of each note.
    let things: Vec<(f64, f64, u8)>;
    let notes: &[(f64, f64, u8)] = match r.group.as_str() {
        // A few of the things on its keys.
        _ if let Some(n) = crate::sources::names(&r.patch) => {
            let keys: Vec<u8> = n.keys().copied().collect();
            things = (0..8).map(|i| (i as f64 * 0.75, 0.75, keys[(i * keys.len() / 8).min(keys.len() - 1)])).collect();
            &things
        }
        _ if kit => &[(0.0, 0.5, 36), (0.0, 0.5, 42), (0.5, 0.5, 42), (1.0, 0.5, 38), (1.0, 0.5, 42), (1.5, 0.5, 46), (2.0, 0.5, 36), (2.5, 0.5, 36), (3.0, 0.5, 38), (3.5, 0.5, 45), (4.0, 1.0, 49)],
        "Drums" => &[(0.0, 0.5, 48), (1.0, 0.5, 48), (1.5, 0.5, 48), (2.0, 0.5, 55), (3.0, 1.0, 43)],
        "Basses" => &[(0.0, 1.0, 38), (1.0, 0.5, 38), (1.5, 0.5, 45), (2.0, 2.0, 41)],
        "Pads" | "Voices" => &[(0.0, 4.0, 50), (0.0, 4.0, 57), (0.0, 4.0, 65), (0.0, 4.0, 69)],
        "Game sounds" => &[(0.0, 2.0, 60)],
        _ if r.patch.name.starts_with("Low") => &[(0.0, 1.5, 38), (1.5, 0.5, 40), (2.0, 2.5, 45)],
        _ => &[(0.0, 1.0, 62), (1.0, 0.5, 65), (1.5, 0.5, 67), (2.0, 2.5, 69)],
    };
    let source = match r.instrument() {
        Some(i) => i,
        None => {
            let Some(plain) = LIBRARY.iter().find(|x| x.patch.name == "Koto").or_else(|| LIBRARY.iter().find(|x| !x.effect)).and_then(Ready::instrument) else { return fail("There is no sound to try it with") };
            plain
        }
    };
    // In the middle of what it can play.
    let by = r.keys().filter(|_| crate::sources::names(&r.patch).is_none()).map_or(0, |(low, high)| {
        let (least, most) = notes.iter().fold((127, 0), |a, n| (a.0.min(n.2 as i32), a.1.max(n.2 as i32)));
        ((low as i32 + high as i32 - least - most) as f32 / 24.0 - 0.1).round() as i32 * 12
    });
    let t = p.add_track("Listen", Source::Instrument(Arc::new(source)));
    if let Some(k) = r.kind() { p.add_effect(t, k, None)?; }
    let q = p.add_pattern("Listen", 8.0);
    p.pattern_mut(q)?.notes = notes.iter().map(|&(start, length, pitch)| Note { start, length, pitch: (pitch as i32 + by).clamp(0, 127) as u8, velocity: 96, bend: Default::default() }).collect();
    p.add_clip(t, 0.0, 8.0, Content::Pattern { pattern: q })?;
    Ok(p)
}

/// Says how a patch is made, and what each box gives while a note is held.
pub fn describe(x: &Patch, effect: bool, key: u8, seconds: f32) -> Result<String> {
    let mut library = kanade_engine::Library::new(48000);
    let scope = kanade_engine::patch::look(x, effect, key, seconds, |f| library.sample(f))?;
    let wires = x.wires();
    let mut t = format!("{} ({}, up to {} notes at once){}\n", x.name, if effect { "effect" } else { "instrument" }, x.voices, if x.about.is_empty() { String::new() } else { format!(": {}", x.about) });
    if effect { t = t.replacen(&format!(", up to {} notes at once", x.voices), "", 1) }
    for k in &x.knobs {
        let _ = write!(t, "{}: knob, {} ({} to {})", k.name, k.value, k.low, k.high);
        t += if wires.iter().any(|w| w.from == k.name) { "\n" } else { ". NOT USED\n" };
    }
    let given = |i: usize| {
        let v = scope.read(i);
        let (low, high) = v.range();
        let short = |v: f32| if v.abs() >= 100.0 { format!("{v:.0}") } else if v.abs() >= 1.0 { format!("{v:.2}") } else { format!("{v:.3}") };
        if low == 0.0 && high == 0.0 { "gives NOTHING".to_owned() }
        else if v.slow() { format!("moves from {} to {}", short(low), short(high)) }
        else {
            let rms = (v.close.iter().map(|x| x * x).sum::<f32>() / v.close.len().max(1) as f32).sqrt();
            format!("sounds, peak {}{}", short(low.abs().max(high)), if rms > 1e-5 { format!(", {:.0} dB at the end", 20.0 * rms.log10()) } else { ", silent at the end".into() })
        }
    };
    for (i, p) in x.parts.iter().enumerate() {
        let mut v = serde_json::to_value(&p.kind).unwrap_or_default();
        let kind = match &p.kind { kanade_core::patch::PartKind::Extension { extension, .. } => { let n = extension.clone(); v = v["inputs"].clone(); n } k => k.key().to_owned() };
        let values: Vec<String> = v.as_object().map(|o| o.iter().filter(|(k, _)| *k != "part").map(|(k, v)| format!("{k} = {}", match v { Value::String(t) => t.clone(), Value::Number(n) if n.is_f64() => format!("{}", n.as_f64().unwrap_or(0.0) as f32), v => v.to_string() })).collect()).unwrap_or_default();
        let _ = writeln!(t, "{}: {kind} {{{}}} {}{}", p.name, values.join(", "), given(i), if wires.iter().any(|w| kanade_core::graph::owner(&w.from) == p.name) { "" } else { ". NOT CONNECTED to anything" });
    }
    let _ = write!(t, "out: {}{} {}", x.out.text(), x.right.as_ref().map_or(String::new(), |r| format!(" on the left, {} on the right;", r.text())), given(x.parts.len()));
    if let Some(r) = x.room { let _ = write!(t, "\nroom {{amount = {}, seconds = {}, soft = {}}}", r.amount, r.seconds, r.soft); }
    Ok(t)
}

impl Studio {
    /// Every sound that is ready to use, the user's own first.
    pub fn ready(&self) -> Arc<Vec<Ready>> {
        let mut known = lock(&self.sounds);
        if let Some(k) = &*known { return k.clone() }
        let mut own: Vec<Ready> = std::fs::read_dir(&self.own_sounds).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).filter_map(|f| {
            let k: Kept = serde_json::from_slice(&std::fs::read(&f).ok()?).ok()?;
            Some(Ready { group: OWN.into(), family: String::new(), effect: k.effect, patch: k.sound, own: Some(f) })
        }).collect();
        own.sort_by_key(|r| r.patch.name.to_lowercase());
        own.extend(LIBRARY.iter().cloned());
        known.insert(Arc::new(own)).clone()
    }
    /// The ready-made sound with this name. The user's own come first.
    pub fn ready_named(&self, name: &str, effect: bool) -> Result<Ready> {
        let all = self.ready();
        if let Some(r) = all.iter().find(|r| r.effect == effect && r.patch.name.eq_ignore_ascii_case(name.trim())) { return Ok(r.clone()) }
        let words: Vec<String> = name.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let near: Vec<&str> = all.iter().filter(|r| r.effect == effect && words.iter().any(|w| r.fits(std::slice::from_ref(w)))).take(8).map(|r| r.patch.name.as_str()).collect();
        fail(format!("There is no ready-made {} \"{name}\". {}", if effect { "effect" } else { "sound" }, if near.is_empty() { "List them with sounds_find, without a path".into() } else { format!("Near it: {}", near.join(", ")) }))
    }
    /// Keeps a sound for other songs. One of the same name that the user kept before gives way.
    pub fn keep_ready(&self, patch: &Patch, effect: bool) -> Result<PathBuf> {
        patch.program(effect)?;
        std::fs::create_dir_all(&self.own_sounds)?;
        let file = self.own_sounds.join(format!("{}.json", file_name(&patch.name)?));
        std::fs::write(&file, serde_json::to_vec_pretty(&Kept { effect, sound: patch.clone() }).map_err(|e| Error(e.to_string()))?)?;
        *lock(&self.sounds) = None;
        Ok(file)
    }
    /// Takes a kept sound away. Songs that use it have it themselves.
    pub fn drop_sound(&self, name: &str) -> Result<()> {
        let all = self.ready();
        let Some(f) = all.iter().find(|r| r.own.is_some() && r.patch.name.eq_ignore_ascii_case(name.trim())).and_then(|r| r.own.clone()) else { return fail(format!("You keep no sound called \"{name}\"")) };
        std::fs::remove_file(f)?;
        *lock(&self.sounds) = None;
        Ok(())
    }
    /// Installs an extension for all songs: a WebAssembly program, or one written as WebAssembly text.
    pub fn install(&self, code: &[u8]) -> Result<Arc<Extension>> {
        let about = extension::read(code)?;
        std::fs::create_dir_all(&self.extensions)?;
        let ending = |binary: bool| if binary { "wasm" } else { "wat" };
        let binary = code.starts_with(b"\0asm");
        let file = self.extensions.join(format!("{}.{}", about.name, ending(binary)));
        std::fs::write(&file, code)?;
        // Not both, or the older one might win at the next start.
        let _ = std::fs::remove_file(self.extensions.join(format!("{}.{}", about.name, ending(!binary))));
        self.close_desk(&about.name, false)?;
        extension::put(code, Some(file))
    }
    pub fn uninstall(&self, name: &str) -> Result<()> {
        let Some(e) = extension::find(name) else { return fail(format!("There is no extension \"{name}\"")) };
        if comes_with_kanade(&e) { return fail(format!("{name} comes with Kanade")) }
        let users: Vec<String> = self.workspace.songs().iter().filter_map(|s| { let p = s.lock().project().clone(); kanade_core::file::extensions(&p).contains(name).then(|| p.name.clone()) }).collect();
        if !users.is_empty() { return fail(format!("{name} is used in {}", users.join(", "))) }
        if let Some(f) = &e.file { std::fs::remove_file(f)? }
        self.close_desk(name, true)?;
        extension::remove(name);
        if let Some(p) = PROGRAMS.iter().find(|p| p.0 == name) { extension::put(p.1, None)?; }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ready_made_sound_can_be_tasted() {
        for r in LIBRARY.iter() {
            let p = taste(r).unwrap();
            // The master is a track too.
            assert_eq!((p.tracks.len(), p.patterns.len()), (2, 1), "{}", r.patch.name);
        }
    }
    #[test]
    fn a_kept_sound_can_be_used_again() {
        let home = std::env::temp_dir().join(format!("kanade-ready-{}", std::process::id()));
        let s = Studio::new(&home);
        let mut p = Patch { name: "My: \"bell\"".into(), ..Default::default() };
        p.add("wave", None).unwrap();
        p.connect("wave", kanade_core::graph::OUT, "left", kanade_core::graph::Join::Instead).unwrap();
        let f = s.keep_ready(&p, false).unwrap();
        assert!(f.starts_with(home.join("sounds")) && f.is_file());
        assert_eq!(s.ready_named("my: \"BELL\"", false).unwrap().patch, p);
        assert!(s.ready_named("my: \"bell\"", true).is_err());
        s.drop_sound(&p.name).unwrap();
        assert!(s.ready_named(&p.name, false).is_err() && s.drop_sound(&p.name).is_err());

        // Extensions: those that come along are there and stay, others come and go.
        assert!(extension::find("fold").is_some() && s.uninstall("fold").is_err());
        assert!(s.install(b"nothing").is_err());
        let text = include_str!("../tests/twice.wat");
        assert_eq!(s.install(text.as_bytes()).unwrap().about.name, "twice");
        assert!(home.join("extensions/twice.wat").is_file());
        s.uninstall("twice").unwrap();
        assert!(!home.join("extensions/twice.wat").exists() && extension::find("twice").is_none());
        let _ = std::fs::remove_dir_all(home);
    }
}
