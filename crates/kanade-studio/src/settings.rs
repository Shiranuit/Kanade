//! What the user has chosen for the program as a whole. The window and the agents share it.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use serde::{Deserialize, Serialize};

use crate::lock;

/// Samples per second to choose from while listening. 0 is the sound card's own rate.
pub const RATES: [u32; 5] = [44100, 48000, 88200, 96000, 0];

pub const THEMES: [&str; 3] = ["Dark studio", "Night sea", "Plum blossom"];

/// When the sound of unchanged tracks is kept, to be played from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum When {
    /// Only that of frozen tracks.
    Never,
    /// Once a song needs much of the computer.
    Large,
    Always,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub theme: usize,
    /// Folders with sounds.
    pub folders: Vec<PathBuf>,
    /// Further places to look for plugins.
    pub plugin_folders: Vec<PathBuf>,
    /// Offer the instruments that run inside FL Studio, and show the recordings that come with it.
    pub fl_instruments: bool,
    pub fl_samples: bool,
    pub follow: bool,
    pub recent: Vec<PathBuf>,
    /// The collection that was open last.
    pub collection: Option<PathBuf>,
    /// Sound devices by name; the system's choice when `None`.
    pub output: Option<String>,
    pub input: Option<String>,
    /// Samples per block of sound.
    pub block: Option<u32>,
    /// Samples calculated per second while listening. The sound card's own rate when 0.
    pub rate: u32,
    /// Processor cores for exports and other heavy work. Chosen by Kanade when `None`.
    pub cores: Option<usize>,
    /// Processor cores that play tracks live. Chosen by Kanade when `None`.
    pub live_cores: Option<usize>,
    /// Memory in GB above which heavy work waits for its turn. Chosen by Kanade when `None`.
    pub memory: Option<u32>,
    /// Which tracks have their sound kept without being frozen.
    pub cache: When,
    /// Also those with plugins. Each is opened a second time in the background for it.
    pub cache_plugins: bool,
    /// Where kept sounds are. In Kanade's own folder when `None`.
    pub cache_folder: Option<PathBuf>,
    /// Space on disk in GB for kept sounds.
    pub kept: Option<u32>,
    /// Assistants may not install models and extensions, nor allow extensions more. Only the user changes this.
    pub no_installs: bool,
    /// The user was asked once whether free recordings may be fetched.
    pub offered: bool,
    /// How the parts of the window are arranged.
    pub layout: Option<serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { theme: 0, folders: vec![], plugin_folders: vec![], fl_instruments: true, fl_samples: true, follow: true, recent: vec![], collection: None, output: None, input: None, block: None, rate: 48000, cores: None, live_cores: None, memory: None, cache: When::Large, cache_plugins: false, cache_folder: None, kept: None, no_installs: false, offered: false, layout: None }
    }
}

impl Settings {
    /// GB of memory beyond which heavy work no longer runs side by side.
    pub fn memory_gb(&self) -> u32 {
        self.memory.unwrap_or((crate::cores::memory() / 2.0) as u32).max(1)
    }
    pub fn kept_gb(&self) -> u32 {
        self.kept.unwrap_or(10)
    }
    pub fn cores(&self) -> usize {
        let all = crate::cores::all();
        self.cores.unwrap_or((all / 2).min(4)).clamp(1, all)
    }
    pub fn live_cores(&self) -> usize {
        let all = crate::cores::all();
        self.live_cores.unwrap_or((all / 2).min(6)).clamp(1, all)
    }
}

/// The settings and the file they live in.
pub struct Shelf {
    now: Mutex<Settings>,
    changes: AtomicU64,
    file: PathBuf,
}

impl Shelf {
    pub(crate) fn open(file: PathBuf) -> Self {
        let now = std::fs::read(&file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        Self { now: Mutex::new(now), changes: AtomicU64::new(1), file }
    }
    pub fn get(&self) -> Settings {
        lock(&self.now).clone()
    }
    /// Grows with every change.
    pub fn changes(&self) -> u64 {
        self.changes.load(Relaxed)
    }
    pub fn change(&self, f: impl FnOnce(&mut Settings)) {
        let mut now = lock(&self.now);
        let old = now.clone();
        f(&mut now);
        if *now != old {
            if let Some(d) = self.file.parent() { let _ = std::fs::create_dir_all(d); }
            let _ = std::fs::write(&self.file, serde_json::to_vec_pretty(&*now).unwrap_or_default());
            self.changes.fetch_add(1, Relaxed);
        }
    }
    pub(crate) fn sound(&self) -> kanade_engine::Wanted {
        let s = lock(&self.now);
        kanade_engine::Wanted { output: s.output.clone(), block: s.block, rate: (s.rate > 0).then_some(s.rate), cores: s.live_cores() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listening_is_at_48000_unless_chosen() {
        let file = std::env::temp_dir().join(format!("kanade-rate-{}.json", std::process::id()));
        // Settings from before there was a choice.
        std::fs::write(&file, r#"{ "theme": 1, "block": 1024 }"#).unwrap();
        let s = Shelf::open(file.clone());
        assert_eq!((s.get().theme, s.sound().rate), (1, Some(48000)));
        s.change(|x| x.rate = 96000);
        assert_eq!(Shelf::open(file.clone()).sound().rate, Some(96000));
        s.change(|x| x.rate = 0);
        assert_eq!(Shelf::open(file.clone()).sound().rate, None);
        let _ = std::fs::remove_file(file);
    }
}
