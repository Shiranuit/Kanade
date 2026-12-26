//! Plugins in processes of their own.
//!
//! Sound goes through shared memory, one block at a time. Everything else (settings, windows,
//! parameters) is sent as lines of JSON through the process's standard input and output.

mod client;
pub mod fl;
#[cfg(windows)]
mod hosted;
pub mod protocol;
#[cfg(windows)]
pub mod server;
#[cfg(windows)]
mod shared;

pub use client::{Plugins, Remote, processes};
pub use protocol::ParamInfo;

mod sorts;
pub use sorts::{FL_STUDIO, Found, library};

/// Installed plugins by name, without loading any.
pub fn installed() -> Vec<(String, std::path::PathBuf)> {
    let mut out: Vec<_> = sorts::everywhere(&[])
        .into_iter()
        .map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p))
        .collect();
    out.sort_by_key(|x| x.0.to_lowercase());
    out
}
