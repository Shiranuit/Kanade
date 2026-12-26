//! Free collections of recordings, which become real instruments once the user has fetched them. No recordings come with Kanade:
//! it only knows where each note begins, how it is tuned and what can go round. A collection is read from its makers' own archive
//! while that arrives, so the archive itself, which is large, is never kept.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::Duration;

use kanade_core::{Author, Error, Instrument, Patch, Result, fail};
use kanade_engine::Sample;
use kanade_engine::packs::{self, About, Place};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{Studio, jobs, lock, web};

/// A recording is refused when it is larger than this.
const LARGEST: u64 = 1 << 27;
/// So many samples follow the end of a part that goes round, for what reads ahead.
const AFTER: usize = 256;

/// A collection that Kanade can turn into instruments.
#[derive(Debug, Clone, Deserialize)]
pub struct Source {
    pub name: String,
    pub title: String,
    /// What is in it.
    pub about: String,
    pub maker: String,
    pub licence: String,
    /// The page of its makers.
    pub link: String,
    /// Its archive, in one state that does not change.
    pub url: String,
    /// Bytes of the archive, and of the instruments that are made of it.
    pub size: u64,
    #[serde(default)]
    pub kept: u64,
    /// The recordings that are used, each with its SHA-256.
    files: HashMap<String, String>,
    pub instruments: Vec<Recipe>,
}

/// How recordings become an instrument.
#[derive(Debug, Clone, Deserialize)]
pub struct Recipe {
    pub name: String,
    pub title: String,
    /// Strings, winds and so on.
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    about: String,
    #[serde(default)]
    tags: Vec<String>,
    /// How much louder it is made, to be as loud as other sounds.
    #[serde(default = "one")]
    level: f32,
    /// Seconds it rings after a note.
    #[serde(default = "quarter")]
    fade: f32,
    /// How bright it is.
    #[serde(default = "one")]
    tone: f32,
    #[serde(default)]
    voices: Option<u8>,
    /// In a hall, not in a room.
    #[serde(default)]
    hall: bool,
    /// What is on each key, for drums and the like.
    #[serde(default)]
    pub names: BTreeMap<u8, String>,
    takes: Vec<Take>,
    /// Which take, the lowest and highest key, the softest and strongest stroke.
    zones: Vec<(usize, u8, u8, u8, u8)>,
}

fn one() -> f32 {
    1.0
}
fn quarter() -> f32 {
    0.25
}

impl Recipe {
    /// The instrument as a sound that can be opened and changed.
    pub fn sound(&self) -> Patch {
        // Within what was recorded softly or strongly, a stronger note is a little brighter too.
        let tone = "min(20000, (tone * 5000 + 9000 * velocity) * up(max(pitch - 60, 0) / 24))";
        let side = |s: &str| serde_json::json!({"name": format!("{s}_tone"), "part": "filter", "shape": "low", "input": format!("player.{s}"), "hz": tone, "resonance": 0});
        let out = |s: &str| format!("{s}_tone * loud * {}", self.level);
        let (amount, seconds) = if self.hall { (0.32, 1.9) } else { (0.2, 1.3) };
        serde_json::from_value(serde_json::json!({
            "name": self.title, "about": self.about, "tags": self.tags, "voices": self.voices.unwrap_or(16),
            "knobs": [{"name": "start", "value": 0.004, "low": 0.001, "high": 1}, {"name": "fade", "value": self.fade, "low": 0.05, "high": (self.fade * 1.5).max(2.0)}, {"name": "tone", "value": self.tone, "low": 0.2, "high": 3}],
            "parts": [
                {"name": "hold", "part": "envelope", "attack": "start", "decay": 0.1, "sustain": 1, "release": "fade"},
                {"name": "player", "part": "played", "set": self.name, "hz": "hz", "strength": "velocity"},
                side("left"), side("right"),
                {"name": "loud", "part": "value", "value": "hold * (0.12 + 0.88 * velocity)"}
            ],
            "out": out("left"), "right": out("right"), "room": {"amount": amount, "seconds": seconds, "soft": 0.5}
        })).unwrap_or_default()
    }
}

/// What is taken of a recording. Places are in samples.
#[derive(Debug, Clone, Deserialize)]
struct Take {
    file: String,
    begin: usize,
    end: usize,
    /// Where it goes on from its end, if it can go round, and how long the two places flow into each other.
    #[serde(default)]
    back: Option<usize>,
    #[serde(default)]
    fade: usize,
    /// How alike the two places are, 0 to 1.
    #[serde(default)]
    alike: f32,
    /// How much louder it is made.
    fit: f32,
    root: f32,
    gain: f32,
}

