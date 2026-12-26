use std::sync::Arc;

use kanade_core::{EffectKind, Synth};

use crate::instruments::SamplerData;

/// The largest piece of sound handled at once.
pub const BLOCK: usize = 256;

#[derive(Debug, Clone, Copy)]
pub struct Context {
    pub rate: f32,
    pub playing: bool,
    pub bpm: f64,
    pub beat: f64,
    pub sample: i64,
    pub beats_per_bar: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// `bends` announces that its pitch will move.
    On { pitch: u8, velocity: f32, id: u32, bends: bool },
    Off { pitch: u8, id: u32 },
    Param { id: u32, value: f32 },
    /// Where the pitch of a sounding note is now, in semitones above the one it began with. Plugins get a share of the way
    /// their pitch wheel goes, from -1 to 1.
    /// `gain` is how loud it is beside its full strength, at most 1; plugins do not get it.
    Bend { id: u32, by: f32, gain: f32 },
    AllOff,
}

/// Settings sent to a running unit.
pub enum Spec {
    Synth(Synth),
    Sampler(Arc<SamplerData>),
    SoundFont { bank: u8, program: u8 },
    Effect(Arc<EffectKind>),
    /// The knobs of a patch.
    Patch(Arc<kanade_core::Instrument>),
    /// A patch that was built differently, to go on with. Afterwards, the one that was there.
    Rebuilt(Box<crate::patch::PatchUnit>),
}

/// An instrument or an effect. Everything here runs on the audio thread: no waiting, no allocation.
pub trait Unit: Send {
    /// Something happens `offset` samples into the next `process`.
    fn event(&mut self, _offset: usize, _event: Event) {}
    /// Instruments overwrite the buffers, effects change them. At most [`BLOCK`] samples.
    fn process(&mut self, left: &mut [f32], right: &mut [f32], context: &Context);
    fn configure(&mut self, _spec: &mut Spec) {}
    /// Samples by which the output is late.
    fn latency(&self) -> usize {
        0
    }
    /// How much the level is being lowered right now, in dB.
    fn reduction(&self) -> f32 {
        0.0
    }
    /// An effect that has got silence and given silence for so many samples has nothing left inside that could be heard.
    /// It then rests until sound comes in. `None` for one that might begin by itself.
    fn memory(&self) -> Option<usize> {
        None
    }
    /// So many samples go by while it rests. What drifts by itself drifts on, or it would sound different afterwards.
    fn rest(&mut self, _samples: usize) {}
}

/// What a unit does with sound, written so that it can be translated twice: for any processor, and for those with AVX2,
/// which work out eight numbers at once. `work` is always `#[inline(always)]`, or the second one would stay as slow as the first.
pub(crate) trait Work {
    fn work(&mut self, l: &mut [f32], r: &mut [f32], context: &Context);
}
/// Runs the version that suits this processor. Both give the same sound.
pub(crate) fn work<T: Work>(unit: &mut T, l: &mut [f32], r: &mut [f32], context: &Context) {
    #[cfg(target_arch = "x86_64")]
    {
        #[target_feature(enable = "avx2")]
        fn wide<T: Work>(unit: &mut T, l: &mut [f32], r: &mut [f32], context: &Context) {
            unit.work(l, r, context)
        }
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the processor was asked whether it can.
            return unsafe { wide(unit, l, r, context) };
        }
    }
    unit.work(l, r, context)
}

/// Events waiting for the next block, in time order.
pub struct Queue(Vec<(usize, Event)>);

impl Default for Queue {
    fn default() -> Self {
        Self(Vec::with_capacity(1024))
    }
}

impl Queue {
    /// A placeholder that holds nothing and costs nothing.
    pub fn empty() -> Self {
        Self(Vec::new())
    }
    pub fn push(&mut self, offset: usize, event: Event) {
        if self.0.len() < self.0.capacity() {
            let at = self.0.partition_point(|e| e.0 <= offset);
            self.0.insert(at, (offset, event));
        }
    }
    /// Calls `f` for each stretch of sound between events, and with each event at its time.
    pub fn run(&mut self, len: usize, mut f: impl FnMut(Result<Event, std::ops::Range<usize>>)) {
        let mut at = 0;
        for &(offset, event) in &self.0 {
            let offset = offset.min(len);
            if offset > at {
                f(Err(at..offset));
                at = offset;
            }
            f(Ok(event));
        }
        if at < len {
            f(Err(at..len));
        }
        self.0.clear();
    }
}
