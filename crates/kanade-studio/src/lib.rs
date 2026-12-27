//! Everything Kanade can do with songs. The window and the agents both work through this.

pub mod beside;
pub mod check;
pub mod collection;
pub mod connect;
pub mod cover;
pub mod cores;
pub mod drafts;
pub mod export;
pub mod ideas;
pub mod inside;
pub mod jobs;
pub mod kept;
mod listing;
mod turns;
pub mod live;
pub mod mapping;
pub mod mix;
pub mod desks;
pub mod vault;
pub mod web;
pub mod models;
pub mod origins;
pub mod react;
pub mod ready;
pub mod script;
pub mod shape;
pub mod sources;
pub mod serve;
pub mod settings;
pub mod tools;
pub mod text;
pub mod timbre;
pub mod together;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use kanade_core::{Author, Project, Result, Song, Source, SongId, Workspace, file};
use kanade_engine::{Rendered, Request, Sample};
use kanade_plugins::Plugins;

pub use live::{Heard, Live, Recording, Status, When};
pub use settings::{Settings, Shelf};

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Studio {
    pub workspace: Workspace,
    pub settings: Arc<Shelf>,
    /// What an agent wants the user to see. The window takes it.
    pub view: Mutex<Option<View>>,
    /// Where recordings are kept.
    pub recordings: PathBuf,
    live: Mutex<HashMap<SongId, Arc<Live>>>,
    pub cores: cores::Cores,
    pub jobs: jobs::Jobs,
    pub kept: Arc<kept::Kept>,
    /// What was said about sounds for all songs.
    origins: PathBuf,
    /// Where the user's scripts are.
    pub scripts: PathBuf,
    recovery: PathBuf,
    /// Where the user keeps sounds and extensions for all songs.
    pub own_sounds: PathBuf,
    pub extensions: PathBuf,
    /// Neural networks, one folder each.
    pub models: PathBuf,
    /// Real instruments, made of free recordings that the user has fetched.
    pub instruments: PathBuf,
    /// Held while they are being fetched.
    fetching: Mutex<()>,
    /// A collection of recordings that an assistant would like. The window asks the user.
    pub wished: Mutex<Option<String>>,
    /// What extensions have fetched: sounds, programs, and plugins from archives.
    pub downloads: PathBuf,
    pub desks: desks::Desks,
    sounds: Mutex<Option<Arc<Vec<ready::Ready>>>>,
    /// Extensions that could not be read.
    pub broken: Vec<String>,
    copied: Mutex<HashMap<SongId, u64>>,
    /// Proposals that wait for an answer.
    drafts: Mutex<Vec<drafts::Draft>>,
    /// Which of their changes are tried in the songs.
    trials: Mutex<Vec<ideas::Trial>>,
    pub together: together::Together,
    /// How loud songs are, for a few that were measured lately.
    measured: Mutex<Vec<(Arc<Project>, f64)>>,
    /// What was read from files that are not open, with their age and size.
    facts: Mutex<HashMap<PathBuf, (std::time::SystemTime, u64, collection::Facts)>>,
}

#[derive(Debug, Clone)]
pub struct View {
    pub song: SongId,
    pub panel: Option<tools::Panel>,
    pub track: Option<kanade_core::Id>,
    pub pattern: Option<kanade_core::Id>,
    /// An effect made of nodes, for the sound editor.
    pub effect: Option<kanade_core::Id>,
    pub comment: Option<kanade_core::Id>,
    /// A ready-made sound to be heard.
    pub hear: Option<ready::Ready>,
}

#[derive(Debug, Clone)]
pub struct Recorded {
    pub path: PathBuf,
    pub seconds: f64,
    /// Loudest moment, 0 to 1.
    pub peak: f32,
    /// Beat it was placed at, and the clip.
    pub start: Option<f64>,
    pub clip: Option<kanade_core::Id>,
}

/// Where Kanade keeps its own files.
pub fn home() -> PathBuf {
    std::env::var_os("KANADE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Kanade")))
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".kanade")))
        .unwrap_or_else(|| std::env::temp_dir().join("Kanade"))
}