/// All that Kanade knows.
pub fn all() -> &'static [Source] {
    static ALL: LazyLock<Vec<Source>> = LazyLock::new(|| [include_str!("../../../library/sources/vsco-2-ce.json"), include_str!("../../../library/sources/vcsl.json")].iter().filter_map(|t| serde_json::from_str(t).ok()).collect());
    &ALL
}
pub fn named(name: &str) -> Result<&'static Source> {
    all().iter().find(|s| s.name.eq_ignore_ascii_case(name.trim()) || s.title.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| Error(format!("There is no collection \"{name}\". There are: {}", all().iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "))))
}
/// How an instrument is made, by the name of its recordings.
pub fn recipe(instrument: &str) -> Option<&'static Recipe> {
    all().iter().flat_map(|s| &s.instruments).find(|i| i.name == instrument)
}
/// What is on the keys of a sound, if it is a set of drums or the like.
pub fn names(x: &Patch) -> Option<&'static BTreeMap<u8, String>> {
    x.parts.iter().filter_map(|p| recipe(p.kind.set()?)).map(|r| &r.names).find(|n| !n.is_empty())
}
/// Is there another thing on every key? A single drum has the same on all of them, only higher or lower.
pub fn is_kit(i: &Instrument) -> bool {
    match i {
        Instrument::Patch(x) => names(x).is_some(),
        _ => i.is_drums(),
    }
}
/// The collection that has this instrument.
pub fn of(instrument: &str) -> Option<&'static Source> {
    all().iter().find(|s| s.instruments.iter().any(|i| i.name == instrument))
}

impl Source {
    /// How many of its instruments are here.
    pub fn here(&self) -> usize {
        self.instruments.iter().filter(|i| packs::find(&i.name).is_some()).count()
    }
    pub fn complete(&self) -> bool {
        self.here() == self.instruments.len()
    }
    /// The download, and what is kept of it, in words.
    pub fn large(&self) -> String {
        format!("{:.1} GB", self.size as f64 / 1e9)
    }
    pub fn small(&self) -> String {
        format!("{:.0} MB", self.kept as f64 / 1e6)
    }
}

/// Cuts a recording, lets its end flow into its beginning if it can go round, and makes it as loud as the others.
fn prepare(x: &Sample, t: &Take) -> Result<Vec<Vec<f32>>> {
    let (end, back) = (t.end, t.back.unwrap_or(t.begin));
    if t.begin >= end || end > x.len() || back < t.begin || back >= end || t.back.is_some() && (back + AFTER > end || t.fade > back - t.begin) { return fail(format!("{} is shorter than it should be", t.file)) }
    let one = |from: &[f32]| {
        let mut y = from[t.begin..end].to_vec();
        let n = y.len();
        if t.back.is_some() {
            for i in 0..t.fade {
                let up = i as f32 / (t.fade - 1).max(1) as f32;
                let down = 1.0 - up;
                // Sounds that are not alike add up to less, so both are lifted in the middle.
                let lift = 1.0 / (up * up + down * down + 2.0 * t.alike * up * down).sqrt();
                y[n - t.fade + i] = (from[end - t.fade + i] * down + from[back - t.fade + i] * up) * lift;
            }
            y.extend_from_slice(&from[back..back + AFTER]);
        } else {
            let out = (x.rate as usize / 4).min(n);
            for i in 0..out { y[n - out + i] *= (1.0 - i as f32 / (out - 1).max(1) as f32).powi(2) }
        }
        for (i, v) in y.iter_mut().take(64).enumerate() { *v *= i as f32 / 63.0 }
        for v in &mut y { *v *= t.fit }
        y
    };
    let left = one(&x.left);
    // Both sides of some recordings are the same.
    if Arc::ptr_eq(&x.left, &x.right) || x.left == x.right { return Ok(vec![left]) }
    Ok(vec![left, one(&x.right)])
}

/// Reads what arrives piece by piece as if it were a file.
struct Arriving {
    pieces: mpsc::Receiver<Result<Vec<u8>>>,
    now: Vec<u8>,
    at: usize,
    seen: Arc<AtomicU64>,
    wrong: Arc<Mutex<Option<Error>>>,
}
impl Read for Arriving {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        while self.at == self.now.len() {
            let bad = |e: Error| { *lock(&self.wrong) = Some(e); std::io::Error::other("it did not arrive") };
            match self.pieces.recv_timeout(Duration::from_secs(60)) {
                Ok(Ok(p)) => (self.now, self.at) = (p, 0),
                Ok(Err(e)) => return Err(bad(e)),
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(bad(Error("Nothing has arrived for a minute".into()))),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(0),
            }
        }
        let n = to.len().min(self.now.len() - self.at);
        to[..n].copy_from_slice(&self.now[self.at..self.at + n]);
        self.at += n;
        self.seen.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}

