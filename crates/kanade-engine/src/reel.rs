//! The finished sound of a track, read from disk while it plays: only the next seconds are in memory.
//!
//! A file holds a head, the parts that are not silent, and a list of where each part lies.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock, Weak};

use kanade_core::{Error, Result, fail};

use crate::mixer::Shared;
use crate::unit::BLOCK;

/// Samples in one part.
pub const PART: usize = 1 << 15;
const BYTES: usize = PART * 8;
const MARK: &[u8; 8] = b"kanade 2";
const HEAD: u64 = 32;
/// Beneath this, a part counts as silent.
const SILENCE: f32 = 1e-7;

pub struct Reel {
    file: Mutex<File>,
    pub rate: u32,
    pub len: usize,
    /// Which of the stored parts each one is, from 1 on. 0 for silence.
    places: Vec<u32>,
    /// Left and right of each part, as far as it is in memory.
    parts: Vec<RwLock<Option<Box<[f32]>>>>,
    /// How often a part was not there in time.
    pub missed: AtomicU32,
}

fn bad(path: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |e| Error(format!("Could not read {}: {e}", path.display()))
}

impl Reel {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).map_err(bad(path))?;
        let mut head = [0u8; HEAD as usize];
        file.read_exact(&mut head).map_err(bad(path))?;
        if head[..8] != *MARK { return fail(format!("{} is not a kept sound", path.display())) }
        let x = |i: usize| u64::from_le_bytes(std::array::from_fn(|k| head[i * 8 + k]));
        let (rate, len, table) = (x(1) as u32, x(2) as usize, x(3));
        let count = len.div_ceil(PART);
        if file.metadata().map_err(bad(path))?.len() != table + count as u64 * 4 { return fail(format!("{} is damaged", path.display())) }
        let mut places = vec![0u8; count * 4];
        file.seek(SeekFrom::Start(table)).and_then(|_| file.read_exact(&mut places)).map_err(bad(path))?;
        let places = places.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        Ok(Self { file: Mutex::new(file), rate, len, places, parts: (0..count).map(|_| RwLock::new(None)).collect(), missed: AtomicU32::new(0) })
    }

    fn load(&self, k: usize) -> std::io::Result<Option<Box<[f32]>>> {
        let Some(place) = self.places.get(k).and_then(|p| p.checked_sub(1)) else { return Ok(None) };
        let mut d = vec![0u8; BYTES];
        {
            let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
            f.seek(SeekFrom::Start(HEAD + place as u64 * BYTES as u64))?;
            f.read_exact(&mut d)?;
        }
        Ok(Some(d.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()))
    }

    /// Everything from one sample to another, straight from the disk. Beyond the end there is silence.
    pub fn read(&self, range: Range<usize>) -> Result<[Vec<f32>; 2]> {
        let mut out = [vec![0.0; range.len()], vec![0.0; range.len()]];
        for k in range.start / PART..range.end.min(self.len).div_ceil(PART) {
            let Some(d) = self.load(k).map_err(|e| Error(format!("A kept sound could not be read: {e}")))? else { continue };
            let (a, b) = (range.start.max(k * PART), range.end.min((k + 1) * PART));
            for (side, out) in out.iter_mut().enumerate() { out[a - range.start..b - range.start].copy_from_slice(&d[side * PART..][a - k * PART..b - k * PART]) }
        }
        Ok(out)
    }

    /// Brings these samples into memory, and lets everything else go.
    pub(crate) fn hold(&self, ranges: &[Range<i64>], forget: bool) {
        for (k, part) in self.parts.iter().enumerate() {
            if self.places[k] == 0 { continue }
            let (a, b) = ((k * PART) as i64, ((k + 1) * PART) as i64);
            let wanted = ranges.iter().any(|r| r.start < b && r.end > a);
            let here = part.read().unwrap_or_else(|e| e.into_inner()).is_some();
            if wanted == here || (here && !forget) { continue }
            // Read and freed while nobody waits for it.
            let mut new = if wanted { self.load(k).ok().flatten() } else { None };
            std::mem::swap(&mut *part.write().unwrap_or_else(|e| e.into_inner()), &mut new);
        }
    }

    /// Adds `gain` times what stands from `from` on. Never waits: a part that is not there is left out.
    pub(crate) fn add(&self, from: i64, out: &mut [[f32; BLOCK]; 2], n: usize, gain: impl Fn(usize) -> f32) {
        let end = (self.len as i64 - from).clamp(0, n as i64) as usize;
        let mut i = (-from).clamp(0, n as i64) as usize;
        while i < end {
            let at = (from + i as i64) as usize;
            let (k, begin) = (at / PART, at % PART);
            let m = (PART - begin).min(end - i);
            if self.places[k] > 0 {
                match self.parts[k].try_read().ok().as_deref() {
                    Some(Some(d)) => for (side, out) in out.iter_mut().enumerate() {
                        for (j, (o, x)) in out[i..i + m].iter_mut().zip(&d[side * PART + begin..][..m]).enumerate() { *o += x * gain(i + j) }
                    },
                    _ => { self.missed.fetch_add(1, Relaxed); }
                }
            }
            i += m;
        }
    }
}

