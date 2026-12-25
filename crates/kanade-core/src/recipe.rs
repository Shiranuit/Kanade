//! What an export writes, and how: remembered with the song so that it can be done again.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Which part of the song.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Stretch {
    #[default]
    Whole,
    /// Whatever is looped in the song at the time.
    Loop,
    Beats { from: f64, to: f64 },
}

/// What becomes of the sound that rings on after the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Echo {
    /// The file is longer by it.
    #[default]
    Keep,
    /// It rings over the beginning, so that the file repeats without a seam.
    OverStart,
    /// The file ends exactly on the beat, and the echo is written beside it.
    OwnFile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub name: String,
    /// How the file name ends, which is also its format: wav, flac, ogg, mp3 or m4a.
    pub ending: String,
    pub rate: u32,
    pub bits: u8,
    /// For formats that lose something, 0 to 1.
    pub quality: f32,
    /// Level of the whole song in LUFS. Separate files change by as much as the song does, so they still fit together.
    pub loudness: Option<f64>,
    pub part: Stretch,
    /// Only the layers of this scene, by its name.
    pub scene: Option<String>,
    /// A run of scenes in place of the song, by its name.
    pub run: Option<String>,
    /// The sections in this order, by its name.
    pub order: Option<String>,
    /// Every section on its own, instead of one part.
    pub sections: bool,
    /// Every alternative of this place on its own, by its name.
    pub each: Option<String>,
    /// The script that gives the description another form.
    pub shape: Option<String>,
    pub echo: Echo,
    /// The finished song.
    pub mix: bool,
    /// Every layer as a file of its own, with its share of the common echo.
    pub layers: bool,
    /// Every track as a file of its own.
    pub tracks: bool,
    /// Send layers through the effects of the master too. Without it, the layers add up to the song before those.
    pub master: bool,
    /// Write a description beside the sound, for programs to read.
    pub describe: bool,
    /// Free words for the description.
    pub tags: Vec<String>,
    /// Where it was written last, without the ending.
    pub place: Option<PathBuf>,
}

impl Default for Recipe {
    fn default() -> Self {
        Self { name: String::new(), ending: "wav".into(), rate: 48000, bits: 24, quality: 0.7, loudness: None, part: Stretch::Whole, scene: None, run: None, order: None, sections: false, each: None, shape: None, echo: Echo::Keep, mix: true, layers: false, tracks: false, master: false, describe: false, tags: vec![], place: None }
    }
}
