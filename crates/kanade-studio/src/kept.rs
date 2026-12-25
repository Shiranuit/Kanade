//! Sounds of single tracks, kept on disk so that nothing is played twice.
//!
//! A kept sound is named after everything that shapes it: the notes, the instrument, the effects, the tempo.
//! So it is found again as long as nothing of that changes, and simply not found once something does.
//! A track with a kept sound is played like a recording; its level, place and sends still work.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kanade_core::{Content, EffectKind, Id, Instrument, MASTER, Project, Result, Source, Target, file};
use kanade_engine::{Request, Sample};

use crate::settings::Shelf;
use crate::Studio;

/// Changes when the same notes no longer give the same sound.
const VERSION: u32 = 1;

pub struct Kept {
    folder: PathBuf,
    settings: Arc<Shelf>,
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
        t.name.clear();
        t.color = kanade_core::PALETTE[0];
        (t.gain_db, t.pan, t.mute, t.solo, t.frozen, t.layer) = (0.0, 0.0, false, false, false, None);
        t.sends.clear();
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
    pub(crate) fn new(folder: PathBuf, settings: Arc<Shelf>) -> Self {
        Self { folder, settings }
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
        self.folder.join(format!("{}.sound", name.concat()))
    }

    /// Lets the kept sounds stand in for those of the given tracks. Each begins at the given beat, and may have to end at one.
    fn put_in(&self, p: &mut Project, tracks: &[Stand]) {
        let clock = p.clock();
        for Stand { track: id, path, from, until } in tracks {
            let Ok((rate, first, len)) = Sample::kept_size(path) else { continue };
            // Remembers when it was last of use.
            if let Ok(f) = std::fs::File::options().append(true).open(path) { let _ = f.set_modified(std::time::SystemTime::now()); }
            let Ok(t) = p.track_mut(*id) else { continue };
            t.source = Source::Recordings;
            t.effects.clear();
            p.clips.retain(|c| c.track != *id);
            if len == 0 { continue }
            let at = |n: usize| clock.beat(clock.seconds(*from) + n as f64 / rate as f64);
            let (a, b) = (at(first), at(first + len).min(until.unwrap_or(f64::INFINITY)));
            if b <= a { continue }
            let _ = p.add_clip(*id, a, b - a, Content::audio(path.clone()));
        }
    }

    /// The song for playing it live: frozen tracks play what is kept of them, if anything. With the tracks that do.
    pub(crate) fn rest(&self, p: &Project, rate: u32, awake: impl Fn(Id) -> bool) -> (Project, Vec<Id>) {
        let list: Vec<Stand> = p.rows().filter(|t| t.frozen && !awake(t.id)).filter_map(|t| Some(Stand { track: t.id, path: self.file(&solo(p, t.id)?, rate, None), from: 0.0, until: None })).filter(|x| x.path.is_file()).collect();
        let mut p = p.clone();
        self.put_in(&mut p, &list);
        (p, list.into_iter().map(|x| x.track).collect())
    }

    /// Frozen tracks whose present sound is not kept yet.
    pub(crate) fn missing(&self, p: &Project, rate: u32) -> Vec<(Id, PathBuf)> {
        p.rows().filter(|t| t.frozen).filter_map(|t| Some((t.id, self.file(&solo(p, t.id)?, rate, None)))).filter(|x| !x.1.is_file()).collect()
    }

    /// Plays one track alone and keeps its sound. False when something of it could not be loaded.
    pub(crate) fn make(&self, s: &Studio, p: &Project, id: Id, path: &Path, rate: u32, range: Option<(f64, f64)>, progress: impl FnMut(f32) -> bool) -> Result<bool> {
        let Some(alone) = solo(p, id) else { return Ok(false) };
        let r = s.play_out(&alone, &Request { rate, range, tail: 30.0, floor: 3e-6, ..Default::default() }, progress)?;
        if !r.problems.is_empty() { return Ok(false) }
        std::fs::create_dir_all(&self.folder)?;
        Sample::keep(path, &r.sound, rate)?;
        self.tidy(path);
        Ok(true)
    }

    /// Forgets what has not been used for the longest time, down to the space the user allows.
    fn tidy(&self, not: &Path) {
        let Ok(list) = std::fs::read_dir(&self.folder) else { return };
        let mut list: Vec<_> = list.flatten().filter_map(|e| { let m = e.metadata().ok()?; Some((m.modified().ok()?, m.len(), e.path())) }).filter(|x| x.2.extension().is_some_and(|e| e == "sound")).collect();
        list.sort();
        let mut all: u64 = list.iter().map(|x| x.1).sum();
        let most = self.settings.get().kept_gb() as u64 * 1_000_000_000;
        for (_, size, path) in list {
            if all <= most { break }
            if path != not && std::fs::remove_file(&path).is_ok() { all -= size }
        }
    }

    /// Space in use, in bytes.
    pub fn size(&self) -> u64 {
        std::fs::read_dir(&self.folder).map_or(0, |l| l.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
    }
    pub fn clear(&self) {
        for e in std::fs::read_dir(&self.folder).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|e| e == "sound")) { let _ = std::fs::remove_file(e.path()); }
    }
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

    /// Plays frozen tracks again in the background, once nobody has changed them for a moment.
    pub(crate) fn refreeze(&self, seen: &mut std::collections::HashMap<kanade_core::SongId, (u64, std::time::Instant)>, failed: &mut std::collections::HashSet<PathBuf>) {
        for song in self.workspace.songs() {
            let Some(live) = self.running(song.id) else { continue };
            let (revision, p) = { let s = song.lock(); (s.revision(), s.project().clone()) };
            let now = std::time::Instant::now();
            let since = seen.entry(song.id).or_insert((revision, now));
            if since.0 != revision { *since = (revision, now) }
            let rate = live.status().rate;
            if rate == 0 || since.1.elapsed() < std::time::Duration::from_millis(1500) || !p.rows().any(|t| t.frozen) { continue }
            for (id, path) in self.kept.missing(&p, rate) {
                if failed.contains(&path) { continue }
                let name = p.track(id).map_or(String::new(), |t| t.name.clone());
                let job = self.jobs.begin(format!("Freeze {name}"), kanade_core::Author::User, Some(song.id));
                let done = job.run(|| {
                    let _core = self.cores.take();
                    if self.kept.make(self, &p, id, &path, rate, None, crate::jobs::tell)? { Ok("Done".into()) } else { kanade_core::fail("Something of it could not be loaded") }
                });
                if done.is_err() { failed.insert(path); }
                live.look_again();
            }
        }
    }
}
