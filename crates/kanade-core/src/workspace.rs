//! All songs that are open. Each has its own lock, so work on one never waits for another.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use crate::{Error, Project, Result, Session, fail, file};

pub type SongId = u32;

pub struct Song {
    pub id: SongId,
    /// For a proposal: the song it is about. It is listed nowhere.
    pub of: Option<SongId>,
    session: Mutex<Session>,
}

impl Song {
    /// The song and its history, for as long as the guard lives. Keep that short.
    pub fn lock(&self) -> MutexGuard<'_, Session> {
        // A panic elsewhere leaves the last complete version in place, so it is safe to go on.
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The song as it is now. Cheap, and free of any lock.
    pub fn project(&self) -> Arc<Project> {
        self.lock().project().clone()
    }
}

pub struct Workspace {
    songs: RwLock<(SongId, Vec<Arc<Song>>)>,
    /// Where packed samples are unpacked.
    cache: PathBuf,
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

impl Workspace {
    pub fn new(cache: PathBuf) -> Self {
        Self { songs: RwLock::new((1, vec![])), cache }
    }

    fn add(&self, project: Project, path: Option<PathBuf>, of: Option<SongId>) -> Arc<Song> {
        let mut songs = self.songs.write().unwrap_or_else(|e| e.into_inner());
        // Checked again under the lock: two agents may open the same file at once.
        if let Some(s) = path.as_ref().and_then(|p| songs.1.iter().find(|s| s.lock().path.as_ref().is_some_and(|q| same_file(p, q)))) {
            return s.clone();
        }
        let song = Arc::new(Song { id: songs.0, of, session: Mutex::new(Session::new(project, path)) });
        songs.0 += 1;
        songs.1.push(song.clone());
        song
    }

    pub fn create(&self, project: Project) -> Arc<Song> {
        self.add(project, None, None)
    }
    /// A copy of a song to work on apart from it.
    pub fn create_draft(&self, project: Project, of: SongId) -> Arc<Song> {
        self.add(project, None, Some(of))
    }

    /// Opens a file. A song that is already open is shared rather than opened twice.
    pub fn open(&self, path: &Path) -> Result<Arc<Song>> {
        // The text inside such a folder stands for the folder.
        let path = if path.file_name().is_some_and(|n| n == file::folder_song()) { path.parent().unwrap_or(path) } else { path };
        if let Some(s) = self.at(path) { return Ok(s) }
        Ok(self.add(self.read(path)?, Some(path.to_owned()), None))
    }

    /// The open song that is kept in this file.
    pub fn at(&self, path: &Path) -> Option<Arc<Song>> {
        self.songs().into_iter().find(|s| s.lock().path.as_ref().is_some_and(|q| same_file(path, q)))
    }

    /// What a file holds, without opening it as a song.
    pub fn read(&self, path: &Path) -> Result<Project> {
        // Every file unpacks into its own folder, even when two songs have the same name.
        let full = path.canonicalize().map_err(|e| Error(format!("Could not open {}: {e}", path.display())))?;
        let key = full.to_string_lossy().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        file::load(path, &self.cache.join(format!("{key:016x}")))
    }

    pub fn songs(&self) -> Vec<Arc<Song>> {
        self.songs.read().unwrap_or_else(|e| e.into_inner()).1.iter().filter(|s| s.of.is_none()).cloned().collect()
    }

    pub fn song(&self, id: SongId) -> Result<Arc<Song>> {
        if let Some(s) = self.songs.read().unwrap_or_else(|e| e.into_inner()).1.iter().find(|s| s.id == id) { return Ok(s.clone()) }
        let songs = self.songs();
        if songs.is_empty() { return fail("No song is open") }
        fail(format!("There is no open song {id}. Open: {}", songs.iter().map(|s| format!("{} ({})", s.id, s.project().name)).collect::<Vec<_>>().join(", ")))
    }

    /// Saves where it was saved before, or to `path`.
    pub fn save(&self, id: SongId, path: Option<&Path>, collect: bool) -> Result<PathBuf> {
        self.save_as(id, path, collect, None)
    }
    /// The same, as a folder of text or as a file. `None` leaves it as it is.
    pub fn save_as(&self, id: SongId, path: Option<&Path>, collect: bool, text: Option<bool>) -> Result<PathBuf> {
        let song = self.song(id)?;
        // Looked up before locking this song, so that two saves can never wait for each other.
        let others: Vec<(SongId, PathBuf)> = self.songs().iter().filter(|s| s.id != id).filter_map(|s| Some((s.id, s.lock().path.clone()?))).collect();
        let mut session = song.lock();
        let Some(path) = path.map(Path::to_owned).or_else(|| session.path.clone()) else { return fail("This song has never been saved, so it needs a file name") };
        if let Some((other, _)) = others.iter().find(|(_, q)| same_file(&path, q)) {
            return fail(format!("{} is open as song {other}. Choose another file name", path.display()));
        }
        file::save_as(session.project(), &path, collect, text.unwrap_or(path.is_dir()))?;
        session.path = Some(path.clone());
        session.mark_saved();
        Ok(path)
    }

    /// Closes a song. With unsaved changes this needs `discard`.
    pub fn close(&self, id: SongId, discard: bool) -> Result<()> {
        let song = self.song(id)?;
        if song.lock().is_dirty() && !discard {
            return fail(format!("\"{}\" has unsaved changes", song.project().name));
        }
        self.songs.write().unwrap_or_else(|e| e.into_inner()).1.retain(|s| s.id != id);
        Ok(())
    }
}
