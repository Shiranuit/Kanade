//! Real instruments: packs of recordings, one file for each. None comes with Kanade: they are made on this computer from free
//! collections, once the user has fetched those. A pack is a zip with `about.json` and the recordings, which are evenly loud already.

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, RwLock, Weak};

use kanade_core::{Error, Result, fail};
use serde::{Deserialize, Serialize};

use crate::Sample;
use crate::instruments::loudness;

pub const ENDING: &str = "sounds";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct About {
    pub name: String,
    pub title: String,
    pub maker: String,
    pub work: String,
    pub licence: String,
    pub link: String,
    pub zones: Vec<Place>,
}
/// Where a recording belongs: the keys, and how strongly they are played (0 to 127).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Place {
    pub file: String,
    pub low_key: u8,
    pub high_key: u8,
    pub soft: u8,
    pub loud: u8,
    /// The key that sounds, with what it is out of tune.
    pub root: f32,
    pub gain: f32,
    /// In samples of the recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<(f64, f64)>,
}

impl About {
    /// The lowest and highest key it was recorded for. Others are played with the nearest recording.
    pub fn keys(&self) -> (u8, u8) {
        self.zones.iter().fold((127, 0), |a, z| (a.0.min(z.low_key), a.1.max(z.high_key)))
    }
}

/// One recording and where it belongs.
pub struct Zone {
    keys: (f32, f32),
    strength: (f32, f32),
    /// The pitch it was played at.
    pub hz: f32,
    pub gain: f32,
    pub sample: Arc<Sample>,
    /// It goes from the second place back to the first, which cannot be heard.
    pub round: Option<(f64, f64)>,
}

/// An instrument in memory.
pub struct Pack {
    pub about: About,
    pub zones: Vec<Zone>,
}

impl Pack {
    /// The recording for a note: of those nearest to its strength and pitch, one by `chance` (0 to 1).
    pub fn zone(&self, key: f32, strength: f32, chance: f32) -> usize {
        let off = |x: f32, (a, b): (f32, f32)| (a - x).max(x - b).max(0.0);
        let far = |z: &Zone| off(key.round(), z.keys) * 10.0 + off(strength, z.strength);
        let near = self.zones.iter().map(far).fold(f32::MAX, f32::min);
        let fits = || self.zones.iter().enumerate().filter(|(_, z)| far(z) <= near + 1e-4);
        let n = fits().count();
        fits().nth(((chance.clamp(0.0, 1.0) * n as f32) as usize).min(n.saturating_sub(1))).map_or(0, |z| z.0)
    }
}

static FOLDERS: RwLock<Vec<PathBuf>> = RwLock::new(vec![]);

/// Where packs lie. The first folder that has one gives it.
pub fn look_in(folder: &Path) {
    let mut f = FOLDERS.write().unwrap_or_else(|e| e.into_inner());
    if !f.iter().any(|x| x == folder) { f.insert(0, folder.to_owned()) }
}
fn folders() -> Vec<PathBuf> {
    FOLDERS.read().unwrap_or_else(|e| e.into_inner()).clone()
}

static CHANGES: AtomicU64 = AtomicU64::new(1);
/// Grows when instruments come or go, so that songs that miss one can try again.
pub fn changes() -> u64 {
    CHANGES.load(Relaxed)
}

/// Keeps an instrument in a folder: what is said about it, and its recordings as Ogg Vorbis.
pub fn keep(folder: &Path, about: &About, recordings: &[(String, Vec<u8>)]) -> Result<PathBuf> {
    if !is_name(&about.name) { return fail(format!("\"{}\" is no name for an instrument", about.name)) }
    let bad = |e: &dyn std::fmt::Display| Error(format!("{} could not be kept: {e}", about.title));
    std::fs::create_dir_all(folder).map_err(|e| bad(&e))?;
    let (to, part) = (folder.join(format!("{}.{ENDING}", about.name)), folder.join(format!("{}.part", about.name)));
    let write = || -> Result<()> {
        let mut z = zip::ZipWriter::new(std::fs::File::create(&part)?);
        // The recordings are small already.
        let plain = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let text = serde_json::to_vec_pretty(about).map_err(|e| bad(&e))?;
        for (name, data) in std::iter::once(("about.json", &text)).chain(recordings.iter().map(|r| (r.0.as_str(), &r.1))) {
            z.start_file(name, plain).map_err(|e| bad(&e))?;
            z.write_all(data)?;
        }
        z.finish().map_err(|e| bad(&e))?;
        Ok(std::fs::rename(&part, &to)?)
    };
    let done = write().map_err(|e| bad(&e));
    if done.is_err() { let _ = std::fs::remove_file(&part); }
    done?;
    forget();
    Ok(to)
}
/// Takes an instrument away. Songs that use it say that it is not here.
pub fn drop_pack(folder: &Path, name: &str) -> Result<()> {
    if is_name(name) { match std::fs::remove_file(folder.join(format!("{name}.{ENDING}"))) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()), _ => {} } }
    forget();
    Ok(())
}
fn forget() {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).clear();
    CHANGES.fetch_add(1, Relaxed);
}