/// Writes such a file, part by part. It only takes its name once it is complete.
pub struct Writer {
    file: std::io::BufWriter<File>,
    path: PathBuf,
    temp: PathBuf,
    rate: u32,
    places: Vec<u32>,
    stored: u32,
    /// What does not fill a part yet.
    rest: [Vec<f32>; 2],
    len: usize,
}

impl Writer {
    pub fn new(path: &Path, rate: u32) -> Result<Self> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let temp = path.with_extension(format!("{}-{}", std::process::id(), COUNT.fetch_add(1, Relaxed)));
        let mut file = std::io::BufWriter::new(File::create(&temp)?);
        file.write_all(&[0; HEAD as usize])?;
        Ok(Self { file, path: path.to_owned(), temp, rate, places: vec![], stored: 0, rest: [vec![], vec![]], len: 0 })
    }
    pub fn push(&mut self, sound: [&[f32]; 2]) -> Result<()> {
        self.len += sound[0].len();
        for (r, s) in self.rest.iter_mut().zip(sound) { r.extend_from_slice(s) }
        while self.rest[0].len() >= PART { self.part()? }
        Ok(())
    }
    fn part(&mut self) -> Result<()> {
        let n = self.rest[0].len().min(PART);
        if self.rest.iter().any(|r| r[..n].iter().any(|x| x.abs() > SILENCE)) {
            for r in &self.rest {
                for i in 0..PART { self.file.write_all(&if i < n { r[i] } else { 0.0 }.to_le_bytes())? }
            }
            self.stored += 1;
            self.places.push(self.stored);
        } else { self.places.push(0) }
        for r in &mut self.rest { r.drain(..n); }
        Ok(())
    }
    pub fn finish(mut self) -> Result<()> {
        while !self.rest[0].is_empty() { self.part()? }
        for p in &self.places { self.file.write_all(&p.to_le_bytes())? }
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(MARK)?;
        for x in [self.rate as u64, self.len as u64, HEAD + self.stored as u64 * BYTES as u64] { self.file.write_all(&x.to_le_bytes())? }
        self.file.flush()?;
        std::fs::rename(&self.temp, &self.path)?;
        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Gone already once it has its name.
        let _ = std::fs::remove_file(&self.temp);
    }
}

/// Where a reel lies in a song: the sample at which it begins, and for one that only holds the loop, the loop.
#[derive(Clone)]
pub(crate) struct Laid {
    pub reel: Arc<Reel>,
    pub start: i64,
    pub round: Option<(i64, i64)>,
}

impl Laid {
    /// What is needed to go on from a place for so long, also after the loop begins again.
    fn wants(&self, position: i64, loop_range: Option<(i64, i64)>, ahead: i64) -> Vec<Range<i64>> {
        let mut out = vec![];
        let mut want = |from: i64, n: i64| match self.round {
            None => out.push(from - self.start - PART as i64 / 2..from - self.start + n),
            // The end of one round still rings in the next.
            Some((a, b)) => for turn in 0..=TURNS { let q = from - a - self.start + turn * (b - a); out.push(q - PART as i64 / 2..q + n) },
        };
        want(position, ahead);
        if let Some((a, _)) = loop_range.filter(|l| position < l.1) { want(a, ahead / 2) }
        out
    }
}

