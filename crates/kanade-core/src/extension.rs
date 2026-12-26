//! Sound maths from elsewhere: small WebAssembly programs that work as parts of patches.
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
    if find(&about.name).is_some() { return Ok(()) }
    put(code, None).map(|_| ())
}
pub fn remove(name: &str) -> Option<Arc<Extension>> {
    ALL.write().ok()?.remove(name)
}