/// A file that says how much of it was read.
struct Counted<R>(R, Arc<AtomicU64>);
impl<R: Read> Read for Counted<R> {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(to)?;
        self.1.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}

/// Makes the instruments of a collection that are missing in `folder`, from its archive. Returns their titles.
fn make(s: &Source, archive: impl Read, seen: &AtomicU64, size: u64, folder: &Path, cores: usize) -> Result<Vec<String>> {
    let missing: Vec<&Recipe> = s.instruments.iter().filter(|i| packs::find(&i.name).is_none()).collect();
    // Where each recording is used: which instrument, which of its takes.
    let mut uses: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    for (i, r) in missing.iter().enumerate() { for (k, t) in r.takes.iter().enumerate() { uses.entry(&t.file).or_default().push((i, k)) } }
    let done: Vec<Mutex<HashMap<usize, Vec<u8>>>> = missing.iter().map(|_| Mutex::default()).collect();
    let (made, wrong, off) = (Mutex::new(vec![]), Mutex::new(None::<Error>), AtomicBool::new(false));
    let left = AtomicUsize::new(uses.len());
    let one = |name: &str, mut data: Vec<u8>| -> Result<()> {
        let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        if s.files.get(name) != Some(&sum) { return fail(format!("{name} is not the recording it should be, so {} was not used", s.title)) }
        kanade_engine::sample::mend_wav(&mut data);
        let x = Sample::of(Cursor::new(data), "wav").map_err(|e| Error(format!("{name}: {e}")))?;
        for &(i, k) in &uses[name] {
            let r = missing[i];
            let y = prepare(&x, &r.takes[k])?;
            let ogg = kanade_export::ogg(&y, x.rate, 0.55)?;
            let all = { let mut d = lock(&done[i]); d.insert(k, ogg); if d.len() == r.takes.len() { std::mem::take(&mut *d) } else { continue } };
            let file = |k: usize| format!("{k}.ogg");
            let zones = r.zones.iter().filter_map(|&(k, low_key, high_key, soft, loud)| {
                let t = r.takes.get(k)?;
                Some(Place { file: file(k), low_key, high_key, soft, loud, root: t.root, gain: t.gain, round: t.back.map(|b| ((b - t.begin) as f64, (t.end - t.begin) as f64)) })
            }).collect();
            let mut l: Vec<(String, Vec<u8>)> = all.into_iter().map(|(k, d)| (file(k), d)).collect();
            l.sort();
            packs::keep(folder, &About { name: r.name.clone(), title: r.title.clone(), maker: s.maker.clone(), work: s.title.clone(), licence: s.licence.clone(), link: s.link.clone(), zones }, &l)?;
            lock(&made).push(r.title.clone());
        }
        left.fetch_sub(1, Relaxed);
        Ok(())
    };
    let (send, take) = mpsc::sync_channel::<(String, Vec<u8>)>(cores + 1);
    let take = Mutex::new(take);
    let read = std::thread::scope(|scope| -> Result<()> {
        for _ in 0..cores {
            scope.spawn(|| loop {
                let next = lock(&take).recv();
                let Ok((name, data)) = next else { break };
                // What is still on its way is let go, so that nobody waits for a place in the line.
                if off.load(Relaxed) { continue }
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one(&name, data))).unwrap_or_else(|_| fail(format!("{name} could not be prepared")));
                if let Err(e) = made { off.store(true, Relaxed); lock(&wrong).get_or_insert(e); }
            });
        }
        let send = send;
        let mut archive = archive;
        let mut wanted: HashSet<&str> = uses.keys().copied().collect();
        while !wanted.is_empty() && !off.load(Relaxed) {
            let bad = |e: &dyn std::fmt::Display| Error(format!("The archive of {} cannot be read: {e}", s.title));
            let Some(mut f) = zip::read::read_zipfile_from_stream(&mut archive).map_err(|e| bad(&e))? else { break };
            // All lies in one folder, named after the state of the collection.
            let name = f.name().split_once('/').map_or(String::new(), |n| n.1.to_owned());
            if wanted.remove(name.as_str()) {
                let mut data = vec![];
                f.by_ref().take(LARGEST).read_to_end(&mut data).map_err(|e| bad(&e))?;
                let _ = send.send((name, data));
            } else { std::io::copy(&mut f, &mut std::io::sink()).map_err(|e| bad(&e))?; }
            if !jobs::tell(seen.load(Relaxed) as f32 / size.max(1) as f32) { off.store(true, Relaxed); return fail("Stopped") }
        }
        if !wanted.is_empty() && !off.load(Relaxed) { return fail(format!("{} recordings are missing in the archive of {}", wanted.len(), s.title)) }
        Ok(())
    });
    if let Some(e) = lock(&wrong).take() { return Err(e) }
    read?;
    let mut made = std::mem::take(&mut *lock(&made));
    made.sort();
    Ok(made)
}

