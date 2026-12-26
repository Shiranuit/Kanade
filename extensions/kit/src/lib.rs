//! Write new sound maths for Kanade, as a box for its sound editor.
//!
//! Say what it is with [`About`], work out sound in [`Extension::run`], and close with [`extension!`]:
//!
//! ```ignore
//! use kanade_extension::*;
//!
//! struct Louder;
//! impl Extension for Louder {
//!     const ABOUT: &str = r#"{ "name": "louder", "about": "Makes a sound louder",
//!         "inputs": [{ "name": "input", "low": -1, "high": 1 }, { "name": "by", "value": 2, "low": 0, "high": 10 }] }"#;
//!     fn new(_rate: f32) -> Self { Self }
//!     fn run(&mut self, input: [&[f32]; 8], left: &mut [f32], _right: &mut [f32]) {
//!         for (i, y) in left.iter_mut().enumerate() { *y = input[0][i] * input[1][i] }
//!     }
//! }
//! extension!(Louder);
//! ```

/// Samples in one piece, at most.
pub const PIECE: usize = 32;

pub trait Extension: Sized {
    /// Its description as JSON: `name` (small letters, digits and _), `about`, `author`, `licence`, `stereo`, and up to
    /// 8 `inputs` with `name`, `about`, `value`, `low` and `high`. Inputs called `hz`, `velocity`, `gate` and `input`
    /// are connected by themselves.
    const ABOUT: &str;
    /// Something for one note. Each has its own.
    fn new(rate: f32) -> Self;
    /// The next 1 to 32 samples. `input` has a row for each input, in their order. `right` counts only for `stereo`.
    fn run(&mut self, input: [&[f32]; 8], left: &mut [f32], right: &mut [f32]);
}

#[doc(hidden)]
pub struct Room<T> {
    pub about: Vec<u8>,
    pub rate: f32,
    pub voices: Vec<Option<T>>,
    pub inputs: [[f32; PIECE]; 8],
    pub outputs: [[f32; PIECE]; 2],
}

/// Makes a type usable from Kanade.
#[macro_export]
macro_rules! extension {
    ($t:ty) => {
        static mut ROOM: $crate::Room<$t> = $crate::Room { about: Vec::new(), rate: 48000.0, voices: Vec::new(), inputs: [[0.0; $crate::PIECE]; 8], outputs: [[0.0; $crate::PIECE]; 2] };
        /// There is only one thread, and Kanade calls one function at a time.
        #[allow(static_mut_refs)]
        fn room() -> &'static mut $crate::Room<$t> { unsafe { &mut ROOM } }

        #[unsafe(no_mangle)]
        pub extern "C" fn about() -> *const u8 {
            let r = room();
            r.about = [<$t as $crate::Extension>::ABOUT.as_bytes(), &[0]].concat();
            r.about.as_ptr()
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn inputs() -> *const f32 { room().inputs.as_ptr().cast() }
        #[unsafe(no_mangle)]
        pub extern "C" fn outputs() -> *const f32 { room().outputs.as_ptr().cast() }
        #[unsafe(no_mangle)]
        pub extern "C" fn setup(rate: f32, voices: i32) {
            let r = room();
            r.rate = rate;
            r.voices = (0..voices).map(|_| None).collect();
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn start(voice: i32) {
            let r = room();
            r.voices[voice as usize] = Some(<$t as $crate::Extension>::new(r.rate));
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn run(voice: i32, samples: i32) {
            let r = room();
            let n = samples as usize;
            let v = r.voices[voice as usize].get_or_insert_with(|| <$t as $crate::Extension>::new(r.rate));
            let [left, right] = &mut r.outputs;
            $crate::Extension::run(v, ::core::array::from_fn(|i| &r.inputs[i][..n]), &mut left[..n], &mut right[..n]);
        }
    };
}
