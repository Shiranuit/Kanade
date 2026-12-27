//! Sounds of single tracks, kept on disk so that nothing is played twice.
//!
//! A kept sound is named after everything that shapes it: the notes, the instrument, the effects, the tempo.
//! So it is found again as long as nothing of that changes, and simply not found once something does.
//! A track with a kept sound is played from there; its level, place and sends still work.
//!
//! Frozen tracks always have one. The others get one by themselves once a song needs much of the computer, and rest until
//! they are changed. When only some notes have changed, only the stretch around them is played again.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use kanade_core::{Automation, Clip, Content, EffectKind, Id, Instrument, MASTER, Note, Pattern, Project, Result, Source, Target, TempoPoint, Track, file, midi};
use kanade_engine::{Reel, Request, reel::Writer};
use kanade_plugins::Plugins;

use crate::settings::{Shelf, When};
use crate::{Studio, lock};

/// Changes when the same notes no longer give the same sound.
const VERSION: u32 = 2;
/// Nobody has changed a track for so long before its sound is kept.
const CALM: Duration = Duration::from_millis(1500);

pub struct Kept {
    /// Where it is unless the user wants another place.
    home: PathBuf,
    settings: Arc<Shelf>,
    /// The file of each track as it was last looked at, by song and track.
    seen: Mutex<HashMap<(kanade_core::SongId, Id, u32), Seen>>,
    /// What was last kept of a track, to go on from when only a little changes.
    last: Mutex<HashMap<(Id, u32), (Project, PathBuf)>>,
    /// How many seconds were played for changes, and how many had to be played anyway.
    pub played: Mutex<(f64, f64)>,
}

struct Seen {
    face: Face,
    path: Option<PathBuf>,
    since: Instant,
    /// The same for a loop.
    round: Option<((f64, f64), PathBuf, Instant)>,
}

/// Everything that shapes the sound of a track, quick to compare: what has not changed is still the same in memory.
#[derive(PartialEq)]
struct Face {
    tempo: Vec<TempoPoint>,
    beats_per_bar: u32,
    track: Track,
    clips: Vec<Clip>,
    patterns: Vec<Shared>,
    automation: Vec<Automation>,
}
struct Shared(Arc<Pattern>);
impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) || self.0.notes == other.0.notes && self.0.swell == other.0.swell && self.0.length == other.0.length }
}

impl Face {
    fn of(p: &Project, id: Id) -> Option<Self> {
        let clips: Vec<Clip> = p.clips.iter().filter(|c| c.track == id && !c.mute).cloned().collect();
        if clips.is_empty() { return None }
        let mut track = p.track(id).ok()?.clone();
        plain(&mut track);
        let used: HashSet<Id> = clips.iter().filter_map(|c| c.pattern()).collect();
        let owns = |x: Id| x == id || track.effects.iter().chain(clips.iter().flat_map(|c| c.effects())).any(|e| e.id == x);
        let automation = p.automation.iter().filter(|a| match a.target { Target::EffectMix { effect } => owns(effect), Target::PluginParam { owner, .. } => owns(owner), _ => false }).cloned().collect();
        let patterns = p.patterns.iter().filter(|q| used.contains(&q.id)).map(|q| Shared(q.clone())).collect();
        Some(Self { tempo: p.tempo.clone(), beats_per_bar: p.beats_per_bar, clips, patterns, automation, track })
    }
}

/// Without what does not shape its own sound.
fn plain(t: &mut Track) {
    t.name.clear();
    t.color = kanade_core::PALETTE[0];
    (t.gain_db, t.pan, t.mute, t.solo, t.frozen, t.layer) = (0.0, 0.0, false, false, false, None);
    t.sends.clear();
    t.output = None;
}

