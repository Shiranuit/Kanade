//! Write extensions for Kanade: new sound maths, as a node for its sound editor, or a panel with abilities of its own (see
//! [`desk`]), or both with `extension!(Sound, Panel)`.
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

pub mod desk;
pub use desk::{Event, Panel};
pub use serde_json::{Value, json};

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
    pub rate: f32,
    pub voices: Vec<Option<T>>,
    pub inputs: [[f32; PIECE]; 8],
    pub outputs: [[f32; PIECE]; 2],
}

#[doc(hidden)]
#[macro_export]
macro_rules! says {
    ($about:expr) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn about() -> *const u8 {
            [$about.as_bytes(), &[0]].concat().leak().as_ptr()
        }
    };
}

/// Makes a type usable from Kanade as a node, and a second one as its panel.
#[macro_export]
macro_rules! extension {
    ($t:ty, $p:ty) => { $crate::extension!($t); $crate::on_desk!($p); };
    ($t:ty) => {
        $crate::says!(<$t as $crate::Extension>::ABOUT);
        static mut ROOM: $crate::Room<$t> = $crate::Room { rate: 48000.0, voices: Vec::new(), inputs: [[0.0; $crate::PIECE]; 8], outputs: [[0.0; $crate::PIECE]; 2] };
        /// There is only one thread, and Kanade calls one function at a time.
        #[allow(static_mut_refs)]
        fn sound_room() -> &'static mut $crate::Room<$t> { unsafe { &mut ROOM } }

        #[unsafe(no_mangle)]
        pub extern "C" fn inputs() -> *const f32 { sound_room().inputs.as_ptr().cast() }
        #[unsafe(no_mangle)]
        pub extern "C" fn outputs() -> *const f32 { sound_room().outputs.as_ptr().cast() }
        #[unsafe(no_mangle)]
        pub extern "C" fn setup(rate: f32, voices: i32) {
            let r = sound_room();
            r.rate = rate;
            r.voices = (0..voices).map(|_| None).collect();
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn start(voice: i32) {
            let r = sound_room();
            r.voices[voice as usize] = Some(<$t as $crate::Extension>::new(r.rate));
        }
        #[unsafe(no_mangle)]
        pub extern "C" fn run(voice: i32, samples: i32) {
            let r = sound_room();
            let n = samples as usize;
            let v = r.voices[voice as usize].get_or_insert_with(|| <$t as $crate::Extension>::new(r.rate));
            let [left, right] = &mut r.outputs;
            $crate::Extension::run(v, ::core::array::from_fn(|i| &r.inputs[i][..n]), &mut left[..n], &mut right[..n]);
        }
    };
}

/// Makes a type usable from Kanade as a panel, without a node.
#[macro_export]
macro_rules! panel {
    ($p:ty) => { $crate::says!(<$p as $crate::Panel>::ABOUT); $crate::on_desk!($p); };
}

#[doc(hidden)]
#[macro_export]
macro_rules! on_desk {
    ($p:ty) => {
        static mut DESK: (Vec<u8>, Option<$p>) = (Vec::new(), None);
        #[unsafe(no_mangle)]
        #[allow(static_mut_refs)]
        pub extern "C" fn room(bytes: i32) -> *mut u8 {
            let d = unsafe { &mut DESK };
            d.0 = vec![0; bytes as usize];
            d.0.as_mut_ptr()
        }
        #[unsafe(no_mangle)]
        #[allow(static_mut_refs)]
        pub extern "C" fn event(_bytes: i32) {
            let d = unsafe { &mut DESK };
            let e = $crate::Event::read(&d.0);
            let p = d.1.get_or_insert_with(<$p as $crate::Panel>::new);
            match e.what.clone() { $crate::desk::What::Press(id) => $crate::Panel::press(p, &id, &e), $crate::desk::What::Set(id) => $crate::Panel::set(p, &id, &e), $crate::desk::What::Open => $crate::Panel::open(p, &e) }
        }
    };
}
