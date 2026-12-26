//! Loads VST2 plugins, the older kind that is a single .dll, and plays them.
//!
//! As with VST3, a [`Plugin`] belongs to the main thread and its [`Processor`] to the audio thread.

pub mod abi;
mod plugin;
pub mod rated;
pub mod scan;

pub use kanade_vst3::{Error, Param, PluginState, Result, Transport};
pub use plugin::{Info, Module, Plugin, Processor, View, WHEEL};
pub use rated::Rated;

pub(crate) fn fail<T>(text: impl Into<String>) -> Result<T> {
    Err(Error(text.into()))
}