/// The beats between which the notes of two versions of a track differ, when nothing else does.
fn changed(a: &Project, b: &Project) -> Option<(f64, f64)> {
    let swells = |p: &Project| p.clips.iter().filter_map(|c| p.pattern(c.pattern()?).ok().map(|q| (c.start, c.length, c.offset, q.length, q.swell.clone()))).filter(|x| !x.4.is_empty()).collect::<Vec<_>>();
    let recordings = |p: &Project| p.clips.iter().filter(|c| c.pattern().is_none()).cloned().collect::<Vec<_>>();
    if a.tempo != b.tempo || a.beats_per_bar != b.beats_per_bar || a.tracks != b.tracks || a.automation != b.automation || swells(a) != swells(b) || recordings(a) != recordings(b) { return None }
    let list = |p: &Project| { let mut n: Vec<Note> = midi::song_notes(p).into_iter().map(|n| n.1).collect(); n.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)).then(a.length.total_cmp(&b.length)).then(a.velocity.cmp(&b.velocity))); n };
    let (a, b) = (list(a), list(b));
    let same = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let after = a[same..].iter().rev().zip(b[same..].iter().rev()).take_while(|(a, b)| a == b).count();
    let other = || a[same..a.len() - after].iter().chain(&b[same..b.len() - after]);
    let from = other().map(|n| n.start).fold(f64::INFINITY, f64::min);
    from.is_finite().then(|| (from, other().map(|n| n.end()).fold(from, f64::max)))
}

/// The second from which a track has to be played again so that everything at `second` sounds as it should:
/// what still echoes, and notes that began long before.
fn run_in(p: &Project, second: f64) -> f64 {
    let clock = p.clock();
    let notes: Vec<(f64, f64)> = midi::song_notes(p).iter().map(|(_, n)| (clock.seconds(n.start), clock.seconds(n.end()))).collect();
    let mut from = second - if p.effects().next().is_some() { 12.0 } else { 4.0 };
    // Notes are in order, so one look from the last to the first is enough.
    for (a, b) in notes.iter().rev() { if *a < from && *b > from { from = *a - 0.01 } }
    from.max(0.0)
}

/// Does a track sound the same in both, by itself?
pub(crate) fn same(a: &Project, b: &Project, id: Id) -> bool {
    Face::of(a, id).is_some_and(|f| Face::of(b, id) == Some(f))
}