impl Studio {
    pub fn new(home: &Path) -> Arc<Self> {
        let settings = Arc::new(Shelf::open(home.join("settings.json")));
        kanade_engine::packs::look_in(&sources::folder(home));
        let studio = Arc::new(Self { workspace: Workspace::new(home.join("samples")), cores: cores::Cores::new(settings.clone()), jobs: Default::default(), kept: Arc::new(kept::Kept::new(home.join("kept"), settings.clone())), settings, view: Mutex::default(), recordings: home.join("recordings"), live: Mutex::default(), origins: home.join("origins.json"), scripts: home.join("scripts"), recovery: home.join("recovery"), own_sounds: home.join("sounds"), extensions: home.join("extensions"), models: home.join("models"), instruments: sources::folder(home), fetching: Mutex::default(), wished: Mutex::default(), downloads: home.join("downloads"), desks: Default::default(), sounds: Mutex::default(), broken: ready::prepare(&home.join("extensions")), copied: Mutex::default(), facts: Mutex::default(), drafts: Mutex::default(), trials: Mutex::default(), together: Default::default(), measured: Mutex::default() });
        let weak = Arc::downgrade(&studio);
        std::thread::spawn(move || {
            let mut failed = Default::default();
            loop {
                std::thread::sleep(Duration::from_millis(400));
                let Some(s) = weak.upgrade() else { break };
                s.keep_up(&mut failed);
            }
        });
        let weak = Arc::downgrade(&studio);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let Some(s) = weak.upgrade() else { break };
                s.keep_copies();
            }
        });
        studio
    }

    /// Copies of songs with unsaved changes, in case the program ends unexpectedly.
    pub fn keep_copies(&self) {
        for song in self.workspace.songs() {
            let (dirty, revision, project) = {
                let s = song.lock();
                (s.is_dirty(), s.revision(), s.project().clone())
            };
            if dirty && lock(&self.copied).get(&song.id) != Some(&revision) && std::fs::create_dir_all(&self.recovery).is_ok() && file::save(&project, &self.copy_of(song.id), false).is_ok() {
                lock(&self.copied).insert(song.id, revision);
            }
        }
    }

    fn copy_of(&self, id: SongId) -> PathBuf {
        self.recovery.join(format!("{}-{id}.kanade", std::process::id()))
    }

    fn drop_copy(&self, id: SongId) {
        if lock(&self.copied).remove(&id).is_some() {
            let _ = std::fs::remove_file(self.copy_of(id));
        }
    }

    /// Copies left behind by a program that ended with unsaved work.
    pub fn recoverable(&self) -> Vec<PathBuf> {
        let mine = format!("{}-", std::process::id());
        let Ok(list) = std::fs::read_dir(&self.recovery) else { return vec![] };
        list.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "kanade") && !p.file_name().unwrap_or_default().to_string_lossy().starts_with(&mine)).collect()
    }

    /// The song's live sound, started when first needed.
    pub fn live(&self, id: SongId) -> Result<Arc<Live>> {
        let song = self.workspace.song(id)?;
        Ok(lock(&self.live).entry(id).or_insert_with(|| Live::start(song, self.settings.clone(), self.kept.clone())).clone())
    }

    /// The live sound, only if it is already running.
    pub fn running(&self, id: SongId) -> Option<Arc<Live>> {
        lock(&self.live).get(&id).cloned()
    }

    /// The song with the latest settings of its plugins.
    pub fn current(&self, id: SongId) -> Result<Arc<Project>> {
        let song = self.workspace.song(id)?;
        if let Some(l) = self.running(id) {
            l.collect(&song, &Author::User);
        }
        Ok(song.project())
    }

    pub fn save(&self, id: SongId, path: Option<&Path>, pack: bool) -> Result<PathBuf> {
        self.save_as(id, path, pack, None)
    }
    /// The same, as a folder of readable text or as a single file. `None` leaves it as it is.
    pub fn save_as(&self, id: SongId, path: Option<&Path>, pack: bool, text: Option<bool>) -> Result<PathBuf> {
        let p = self.current(id)?;
        if pack {
            let mut q = (*p).clone();
            self.take_along(&mut q);
            if q.origins != p.origins { self.edit(id, &Author::User, "Note where the sounds come from", |p| { p.origins = q.origins; Ok(()) })? }
        }
        let path = self.workspace.save_as(id, path, pack, text)?;
        self.drop_copy(id);
        Ok(path)
    }

    pub fn close(&self, id: SongId, discard: bool) -> Result<()> {
        self.current(id)?;
        let open: Vec<SongId> = self.proposals(id).into_iter().filter(|p| !p.changes.is_empty() || discard).map(|p| p.id).collect();
        if !open.is_empty() && !discard { return kanade_core::fail("The song has a proposal that nobody has answered") }
        self.workspace.close(id, discard)?;
        // Taken out first: ending the sound takes a moment and must not hold up others.
        for d in open { let _ = self.end_draft(d); }
        self.forget_trial(id);
        self.together.forget(id);
        let old = lock(&self.live).remove(&id);
        drop(old);
        self.drop_copy(id);
        Ok(())
    }

    /// Plays the song into memory with plugins of its own, so live playback goes on undisturbed.
    pub fn render(&self, id: SongId, request: &Request, change: impl FnOnce(&mut Project)) -> Result<Rendered> {
        let mut project = (*self.current(id)?).clone();
        change(&mut project);
        let end = project.end();
        // For a short part it is not worth playing whole tracks.
        let short = request.range.is_some_and(|(a, b)| b - a < end * 0.5);
        let project = self.prepared(&project, request.rate, request.range, short, |x| jobs::tell(x * 0.5))?;
        let _core = self.cores.take();
        let request = &Request { end: request.end.or(Some(end)), ..request.clone() };
        self.play_out(&project, request, |x| jobs::tell(0.5 + x * 0.5))
    }
    /// The same for a song as it is given, without asking for a processor core.
    pub(crate) fn play_out(&self, project: &Project, request: &Request, mut progress: impl FnMut(f32) -> bool) -> Result<Rendered> {
        let plugins = Plugins::default();
        // Its tracks are shared between all cores that nobody else needs.
        let mut lent = self.cores.lend();
        let result = kanade_engine::render_on(project, Box::new(plugins.clone()), request, || 1 + lent.now(), |x| progress(x) && jobs::go_on());
        plugins.clear();
        result
    }

    /// Listens to the chosen sound input. With `from`, the song plays from there meanwhile and the recording joins it in time.
    pub fn record(&self, id: SongId, from: Option<f64>) -> Result<String> {
        // One plays along to the song itself. What was on trial can be switched on again afterwards.
        if from.is_some() { self.switch_all(id, false)? }
        let live = self.live(id)?;
        live.ready();
        live.record(self.settings.get().input, from)
    }

    /// Ends a recording, writes it to a file and, if the song was playing, places it there.
    pub fn record_end(&self, id: SongId, author: &Author) -> Result<Recorded> {
        let (song, live) = (self.song(id)?, self.live(id)?);
        let (mut sound, start) = live.record_end()?;
        let p = song.project();
        let rate = sound.rate as f64;
        let cut = |s: &mut Sample, n: usize| (s.left, s.right) = (s.left[n.min(s.len())..].into(), s.right[n.min(s.right.len())..].into());
        let mut at = None;
        if let Some((from, first)) = start {
            // What came before the song began to play is not part of it.
            let begin = p.clock().seconds(from);
            if first < begin { cut(&mut sound, ((begin - first) * rate) as usize) }
            at = Some(p.clock().beat(first.max(begin)));
        } else {
            // A sound on its own should answer at once when a key is pressed.
            let peak = sound.left.iter().chain(sound.right.iter()).fold(0f32, |a, b| a.max(b.abs()));
            let first = sound.left.iter().zip(sound.right.iter()).position(|(l, r)| l.abs().max(r.abs()) > peak * 0.05).unwrap_or(0);
            cut(&mut sound, first.saturating_sub((rate * 0.01) as usize));
        }
        if sound.is_empty() { return kanade_core::fail("The recording ended before the song began to play") }
        let safe: String = p.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
        let path = (1..).map(|n| self.recordings.join(format!("{} take {n}.wav", safe.trim()))).find(|f| !f.exists()).unwrap_or_default();
        let peak = sound.left.iter().chain(sound.right.iter()).fold(0f32, |a, b| a.max(b.abs()));
        kanade_export::write(&path, &[sound.left.to_vec(), sound.right.to_vec()], sound.rate, kanade_export::Format::Wav { bits: 32 }, false)?;
        let seconds = sound.seconds();
        let clip = match at {
            None => None,
            Some(start) => Some(song.lock().edit(author.clone(), "Record", |p| {
                const NAME: &str = "Recording";
                let length = p.clock().beat(p.clock().seconds(start) + seconds) - start;
                let free = p.tracks.iter().find(|t| t.name.starts_with(NAME) && t.source == Source::Recordings && !p.clips.iter().any(|c| c.track == t.id && c.start < start + length && c.end() > start)).map(|t| t.id);
                let many = p.tracks.iter().filter(|t| t.name.starts_with(NAME)).count();
                let track = free.unwrap_or_else(|| p.add_track(&if many == 0 { NAME.to_owned() } else { format!("{NAME} {}", many + 1) }, Source::Recordings));
                p.add_clip(track, start, length, kanade_core::Content::Audio { path: path.clone(), seconds, gain_db: 0.0, fade_in: 0.0, fade_out: 0.0, semitones: 0.0, reverse: false, effects: vec![] })
            })?),
        };
        Ok(Recorded { path, seconds, peak, start: at, clip })
    }

    /// Changes a song as one step that can be undone.
    pub fn edit<T>(&self, id: SongId, author: &Author, label: &str, change: impl FnOnce(&mut Project) -> Result<T>) -> Result<T> {
        self.workspace.song(id)?.lock().edit(author.clone(), label, change)
    }

    pub fn song(&self, id: SongId) -> Result<Arc<Song>> {
        self.workspace.song(id)
    }
}