impl Studio {
    pub fn is_fetching(&self) -> bool {
        self.fetching.try_lock().is_err()
    }
    /// Makes the instruments of a collection: from its makers' archive, or from one that lies on this computer already.
    /// Only the user can have something fetched; assistants ask with `ask_for`.
    pub fn fetch_source(&self, name: &str, file: Option<&Path>, by: &Author) -> Result<Vec<String>> {
        let s = named(name)?;
        if s.complete() { return fail(format!("All instruments of {} are here already", s.title)) }
        if file.is_none() && *by != Author::User { return fail(format!("Only the user can let {} be fetched", s.title)) }
        // Not twice at the same time.
        let Ok(_one) = self.fetching.try_lock() else { return fail("Instruments are being fetched already") };
        let cores = self.settings.get().cores().min(3);
        let seen = Arc::new(AtomicU64::new(0));
        if let Some(f) = file {
            let file = std::fs::File::open(f).map_err(|e| Error(format!("{}: {e}", f.display())))?;
            let size = file.metadata()?.len();
            return make(s, Counted(std::io::BufReader::with_capacity(1 << 20, file), seen.clone()), &seen, size, &self.instruments, cores);
        }
        let (send, pieces) = mpsc::sync_channel(64);
        let job = jobs::here();
        // It ends by itself when nobody listens any more.
        std::thread::spawn(move || {
            let _on = jobs::work_for(job);
            let site = web::site(&s.url).unwrap_or_default();
            let gone = || Error("Stopped".into());
            let ask = web::Asked { url: &s.url, body: None, headers: &[], limit: 16 << 30 };
            if let Err(e) = web::fetch(&ask, &|x| x == site, &mut |p, _| send.send(Ok(p.to_vec())).map_err(|_| gone())) { let _ = send.send(Err(e)); }
        });
        let wrong = Arc::new(Mutex::new(None));
        let from = Arriving { pieces, now: vec![], at: 0, seen: seen.clone(), wrong: wrong.clone() };
        make(s, from, &seen, s.size, &self.instruments, cores).map_err(|e| {
            // Why it did not arrive says more than what is missing.
            let e = lock(&wrong).take().unwrap_or(e);
            if e.0 == "Stopped" { e } else { Error(format!("{}. What is ready already stays; the rest can be fetched again", e.0.trim_end_matches('.'))) }
        })
    }
    /// Lets the window ask the user whether a collection may be fetched.
    pub fn ask_for(&self, name: &str) -> Result<&'static Source> {
        let s = named(name)?;
        if s.complete() { return fail(format!("All instruments of {} are here already", s.title)) }
        *lock(&self.wished) = Some(s.name.clone());
        Ok(s)
    }
    /// Deletes the instruments of a collection from this computer. Songs that use them are silent there until it is fetched again.
    pub fn drop_source(&self, name: &str) -> Result<&'static Source> {
        let s = named(name)?;
        if s.here() == 0 { return fail(format!("No instrument of {} is here", s.title)) }
        for i in &s.instruments { packs::drop_pack(&self.instruments, &i.name)? }
        Ok(s)
    }
}

/// The collections that have what a sound needs and this computer has not.
pub fn missing(x: &Patch) -> Vec<&'static Source> {
    let mut l: Vec<&Source> = vec![];
    for s in x.parts.iter().filter_map(|p| p.kind.set()).filter(|n| packs::find(n).is_none()).filter_map(of) { if !l.iter().any(|o| o.name == s.name) { l.push(s) } }
    l
}