/// Is this one of the files kept here? Others are never touched.
fn is_own(f: &Path) -> bool {
    f.extension().is_some_and(|e| e == "sound") && f.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Writes a finished sound, without the silence at its end.
fn write(path: &Path, sound: &[Vec<f32>; 2], rate: u32) -> Result<()> {
    let n = sound[0].len().min(sound[1].len());
    let end = (0..n).rev().find(|i| sound[0][*i].abs().max(sound[1][*i].abs()) > 1e-6).map_or(0, |i| i + 1);
    let mut w = Writer::new(path, rate)?;
    w.push([&sound[0][..end], &sound[1][..end]])?;
    w.finish()
}

/// The song with nothing but one track, as it sounds before its level, place and sends.
fn solo(p: &Project, id: Id) -> Option<Project> {
    let mut p = p.clone();
    p.clips.retain(|c| c.track == id && !c.mute);
    if p.clips.is_empty() { return None }
    p.tracks.retain(|t| t.id == id || t.id == MASTER);
    p.patterns.retain(|q| p.clips.iter().any(|c| c.pattern() == Some(q.id)));
    (p.name, p.author, p.notes, p.key, p.loop_range) = Default::default();
    (p.markers, p.comments, p.layers, p.recipes) = Default::default();
    (p.scenes, p.runs, p.orders, p.exits, p.style) = Default::default();
    (p.choices, p.versions, p.ask, p.origins) = Default::default();
    p.patterns.iter_mut().filter(|q| q.theme.is_some()).for_each(|q| Arc::make_mut(q).theme = None);
    p.patterns.iter_mut().for_each(|q| Arc::make_mut(q).name.clear());
    for t in &mut p.tracks {
        plain(t);
        if t.id == MASTER { t.effects.clear() } else { t.output = Some(MASTER) }
    }
    let effects: Vec<Id> = p.effects().map(|e| e.id).collect();
    p.automation.retain(|a| match a.target {
        Target::EffectMix { effect } => effects.contains(&effect),
        Target::PluginParam { owner, .. } => owner == id || effects.contains(&owner),
        _ => false,
    });
    Some(p)
}

/// Do external plugins shape this track? They are slow, and may sound a little different every time.
fn has_plugins(p: &Project, id: Id) -> bool {
    let plugin = |e: &kanade_core::Effect| matches!(*e.kind, EffectKind::Plugin(_));
    p.track(id).is_ok_and(|t| matches!(t.instrument().map(|i| &**i), Some(Instrument::Plugin(_))) || t.effects.iter().any(plugin))
        || p.clips.iter().any(|c| c.track == id && c.effects().iter().any(plugin))
}

impl Kept {
    pub(crate) fn new(home: PathBuf, settings: Arc<Shelf>) -> Self {
        Self { home, settings, seen: Mutex::default(), last: Mutex::default(), played: Mutex::default() }
    }

    /// Where the sounds are. In a place the user chose they get a folder of their own.
    pub fn folder(&self) -> PathBuf {
        self.settings.get().cache_folder.map_or_else(|| self.home.clone(), |f| f.join("Kanade kept sounds"))
    }

    /// The file for a track as it is now, whether it exists or not.
    fn file(&self, alone: &Project, rate: u32, range: Option<(f64, f64)>) -> PathBuf {
        let mut text = serde_json::to_vec(alone).unwrap_or_default();
        let mut files: Vec<PathBuf> = vec![];
        file::each_path(&mut alone.clone(), |f| files.push(f.clone()));
        for (id, r) in file::plugins(alone) {
            files.push(r.path.clone());
            (id, &r.state.component, &r.state.controller).hash(&mut Bytes(&mut text));
        }
        files.extend(file::patches(alone).iter().flat_map(|x| &x.1.parts).filter_map(|q| kanade_engine::packs::find(q.kind.set()?)));
        files.sort();
        files.dedup();
        for f in files {
            // A sound that was replaced under the same name is another sound.
            let m = std::fs::metadata(&f).ok();
            (m.as_ref().map(|m| m.len()), m.and_then(|m| m.modified().ok()), rate).hash(&mut Bytes(&mut text));
        }
        let name: Vec<String> = (0..2).map(|i| {
            let mut h = DefaultHasher::new();
            (VERSION, rate, range.map(|r| (r.0.to_bits(), r.1.to_bits())), i, &text).hash(&mut h);
            format!("{:016x}", h.finish())
        }).collect();
        self.folder().join(format!("{}.sound", name.concat()))
    }

    /// The files for a track as it is now, since when it is so, and the same for the loop. Quick when nothing has changed.
    fn look(&self, song: kanade_core::SongId, p: &Project, id: Id, rate: u32) -> Option<(PathBuf, Instant, Option<(PathBuf, Instant)>)> {
        let face = Face::of(p, id)?;
        let now = Instant::now();
        let mut all = lock(&self.seen);
        let fresh = all.get(&(song, id, rate)).is_none_or(|s| s.face != face || s.path.as_ref().is_some_and(|f| f.parent() != Some(&*self.folder())));
        if fresh {
            let path = solo(p, id).map(|x| self.file(&x, rate, None));
            all.insert((song, id, rate), Seen { face, path, since: now, round: None });
        }
        let s = all.get_mut(&(song, id, rate))?;
        let path = s.path.clone()?;
        if s.round.as_ref().map(|r| r.0) != p.loop_range {
            s.round = p.loop_range.filter(|l| l.0 < p.end()).and_then(|l| Some((l, self.file(&solo(p, id)?, rate, Some(l)), now)));
        }
        Some((path, s.since, s.round.as_ref().map(|r| (r.1.clone(), r.2))))
    }

    /// The kept sound of a track as it is now, and that of the loop, as far as they are there.
    pub(crate) fn found(&self, song: kanade_core::SongId, p: &Project, id: Id, rate: u32) -> Option<(PathBuf, Option<PathBuf>)> {
        let (path, _, round) = self.look(song, p, id, rate)?;
        path.is_file().then(|| (path, round.map(|r| r.0).filter(|r| r.is_file())))
    }

    /// Lets the kept sounds stand in for those of the given tracks. Each begins at the given beat, and may have to end at one.
    fn put_in(&self, p: &mut Project, tracks: &[Stand]) {
        let clock = p.clock();
        for Stand { track: id, path, from, until } in tracks {
            let Ok(reel) = Reel::open(path) else { continue };
            touch(path);
            let Ok(t) = p.track_mut(*id) else { continue };
            t.source = Source::Recordings;
            t.effects.clear();
            p.clips.retain(|c| c.track != *id);
            let (a, b) = (*from, clock.beat(clock.seconds(*from) + reel.len as f64 / reel.rate as f64).min(until.unwrap_or(f64::INFINITY)));
            if b <= a { continue }
            let _ = p.add_clip(*id, a, b - a, Content::audio(path.clone()));
        }
    }

    /// Plays one track alone and keeps its sound. False when something of it could not be loaded.
    pub(crate) fn make(&self, s: &Studio, p: &Project, id: Id, path: &Path, rate: u32, range: Option<(f64, f64)>, mut progress: impl FnMut(f32) -> bool) -> Result<bool> {
        let Some(alone) = solo(p, id) else { return Ok(false) };
        std::fs::create_dir_all(self.folder())?;
        // Extensions and plugins may go on from what they played before, so they are always played from the start.
        let old = if range.is_none() && !has_plugins(p, id) { lock(&self.last).get(&(id, rate)).filter(|l| l.1 != path && l.1.is_file()).cloned() } else { None };
        let mended = old.is_some_and(|(old, file)| changed(&old, &alone).is_some_and(|span| mend(&file, path, &alone, rate, span, &mut |x, n| { lock(&self.played).0 += n as f64 / rate as f64; progress(x) }).unwrap_or(false)));
        if !mended {
            let r = s.play_out(&alone, &Request { rate, range, tail: 30.0, floor: 3e-6, ..Default::default() }, progress)?;
            if !r.problems.is_empty() { return Ok(false) }
            lock(&self.played).1 += r.sound[0].len() as f64 / rate as f64;
            write(path, &r.sound, rate)?;
        }
        if range.is_none() { lock(&self.last).insert((id, rate), (alone, path.to_owned())); }
        self.tidy(&HashSet::from([path.to_owned()]), 0);
        Ok(true)
    }

    /// Forgets what has not been used for the longest time, until there is room for `more` bytes in what the user allows.
    /// False when that is not possible.
    fn tidy(&self, not: &HashSet<PathBuf>, more: u64) -> bool {
        let Ok(list) = std::fs::read_dir(self.folder()) else { return true };
        let mut list: Vec<(SystemTime, u64, PathBuf)> = list.flatten().filter(|e| is_own(&e.path())).filter_map(|e| { let m = e.metadata().ok()?; Some((m.modified().ok()?, m.len(), e.path())) }).collect();
        list.sort();
        let mut all: u64 = list.iter().map(|x| x.1).sum();
        let most = self.settings.get().kept_gb() as u64 * 1_000_000_000;
        for (_, size, path) in list {
            if all + more <= most { break }
            if !not.contains(&path) && std::fs::remove_file(&path).is_ok() { all -= size }
        }
        all + more <= most
    }

    /// Space in use, in bytes.
    pub fn size(&self) -> u64 {
        std::fs::read_dir(self.folder()).map_or(0, |l| l.flatten().filter(|e| is_own(&e.path())).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
    }
    /// Deletes all kept sounds. Whatever is needed is played again.
    pub fn clear(&self) {
        for e in std::fs::read_dir(self.folder()).into_iter().flatten().flatten().filter(|e| is_own(&e.path())) { let _ = std::fs::remove_file(e.path()); }
    }
}

/// Remembers that a file was of use now.
pub(crate) fn touch(path: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(path) { let _ = f.set_modified(SystemTime::now()); }
}

/// Makes the sound of a changed track from that of the one before: only what may differ is played again. False when it
/// was stopped or something is missing.
fn mend(old: &Path, new: &Path, p: &Project, rate: u32, span: (f64, f64), progress: &mut dyn FnMut(f32, usize) -> bool) -> Result<bool> {
    let (clock, r) = (p.clock(), Reel::open(old)?);
    let at = |s: f64| (s.max(0.0) * rate as f64) as usize;
    let (from, to) = (clock.seconds(span.0), clock.seconds(span.1));
    // A little before the first new note, both are the same: there one goes over into the other.
    let (start, fade) = (at(from - 0.06), at(0.01));
    let first = at(run_in(p, from - 0.06));
    // The same again for so long means that nothing of the change still echoes.
    let calm = at(2.5);
    let mut out = Writer::new(new, rate)?;
    let copy = |out: &mut Writer, a: usize, b: usize| -> Result<()> {
        for a in (a..b).step_by(1 << 20) { let d = r.read(a..(a + (1 << 20)).min(b))?; out.push([&d[0], &d[1]])? }
        Ok(())
    };
    copy(&mut out, 0, start.min(r.len))?;
    if start > r.len { let gap = vec![0.0; start - r.len]; out.push([&gap, &gap])? }
    // The old sound beside the new one, as far as it is needed.
    let (mut beside, mut beside_at) = ([vec![], vec![]], 0usize);
    let (mut same, mut next, mut failed) = (0usize, start, None);
    let (body, end) = (at(clock.seconds(p.end())) as f32, at(to));
    let (problems, over) = kanade_engine::again(p, Box::new(Plugins::default()), rate, first as i64, |at, s| {
        let (at, n) = (at as usize, s[0].len());
        if at + n <= start { return progress(0.0, n) }
        if at < beside_at || at + n > beside_at + beside[0].len() {
            match r.read(at..at + (1 << 17)) { Ok(d) => (beside, beside_at) = (d, at), Err(e) => { failed = Some(e); return false } }
        }
        let skip = next.saturating_sub(at).min(n);
        let was: [&[f32]; 2] = std::array::from_fn(|k| &beside[k][at - beside_at..][..n]);
        let mut now = [s[0].to_vec(), s[1].to_vec()];
        for k in 0..2 { for i in skip..n { let g = ((at + i - start) as f32 / fade as f32).min(1.0); now[k][i] = was[k][i] + (s[k][i] - was[k][i]) * g } }
        if let Err(e) = out.push([&now[0][skip..], &now[1][skip..]]) { failed = Some(e); return false }
        next = at + n;
        let near = (0..2).all(|k| s[k].iter().zip(was[k]).all(|(a, b)| (a - b).abs() < 2e-5));
        same = if near && at > end { same + n } else { 0 };
        same < calm && progress((at.saturating_sub(start) as f32 / (body - start as f32).max(1.0)).min(1.0), n)
    });
    if let Some(e) = failed { return Err(e) }
    if !problems.is_empty() || !over && same < calm { return Ok(false) }
    if !over { copy(&mut out, next, r.len)? }
    out.finish()?;
    Ok(true)
}

/// A kept sound in place of a track.
struct Stand {
    track: Id,
    path: PathBuf,
    from: f64,
    until: Option<f64>,
}

/// Collects what is hashed, so that all of it goes into both halves of the name.
struct Bytes<'a>(&'a mut Vec<u8>);

impl Hasher for Bytes<'_> {
    fn write(&mut self, bytes: &[u8]) { self.0.extend_from_slice(bytes) }
    fn finish(&self) -> u64 { 0 }
}

