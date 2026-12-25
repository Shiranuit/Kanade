//! Everything Kanade can do with songs. The window and the agents both work through this.

pub mod live;
pub mod mapping;
pub mod serve;
pub mod tools;
mod text;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use kanade_core::{Author, Project, Result, Song, SongId, Workspace, file};
use kanade_engine::{Rendered, Request, render};
use kanade_plugins::Plugins;

pub use live::{Live, Status};

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Songs being written at the same time. More would take the whole computer.
const RENDERS: usize = 3;

pub struct Studio {
    pub workspace: Workspace,
    live: Mutex<HashMap<SongId, Arc<Live>>>,
    renders: (Mutex<usize>, Condvar),
    recovery: PathBuf,
    kept: Mutex<HashMap<SongId, u64>>,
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
        let studio = Arc::new(Self { workspace: Workspace::new(home.join("samples")), live: Mutex::default(), renders: Default::default(), recovery: home.join("recovery"), kept: Mutex::default() });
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
            if dirty && lock(&self.kept).get(&song.id) != Some(&revision) && std::fs::create_dir_all(&self.recovery).is_ok() && file::save(&project, &self.copy_of(song.id), false).is_ok() {
                lock(&self.kept).insert(song.id, revision);
            }
        }
    }

    fn copy_of(&self, id: SongId) -> PathBuf {
        self.recovery.join(format!("{}-{id}.kanade", std::process::id()))
    }

    fn drop_copy(&self, id: SongId) {
        if lock(&self.kept).remove(&id).is_some() {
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
        Ok(lock(&self.live).entry(id).or_insert_with(|| Live::start(song)).clone())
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
        self.current(id)?;
        let path = self.workspace.save(id, path, pack)?;
        self.drop_copy(id);
        Ok(path)
    }

    pub fn close(&self, id: SongId, discard: bool) -> Result<()> {
        self.current(id)?;
        self.workspace.close(id, discard)?;
        // Taken out first: ending the sound takes a moment and must not hold up others.
        let old = lock(&self.live).remove(&id);
        drop(old);
        self.drop_copy(id);
        Ok(())
    }

    /// Plays the song into memory with plugins of its own, so live playback goes on undisturbed.
    pub fn render(&self, id: SongId, request: &Request, change: impl FnOnce(&mut Project), progress: impl FnMut(f32) -> bool) -> Result<Rendered> {
        let mut project = (*self.current(id)?).clone();
        change(&mut project);
        let (count, freed) = &self.renders;
        let mut n = lock(count);
        while *n >= RENDERS {
            n = freed.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        drop(n);
        struct Done<'a>(&'a (Mutex<usize>, Condvar));
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                *lock(&self.0.0) -= 1;
                self.0.1.notify_one();
            }
        }
        let _done = Done(&self.renders);
        let plugins = Plugins::default();
        let result = render(&project, Box::new(plugins.clone()), request, progress);
        plugins.clear();
        result
    }

    /// Changes a song as one step that can be undone.
    pub fn edit<T>(&self, id: SongId, author: &Author, label: &str, change: impl FnOnce(&mut Project) -> Result<T>) -> Result<T> {
        self.workspace.song(id)?.lock().edit(author.clone(), label, change)
    }

    pub fn song(&self, id: SongId) -> Result<Arc<Song>> {
        self.workspace.song(id)
    }
}
