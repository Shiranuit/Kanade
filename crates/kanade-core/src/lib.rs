//! What a Kanade song is, how it changes, and how it is stored. No sound, no windows.

pub mod bend;
pub mod compose;
pub mod file;
pub mod folder;
pub mod midi;
pub mod model;
pub mod notation;
pub mod origin;
pub mod extension;
pub mod formula;
pub mod graph;
pub mod patch;
pub mod perform;
mod old;
pub mod arrange;
pub mod change;
pub mod choice;
pub mod recipe;
pub mod session;
pub mod theory;
pub mod tune;
pub mod workspace;

pub use bend::{Bend, Curve, GAP, before};
pub use model::*;
pub use arrange::{Order, Passage, Role, Run, Scene, SceneLevel, Section};
pub use change::{Change, Part, Side, clash, differences, notes as note_changes, replaced};
pub use choice::{Alternative, Choice, Dice, vary};
pub use origin::{Origin, Terms};
pub use patch::{Formula, Knob, Patch};
pub use recipe::{Echo, Recipe, Stretch};
pub use session::{Author, Session};
pub use workspace::{Song, SongId, Workspace};

/// A failure in plain words, ready to show to a person.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn fail<T>(text: impl Into<String>) -> Result<T> {
    Err(Error(text.into()))
}