impl Studio {
    /// The same song, with kept sounds in place of frozen tracks and those with external plugins. What has changed
    /// since is played first, on several cores. With `only_known`, nothing is played for it.
    /// Must not be called while holding a core.
    pub(crate) fn prepared(&self, p: &Project, rate: u32, range: Option<(f64, f64)>, only_known: bool, progress: impl FnMut(f32) -> bool + Send) -> Result<Project> {
        let range = range.filter(|r| r.0 > 0.0 || r.1 < p.end() - 1e-6);
        let mut list = vec![];
        for t in p.rows().filter(|t| t.frozen || has_plugins(p, t.id)) {
            let Some(alone) = solo(p, t.id) else { continue };
            if range.is_some_and(|r| !alone.clips.iter().any(|c| c.start < r.1 && c.end() > r.0)) { continue }
            let mut x = Stand { track: t.id, path: self.kept.file(&alone, rate, range), from: range.map_or(0.0, |r| r.0), until: None };
            if only_known && let Some(r) = range && !x.path.is_file() {
                // The sound of the whole song will do for a listen, cut where the part ends.
                x = Stand { track: t.id, path: self.kept.file(&alone, rate, None), from: 0.0, until: Some(r.1) };
            }
            list.push(x);
        }
        let missing: Vec<(usize, &Stand)> = list.iter().filter(|x| !x.path.is_file()).enumerate().collect();
        if !only_known && !missing.is_empty() {
            let state = std::sync::Mutex::new((progress, vec![0f32; missing.len()]));
            let n = missing.len() as f32;
            self.cores.share(&missing, |(i, x)| self.kept.make(self, p, x.track, &x.path, rate, range, |v| {
                let (f, parts) = &mut *crate::lock(&state);
                parts[*i] = v;
                f(parts.iter().sum::<f32>() / n)
            })).into_iter().collect::<Result<Vec<_>>>()?;
        }
        list.retain(|x| x.path.is_file());
        let mut p = p.clone();
        self.kept.put_in(&mut p, &list);
        Ok(p)
    }

