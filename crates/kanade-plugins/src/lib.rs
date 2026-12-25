//! Plugins in processes of their own.
//!
//! Sound goes through shared memory, one block at a time. Everything else (settings, windows,
//! parameters) is sent as lines of JSON through the process's standard input and output.

mod client;
pub mod protocol;
#[cfg(windows)]
pub mod server;
#[cfg(windows)]
mod shared;

pub use client::{Plugins, Remote, processes};
pub use protocol::ParamInfo;

mod sorts;
pub use sorts::{Found, library};

/// Installed VST3 plugins by name, without loading any.
pub fn installed() -> Vec<(String, std::path::PathBuf)> {
    use kanade_vst3::scan;
    let mut out: Vec<_> = scan::standard_folders()
        .iter()
        .flat_map(|f| scan::find(f))
        .map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p))
        .collect();
    out.sort_by_key(|x| x.0.to_lowercase());
    out
}