/// So many rounds of a loop ring on into the present one.
pub(crate) const TURNS: i64 = 8;

/// Reads ahead for everything that plays, on a thread of its own.
pub(crate) struct Keeper(Arc<Mutex<Playing>>);

#[derive(Default)]
struct Playing {
    reels: Vec<Laid>,
    loop_range: Option<(i64, i64)>,
    rate: i64,
}

impl Keeper {
    pub fn new(shared: &Arc<Shared>, rate: u32) -> Self {
        let playing = Arc::new(Mutex::new(Playing { rate: rate as i64, ..Default::default() }));
        let (here, shared): (Weak<Mutex<Playing>>, _) = (Arc::downgrade(&playing), Arc::downgrade(shared));
        std::thread::spawn(move || {
            while let (Some(p), Some(s)) = (here.upgrade(), shared.upgrade()) {
                let (reels, round, rate) = { let p = p.lock().unwrap_or_else(|e| e.into_inner()); (p.reels.clone(), p.loop_range, p.rate) };
                drop(p);
                for l in reels { l.reel.hold(&l.wants(s.position.load(Relaxed), round, rate * 3), true) }
                drop(s);
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
        });
        Self(playing)
    }
    /// These play from now on, from this place. What is needed first is there when this returns.
    pub fn play(&self, reels: Vec<Laid>, loop_range: Option<(i64, i64)>, position: i64) {
        let rate = {
            let mut p = self.0.lock().unwrap_or_else(|e| e.into_inner());
            (p.reels, p.loop_range) = (reels, loop_range);
            p.rate
        };
        self.go_to(position, rate);
    }
    pub fn seek(&self, position: i64) {
        let rate = self.0.lock().unwrap_or_else(|e| e.into_inner()).rate;
        self.go_to(position, rate);
    }
    fn go_to(&self, position: i64, rate: i64) {
        let (reels, round) = { let p = self.0.lock().unwrap_or_else(|e| e.into_inner()); (p.reels.clone(), p.loop_range) };
        for l in reels { l.reel.hold(&l.wants(position, round, rate), false) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let path = std::env::temp_dir().join(format!("kanade-reel-{}.sound", std::process::id()));
        let n = PART * 3 + 1234;
        // A silent part in the middle takes no room.
        let sound: [Vec<f32>; 2] = std::array::from_fn(|s| (0..n).map(|i| if i / PART == 1 { 0.0 } else { (i as f32 * 0.01 + s as f32).sin() }).collect());
        let mut w = Writer::new(&path, 48000).unwrap();
        for a in (0..n).step_by(10_000) { let b = (a + 10_000).min(n); w.push([&sound[0][a..b], &sound[1][a..b]]).unwrap() }
        w.finish().unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() < (3 * BYTES + 200) as u64);
        let r = Reel::open(&path).unwrap();
        assert_eq!((r.rate, r.len), (48000, n));
        assert!(r.read(0..n).unwrap() == sound);
        assert_eq!(r.read(n - 5..n + 5).unwrap()[0][5..], [0.0; 5]);
        // Only what was asked for is there, and what is missing is counted rather than waited for.
        let from = 2 * PART as i64 - 100;
        r.hold(&[from..from + 300], true);
        let mut out = [[0.0; BLOCK]; 2];
        r.add(from, &mut out, BLOCK, |_| 1.0);
        assert!((0..BLOCK).all(|i| out[1][i] == sound[1][from as usize + i]) && r.missed.load(Relaxed) == 0);
        r.add(0, &mut out, BLOCK, |_| 1.0);
        assert_eq!(r.missed.load(Relaxed), 1);
        // Before the beginning and after the end there is nothing.
        let mut out = [[0.0; BLOCK]; 2];
        r.hold(&[0..10, n as i64 - 10..n as i64], true);
        r.add(-100, &mut out, BLOCK, |_| 1.0);
        assert!(out[0][..100].iter().all(|x| *x == 0.0) && out[0][101] == sound[0][1]);
        r.add(n as i64 + 5, &mut out, BLOCK, |_| 1.0);
        drop(r);
        std::fs::remove_file(path).unwrap();
    }
}