    /// Plays tracks in the background whose sound is to be kept, once nobody has changed them for a moment.
    pub(crate) fn keep_up(&self, failed: &mut HashSet<PathBuf>) {
        let songs: Vec<_> = self.workspace.songs().into_iter().filter_map(|s| Some((self.running(s.id)?, s))).collect();
        let wish = self.settings.get();
        lock(&self.kept.seen).retain(|k, _| songs.iter().any(|s| s.1.id == k.0 & !(1 << 31)));
        // What the open songs use must not be deleted to make room for more of them.
        let mut used: HashSet<PathBuf> = HashSet::new();
        let mut todo = vec![];
        for (live, song) in &songs {
            let (p, status) = (song.project(), live.status());
            if status.rate == 0 { continue }
            let by_itself = match wish.cache { When::Never => false, When::Large => status.heavy, When::Always => true };
            for t in p.rows() {
                let costs = t.instrument().is_some() || !t.effects.is_empty() || p.clips.iter().any(|c| c.track == t.id && !c.effects().is_empty());
                let auto = by_itself && costs && !t.mute && !status.awake.contains(&t.id) && (wish.cache_plugins || !has_plugins(&p, t.id));
                if !t.frozen && !auto { continue }
                let Some((path, since, round)) = self.kept.look(song.id, &p, t.id, status.rate) else { continue };
                used.insert(path.clone());
                let mut files = vec![];
                if !path.is_file() { files.push((path, None)) }
                let mut since = since;
                if let Some((f, s)) = round {
                    used.insert(f.clone());
                    if !f.is_file() { files.push((f, p.loop_range)); since = since.max(s) }
                }
                files.retain(|f| !failed.contains(&f.0));
                if !files.is_empty() && since.elapsed() >= CALM { todo.push(Todo { live: live.clone(), song: song.clone(), p: p.clone(), track: t.id, frozen: t.frozen, files, since, rate: status.rate }) }
            }
        }
        // What has just been worked on goes first. Not too many at once, since more may change meanwhile.
        todo.sort_by_key(|x| std::cmp::Reverse(x.since));
        todo.truncate(self.cores.limit() * 2);
        if todo.is_empty() { return }
        failed.extend(self.cores.share(&todo, |x| self.keep_one(x, &used)).into_iter().flatten());
    }

