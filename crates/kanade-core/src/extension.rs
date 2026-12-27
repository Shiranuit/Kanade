//! Extensions: small WebAssembly programs that bring sound maths, as parts of patches, or a panel of their own, or both.
//! The engine runs them. What is known about each one is kept here, so that patches can be checked.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};

use serde::{Deserialize, Serialize};

use crate::{Error, Result, fail};

/// The most inputs a part can have.
pub const INPUTS: usize = 8;

/// What an extension says about itself.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct About {
    pub name: String,
    pub about: String,
    pub author: String,
    pub licence: String,
    pub inputs: Vec<Input>,
    /// Gives a left and a right side.
    pub stereo: bool,
    /// What people read. Its name, unless given.
    pub title: String,
    /// It has a panel in the window.
    pub panel: bool,
    /// It has a section in the settings. One with a panel can have it without saying so.
    pub settings: bool,
    /// What it would like to do outside of itself.
    pub wants: Wants,
    /// It works on sound, as a node. Found out, not said.
    #[serde(skip)]
    pub sound: bool,
}

impl About {
    /// It has something to show, and can ask for things.
    pub fn desk(&self) -> bool {
        self.panel || self.settings
    }
    pub fn title(&self) -> String {
        if self.title.trim().is_empty() { self.name.clone() } else { self.title.clone() }
    }
}

/// What an extension may do, or would like to. Nothing, unless said.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wants {
    /// Sites it reaches, such as "freesound.org", or "*.wikimedia.org" for all below one.
    pub sites: Vec<String>,
    /// Keeps files in a folder of its own.
    pub files: bool,
    /// Adds sounds for all songs.
    pub sounds: bool,
    /// Fetches programs, such as instruments. Only the user starts them.
    pub programs: bool,
    /// Works on open songs, with the tools that assistants have.
    pub songs: bool,
}

impl Wants {
    pub fn nothing(&self) -> bool {
        *self == Self::default()
    }
    pub fn site(&self, host: &str) -> bool {
        self.sites.iter().any(|s| s == host || s.strip_prefix('*').is_some_and(|end| host.ends_with(end)))
    }
    /// What both allow.
    pub fn within(&self, other: &Self) -> Self {
        Self { sites: self.sites.iter().filter(|s| other.sites.contains(s)).cloned().collect(), files: self.files && other.files, sounds: self.sounds && other.sounds, programs: self.programs && other.programs, songs: self.songs && other.songs }
    }
    /// Each with its short name and what it means.
    pub fn list(&self) -> Vec<(String, String)> {
        let mut l: Vec<(String, String)> = self.sites.iter().map(|s| (s.clone(), format!("Reach {} on the internet", s.strip_prefix("*.").map_or(s.clone(), |r| format!("all of {r}"))))).collect();
        for (on, key, what) in [(self.files, "files", "Keep files in a folder of its own"), (self.sounds, "sounds", "Add sounds to your browser"), (self.programs, "programs", "Fetch programs, such as instruments. Only you can start them"), (self.songs, "songs", "See and change the open song. Every change can be undone")] {
            if on { l.push((key.into(), what.into())) }
        }
        l
    }
    /// Turns one of [`Self::list`] on or off.
    pub fn set(&mut self, key: &str, on: bool) {
        match key {
            "files" => self.files = on,
            "sounds" => self.sounds = on,
            "programs" => self.programs = on,
            "songs" => self.songs = on,
            site => { self.sites.retain(|s| s != site); if on { self.sites.push(site.to_owned()) } }
        }
    }
}

