//! Loads VST3 plugins, plays them, and shows their windows.
//!
//! A [`Plugin`] belongs to the main thread, which must pump window messages. Its [`Processor`]
//! is handed to the audio thread.
#![allow(non_upper_case_globals)]

pub mod com;
#[cfg(windows)]
pub mod editor;
mod plugin;
pub mod scan;

pub use plugin::{ClassInfo, Module, Param, Plugin, PluginState, Processor, Transport};
pub use vst3;

/// A failure in plain words.
#[derive(Debug, Clone)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn fail<T>(text: impl Into<String>) -> Result<T> {
    Err(Error(text.into()))
}