    /// Gives the files that could not be made.
    fn keep_one(&self, x: &Todo, used: &HashSet<PathBuf>) -> Vec<PathBuf> {
        let mut failed = vec![];
        for (path, range) in &x.files {
            let clock = x.p.clock();
            let seconds = range.map_or(clock.seconds(x.p.end()), |r| clock.seconds(r.1) - clock.seconds(r.0)) + 5.0;
            if !self.kept.tidy(used, (seconds * x.rate as f64 * 8.0) as u64) && !x.frozen { continue }
            // No use going on with what has changed meanwhile.
            let current = || self.kept.look(x.song.id, &x.song.project(), x.track, x.rate).is_some_and(|l| if range.is_none() { l.0 == *path } else { l.2.is_some_and(|r| r.0 == *path) });
            let mut asked = Instant::now();
            let mut go_on = || {
                if asked.elapsed() < Duration::from_millis(300) { return true }
                asked = Instant::now();
                current()
            };
            let mut work = || self.kept.make(self, &x.p, x.track, path, x.rate, *range, |v| go_on() && crate::jobs::tell(v));
            let done = if x.frozen {
                let name = x.p.track(x.track).map_or(String::new(), |t| t.name.clone());
                let job = self.jobs.begin(format!("Freeze {name}"), kanade_core::Author::User, Some(x.song.id));
                job.run(|| if work()? { Ok("Done".into()) } else { kanade_core::fail("Something of it could not be loaded") }).map(|_| true)
            } else { std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or(Ok(false)) };
            if !matches!(done, Ok(true)) && current() { failed.push(path.clone()) }
        }
        x.live.look_again();
        failed
    }
}

