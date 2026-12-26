//! Turns a Kanade song into sound. Playing live and writing a file use the same path, so they match.

pub mod devices;
pub mod dsp;
pub mod effects;
pub mod instruments;
pub mod mixer;
mod bodies;
mod crew;
pub mod reel;
pub mod desk;
pub mod extension;
pub mod packs;
pub mod patch;
pub mod scope;
mod tables;
pub mod plan;
pub mod player;
mod stage;
pub mod render;
pub mod sample;
pub mod unit;

pub use devices::{Recorder, Wanted};
pub use mixer::{Mixer, Shared};
pub use plan::{Builder, Host, NoPlugins, Stand, Stands};
pub use stage::{Change, Cue, Stage};
pub use player::Player;
pub use reel::Reel;
pub use render::{Rendered, Request, again, render, render_on};
pub use sample::{Library, Sample};
pub use unit::{BLOCK, Context, Event, Unit};

/// Decibels to a factor. -96 dB and below is silence.
pub fn gain(db: f32) -> f32 {
    if db <= -96.0 { 0.0 } else { 10f32.powf(db / 20.0) }
}

pub fn db(gain: f32) -> f32 {
    20.0 * gain.abs().max(1e-6).log10()
}

/// For a thread that makes live sound: Windows lets it go before others, as it does with the one of the sound card.
pub fn be_urgent() {
    crew::priority(true)
}

/// Lets the processor treat vanishing numbers as zero; they are inaudible and very slow otherwise.
pub fn fast_floats() {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let mut mode = 0u32;
        std::arch::asm!("stmxcsr [{0}]", in(reg) &mut mode);
        mode |= 0x8040;
        std::arch::asm!("ldmxcsr [{0}]", in(reg) &mode);
    }
}