fn is_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 60 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
/// The file of a pack, if it is here.
pub fn find(name: &str) -> Option<PathBuf> {
    if !is_name(name) { return None }
    folders().into_iter().map(|f| f.join(format!("{name}.{ENDING}"))).find(|f| f.is_file())
}
/// The names of all that are here.
pub fn all() -> Vec<String> {
    let mut l: Vec<String> = folders().iter().filter_map(|f| std::fs::read_dir(f).ok()).flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ENDING)).filter_map(|p| Some(p.file_stem()?.to_str()?.to_owned())).filter(|n| is_name(n)).collect();
    l.sort();
    l.dedup();
    l
}

type Zip = zip::ZipArchive<Cursor<Vec<u8>>>;
fn open(path: &Path) -> Result<(About, Zip)> {
    let bad = |e: &dyn std::fmt::Display| Error(format!("The instrument {} could not be read: {e}", path.display()));
    let mut zip = zip::ZipArchive::new(Cursor::new(std::fs::read(path).map_err(|e| bad(&e))?)).map_err(|e| bad(&e))?;
    let text = part(&mut zip, "about.json").map_err(|e| bad(&e))?;
    let about: About = serde_json::from_slice(&text).map_err(|e| bad(&e))?;
    if about.zones.is_empty() { return Err(bad(&"it holds no recordings")) }
    Ok((about, zip))
}
fn part(zip: &mut Zip, name: &str) -> Result<Vec<u8>> {
    let f = zip.by_name(name).map_err(|e| Error(format!("{name}: {e}")))?;
    let mut data = vec![];
    // No recording of a pack is longer than a minute.
    f.take(1 << 26).read_to_end(&mut data)?;
    Ok(data)
}

static KNOWN: LazyLock<Mutex<HashMap<PathBuf, Arc<About>>>> = LazyLock::new(Mutex::default);
/// What is said about a pack that is here.
pub fn about(name: &str) -> Option<Arc<About>> {
    let path = find(name)?;
    let look = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(a) = look().get(&path) { return Some(a.clone()) }
    let a = Arc::new(open(&path).ok()?.0);
    look().insert(path, a.clone());
    Some(a)
}

/// The instrument at this sample rate. While anyone holds it, others get the same one.
pub fn load(name: &str, rate: u32, cores: usize) -> Result<Arc<Pack>> {
    static HELD: LazyLock<Mutex<HashMap<(PathBuf, u32), Weak<Pack>>>> = LazyLock::new(Mutex::default);
    let Some(path) = find(name) else { return fail(format!("The instrument \"{name}\" is not here. Its recordings are free: fetch them under Settings > Sound sources")) };
    let key = (path.clone(), rate);
    let look = || HELD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = look().get(&key).and_then(Weak::upgrade) { return Ok(p) }
    let (about, mut zip) = open(&path)?;
    let mut files: Vec<&str> = about.zones.iter().map(|z| z.file.as_str()).collect();
    files.sort_unstable();
    files.dedup();
    let data = files.iter().map(|f| part(&mut zip, f)).collect::<Result<Vec<_>>>()?;
    let next = AtomicUsize::new(0);
    let work = || {
        let mut mine = vec![];
        loop {
            let i = next.fetch_add(1, Relaxed);
            let Some(d) = data.get(i) else { break };
            mine.push((i, Sample::of(Cursor::new(d.clone()), "ogg").map(|s| (s.rate, Arc::new(s.at_rate(rate))))));
        }
        mine
    };
    let mut read: Vec<Option<(u32, Arc<Sample>)>> = vec![None; files.len()];
    let made: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = (0..cores.clamp(1, files.len())).map(|_| s.spawn(work)).collect();
        all.into_iter().filter_map(|t| t.join().ok()).flatten().collect()
    });
    for (i, s) in made { read[i] = Some(s?) }
    let zones = about.zones.iter().map(|z| {
        let i = files.binary_search(&z.file.as_str()).ok();
        let Some((old, sample)) = i.and_then(|i| read[i].clone()) else { return fail(format!("{} could not be read", z.file)) };
        let r = rate as f64 / old as f64;
        let end = sample.len() as f64;
        Ok(Zone {
            keys: (z.low_key as f32, z.high_key as f32),
            strength: (loudness(z.soft as f32 / 127.0), loudness(z.loud as f32 / 127.0)),
            hz: 440.0 * 2f32.powf((z.root - 69.0) / 12.0),
            gain: z.gain,
            round: z.round.map(|(a, b)| (a * r, b * r)).filter(|(a, b)| *a >= 0.0 && *b <= end && b - a >= 64.0),
            sample,
        })
    }).collect::<Result<Vec<_>>>()?;
    let p = Arc::new(Pack { about, zones });
    let mut k = look();
    k.retain(|_, w| w.strong_count() > 0);
    k.insert(key, Arc::downgrade(&p));
    Ok(p)
}