/// A plain name of a site, no number and nothing of this computer or network.
pub fn good_site(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() >= 2 && s.len() <= 200 && parts.iter().all(|p| !p.is_empty() && !p.starts_with('-') && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
        && parts.last().is_some_and(|l| l.len() >= 2 && l.bytes().any(|b| b.is_ascii_lowercase()) && !matches!(*l, "local" | "localhost" | "internal" | "lan" | "home" | "arpa"))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub name: String,
    #[serde(default)]
    pub about: String,
    /// What it is when nothing is connected.
    #[serde(default)]
    pub value: f32,
    #[serde(default)]
    pub low: f32,
    #[serde(default = "one")]
    pub high: f32,
}
fn one() -> f32 { 1.0 }

#[derive(Debug, PartialEq)]
pub struct Extension {
    pub about: About,
    /// The WebAssembly program.
    pub code: Arc<[u8]>,
    /// Where it is installed. None when it came with a song.
    pub file: Option<PathBuf>,
}

type Reader = fn(&[u8]) -> Result<About>;
static ALL: RwLock<BTreeMap<String, Arc<Extension>>> = RwLock::new(BTreeMap::new());
static READER: OnceLock<Reader> = OnceLock::new();

/// The engine tells here how to find out about a program.
pub fn reads(f: Reader) {
    let _ = READER.set(f);
}

/// Runs a program once to find out what it is, and checks what it says.
pub fn read(code: &[u8]) -> Result<About> {
    let Some(f) = READER.get() else { return fail("Extensions cannot be used here") };
    let a = f(code)?;
    if !good_name(&a.name) { return fail(format!("The extension calls itself \"{}\". A name has 1 to 40 small letters, digits and _, and begins with a letter", a.name)) }
    if let Some(s) = a.wants.sites.iter().find(|s| !good_site(s.strip_prefix("*.").unwrap_or(s))) { return fail(format!("{} wants to reach \"{s}\". Sites are named like freesound.org or *.wikimedia.org", a.name)) }
    if !a.sound && !a.desk() { return fail(format!("{} has neither sound nor a panel: it exports no `run`, and says neither \"panel\" nor \"settings\": true", a.name)) }
    if !a.desk() && !a.wants.nothing() { return fail(format!("{} wants permissions, but only one with a panel or settings can use them", a.name)) }
    if a.inputs.len() > INPUTS { return fail(format!("{} has {} inputs. {INPUTS} are possible", a.name, a.inputs.len())) }
    for (i, x) in a.inputs.iter().enumerate() {
        if !good_name(&x.name) || matches!(x.name.as_str(), "name" | "part" | "extension") || a.inputs[..i].iter().any(|y| y.name == x.name) { return fail(format!("{} has an input called \"{}\", which is not possible", a.name, x.name)) }
        if ![x.value, x.low, x.high].iter().all(|v| v.is_finite()) || x.high <= x.low { return fail(format!("The input {} of {} needs a `high` above its `low`", x.name, a.name)) }
    }
    Ok(a)
}

fn good_name(n: &str) -> bool {
    (1..=40).contains(&n.len()) && n.starts_with(|c: char| c.is_ascii_lowercase()) && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

pub fn find(name: &str) -> Option<Arc<Extension>> {
    ALL.read().ok()?.get(name).cloned()
}
/// One that works on sound.
pub fn find_node(name: &str) -> Option<Arc<Extension>> {
    find(name).filter(|e| e.about.sound)
}
pub fn all() -> Vec<Arc<Extension>> {
    ALL.read().map(|a| a.values().cloned().collect()).unwrap_or_default()
}
/// Makes an extension usable. One of the same name gives way to it.
pub fn put(code: &[u8], file: Option<PathBuf>) -> Result<Arc<Extension>> {
    let e = Arc::new(Extension { about: read(code)?, code: code.into(), file });
    ALL.write().map_err(|_| Error("The list of extensions is broken".into()))?.insert(e.about.name.clone(), e.clone());
    Ok(e)
}
/// Takes what a song brought along, unless something of that name is there already.
pub fn bring(code: &[u8]) -> Result<()> {
    let about = read(code)?;
    if !about.sound { return fail(format!("{} works on no sound, so no song needs it", about.name)) }
    if find(&about.name).is_some() { return Ok(()) }
    put(code, None).map(|_| ())
}
pub fn remove(name: &str) -> Option<Arc<Extension>> {
    ALL.write().ok()?.remove(name)
}

#[cfg(test)]
mod wants {
    use super::*;

    #[test]
    fn sites_are_named_plainly() {
        for s in ["freesound.org", "cdn.freesound.org", "a-b.example.com"] { assert!(good_site(s), "{s}") }
        for s in ["localhost", "127.0.0.1", "192.168.1.1", "a.local", "router.lan", "", ".org", "a..org", "Example.com", "a.org:80", "a.org/x", "a@b.org", "-a.org", "[::1]"] { assert!(!good_site(s), "{s}") }
        let w = Wants { sites: vec!["freesound.org".into(), "*.wikimedia.org".into()], ..Default::default() };
        assert!(w.site("freesound.org") && w.site("upload.wikimedia.org"));
        for s in ["cdn.freesound.org", "wikimedia.org", "evilwikimedia.org", "freesound.org.evil.com"] { assert!(!w.site(s), "{s}") }
    }

    #[test]
    fn nobody_gets_more_than_both_say() {
        let a = Wants { sites: vec!["a.org".into(), "b.org".into()], files: true, songs: true, ..Default::default() };
        let mut b = a.clone();
        b.set("files", false);
        b.set("a.org", false);
        b.set("programs", true);
        assert_eq!(a.within(&b), Wants { sites: vec!["b.org".into()], songs: true, ..Default::default() });
        assert_eq!(a.list().len(), 4);
    }
}