/// Where a folder of instruments lies in the home of Kanade.
pub(crate) fn folder(home: &Path) -> PathBuf {
    home.join("instruments")
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn wav(hz: f32, seconds: f32) -> Vec<u8> {
        let n = (44100.0 * seconds) as usize;
        // With more in its head than belongs there, as some of the real ones have.
        let mut f = b"RIFF\0\0\0\0WAVEfmt \x14\0\0\0\x01\0\x02\0".to_vec();
        f.extend(44100u32.to_le_bytes());
        f.extend((44100u32 * 4).to_le_bytes());
        f.extend([4, 0, 16, 0, 0, 0, 0, 0]);
        f.extend(b"data");
        f.extend((n as u32 * 4).to_le_bytes());
        for i in 0..n { let v = ((i as f32 * hz * std::f32::consts::TAU / 44100.0).sin() * 8000.0) as i16; f.extend(v.to_le_bytes()); f.extend((v / 2).to_le_bytes()); }
        let size = f.len() as u32 - 8;
        f[4..8].copy_from_slice(&size.to_le_bytes());
        f
    }
    fn source(tag: &str, data: &[u8]) -> Source {
        let sum: String = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect();
        // 441 Hz goes round every 100 samples.
        serde_json::from_value(serde_json::json!({"name": tag, "title": "Test", "about": "", "maker": "Me", "licence": "CC0 1.0", "link": "", "url": "", "size": 0, "kept": 0, "files": {"a/b.wav": sum},
            "instruments": [{"name": tag, "title": "Beep", "takes": [{"file": "a/b.wav", "begin": 100, "end": 88300, "back": 44200, "fade": 4000, "alike": 1.0, "fit": 1.5, "root": 69.04, "gain": 1.0}], "zones": [[0, 0, 127, 0, 127]]}]})).unwrap()
    }
    fn archive(data: &[u8]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        for (name, d) in [("Test-1.0/readme.txt", &b"hello"[..]), ("Test-1.0/a/b.wav", data), ("Test-1.0/c.wav", b"other")] {
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn an_archive_becomes_an_instrument() {
        let home = std::env::temp_dir().join(format!("kanade-sources-{}", std::process::id()));
        packs::look_in(&home);
        let data = wav(441.0, 2.5);
        let (s, zip) = (source("test-beep", &data), archive(&data));
        let seen = AtomicU64::new(0);
        assert_eq!(make(&s, Cursor::new(&zip), &seen, 1, &home, 2).unwrap(), ["Beep"]);
        assert!(s.complete());
        let p = packs::load("test-beep", 44100, 2).unwrap();
        let z = &p.zones[0];
        let (a, b) = z.round.unwrap();
        assert_eq!((a, b), (44100.0, 88200.0));
        // It goes on without a jump where it goes round, and is as loud as was asked, on both sides.
        let x = &z.sample.left;
        for i in 0..200 { assert!((x[a as usize + i] - x[b as usize + i]).abs() < 0.03, "{i}") }
        let top = |x: &[f32]| x[1000..80000].iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!((top(x) - 8000.0 / 32768.0 * 1.5).abs() < 0.02 && (top(&z.sample.right) - 4000.0 / 32768.0 * 1.5).abs() < 0.02, "{} {}", top(x), top(&z.sample.right));
        packs::drop_pack(&home, "test-beep").unwrap();
        assert!(!s.complete());

        // Another recording than the one that was meant, and an archive that breaks off, leave nothing behind.
        let e = make(&s, Cursor::new(archive(&wav(500.0, 2.5))), &seen, 1, &home, 2).unwrap_err().0;
        assert!(e.contains("not the recording it should be"), "{e}");
        assert!(make(&s, Cursor::new(&zip[..zip.len() / 3]), &seen, 1, &home, 2).is_err() && s.here() == 0);
        assert!(make(&s, Cursor::new(archive(b"")), &seen, 1, &home, 2).is_err());
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn every_recorded_sound_has_a_collection() {
        assert_eq!(all().len(), 2);
        for s in all() {
            assert!(s.url.starts_with("https://codeload.github.com/sgossner/") && s.link.starts_with("https://") && s.size > 1_000_000_000, "{}", s.name);
            for i in &s.instruments {
                let x = i.sound();
                assert!(x.program(false).is_ok() && x.name == i.title && !i.family.is_empty(), "{}", i.name);
                assert!(i.zones.iter().all(|z| i.names.is_empty() || i.names.contains_key(&z.1)), "{}", i.name);
                assert!(!i.zones.is_empty() && i.zones.iter().all(|z| z.0 < i.takes.len() && z.1 <= z.2 && z.3 <= z.4), "{}", i.name);
                assert!(i.takes.iter().all(|t| s.files.get(&t.file).is_some_and(|h| h.len() == 64)), "{}", i.name);
            }
        }
        let studio = Studio::new(&std::env::temp_dir().join(format!("kanade-every-{}", std::process::id())));
        for r in studio.ready().iter() { for set in r.patch.parts.iter().filter_map(|p| p.kind.set()) { assert!(of(set).is_some(), "{} needs {set}", r.patch.name) } }
        // Nobody but the user can have something fetched.
        assert!(studio.fetch_source("vsco-2-ce", None, &Author::Agent("X".into())).unwrap_err().0.contains("Only the user"));
    }
}