/// A track whose sound is to be kept.
struct Todo {
    live: Arc<crate::live::Live>,
    song: Arc<kanade_core::Song>,
    p: Arc<Project>,
    track: Id,
    frozen: bool,
    files: Vec<(PathBuf, Option<(f64, f64)>)>,
    since: Instant,
    rate: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanade_core::{Patch, Synth};

    fn long() -> (Project, Id) {
        let mut p = Project { tempo: vec![TempoPoint { beat: 0.0, bpm: 120.0 }], ..Default::default() };
        let sound: Patch = serde_json::from_str(r#"{ "parts": [{ "name": "a", "part": "stack", "shape": "saw", "hz": "hz" }, { "name": "n", "part": "noise" }, { "name": "e", "part": "envelope", "release": 0.5 }], "out": "(a + n * 0.1) * e", "voices": 8 }"#).unwrap();
        let t = p.add_instrument("Lead", Instrument::Patch(sound));
        p.add_effect(t, EffectKind::preset("reverb").unwrap(), None).unwrap();
        let q = p.add_pattern("Notes", 160.0);
        Arc::make_mut(&mut p.patterns[0]).notes = (0..160).map(|i| Note::new(i as f64, 0.9, 50 + (i * 7 % 24) as u8, 90)).collect();
        p.add_clip(t, 0.0, 160.0, Content::Pattern { pattern: q }).unwrap();
        (p, t)
    }

    /// One note in the middle of 80 seconds: a stretch around it is played again, and gives what the whole would.
    #[test]
    fn only_what_changed_is_played_again() {
        let home = std::env::temp_dir().join(format!("kanade-mend-{}", std::process::id()));
        let studio = Studio::new(&home);
        let (mut p, t) = long();
        let kept = &studio.kept;
        let file = |p: &Project| kept.file(&solo(p, t).unwrap(), 48000, None);
        let whole = |f: &Path| { let r = Reel::open(f).unwrap(); r.read(0..r.len).unwrap() };
        assert!(kept.make(&studio, &p, t, &file(&p), 48000, None, |_| true).unwrap());
        let first = file(&p);
        for (what, change) in [
            ("a note moves", (|n: &mut Vec<Note>| n[80].pitch += 5) as fn(&mut Vec<Note>)),
            ("a note goes", |n| { n.remove(81); }),
            ("the last one is longer", |n| n.last_mut().unwrap().length = 4.0),
            ("the first is softer", |n| n[0].velocity = 40),
        ] {
            *lock(&kept.played) = (0.0, 0.0);
            change(&mut Arc::make_mut(&mut p.patterns[0]).notes);
            let f = file(&p);
            assert!(f != first && kept.make(&studio, &p, t, &f, 48000, None, |_| true).unwrap());
            let played = *lock(&kept.played);
            let mended = whole(&f);
            // Once more from nothing.
            lock(&kept.last).clear();
            std::fs::remove_file(&f).unwrap();
            assert!(kept.make(&studio, &p, t, &f, 48000, None, |_| true).unwrap());
            let new = whole(&f);
            // Silence at the end may be left in, as it takes no room.
            assert!(mended[0].len().abs_diff(new[0].len()) < 48000 * 3, "{what}: {} and {}", mended[0].len(), new[0].len());
            let apart = (0..2).flat_map(|s| mended[s].iter().zip(&new[s])).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
            println!("{what}: {:.1} s played again, {apart} apart", played.0);
            assert!(played.0 > 1.0 && played.0 < 32.0 && played.1 == 0.0 && apart < 2e-3, "{what}: {played:?}, {apart}");
        }
        // Another instrument changes every note.
        *lock(&kept.played) = (0.0, 0.0);
        p.track_mut(t).unwrap().source = Source::Instrument(Arc::new(Instrument::Synth(Synth::default())));
        assert!(kept.make(&studio, &p, t, &file(&p), 48000, None, |_| true).unwrap());
        assert!(lock(&kept.played).0 == 0.0 && lock(&kept.played).1 > 79.0);
        // A file of the user's in the same folder is not touched.
        let other = kept.folder().join("my bell.sound");
        std::fs::write(&other, "x").unwrap();
        kept.clear();
        assert!(other.is_file() && kept.size() == 0);
        drop(studio);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_change_is_found_wherever_it_is() {
        let (p, t) = long();
        let p = solo(&p, t).unwrap();
        assert_eq!(changed(&p, &p), None);
        let with = |f: &dyn Fn(&mut Project)| { let mut q = p.clone(); f(&mut q); q };
        assert_eq!(changed(&p, &with(&|q| Arc::make_mut(&mut q.patterns[0]).notes[10].length = 3.0)), Some((10.0, 13.0)));
        assert_eq!(changed(&p, &with(&|q| q.clips[0].length = 100.0)), Some((100.0, 159.9)));
        assert_eq!(changed(&p, &with(&|q| q.tempo[0].bpm = 90.0)), None);
        assert_eq!(changed(&p, &with(&|q| Arc::make_mut(&mut q.patterns[0]).swell = vec![(0.0, -6.0)])), None);
        // A long note reaches back.
        let q = with(&|q| Arc::make_mut(&mut q.patterns[0]).notes[4].length = 100.0);
        assert!((run_in(&q, 40.0) - 1.99).abs() < 1e-9 && (run_in(&q, 100.0) - 88.0).abs() < 1e-9);
    }
}
