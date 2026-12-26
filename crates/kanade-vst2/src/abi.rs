//! How a VST2 plugin and its host lie in memory and call each other.
//!
//! Written from what is publicly known about the interface. Nothing here comes from Steinberg's kit,
//! which is no longer handed out.

use std::ffi::c_void;

/// `VstP`, at the start of every plugin.
pub const MAGIC: i32 = 0x5673_7450;

pub type Dispatch = unsafe extern "C" fn(*mut Effect, i32, i32, isize, *mut c_void, f32) -> isize;
pub type HostCallback = Dispatch;
pub type Entry = unsafe extern "C" fn(HostCallback) -> *mut Effect;
pub type Process = unsafe extern "C" fn(*mut Effect, *const *mut f32, *const *mut f32, i32);

#[repr(C)]
pub struct Effect {
    pub magic: i32,
    pub dispatcher: Option<Dispatch>,
    /// Adds to the output instead of replacing it. Only very old plugins have nothing else.
    pub process_adding: Option<Process>,
    pub set_parameter: Option<unsafe extern "C" fn(*mut Effect, i32, f32)>,
    pub get_parameter: Option<unsafe extern "C" fn(*mut Effect, i32) -> f32>,
    pub programs: i32,
    pub params: i32,
    pub inputs: i32,
    pub outputs: i32,
    pub flags: i32,
    /// Two places for the host's own use.
    pub host_1: isize,
    pub host_2: isize,
    /// Samples of delay.
    pub delay: i32,
    pub real_qualities: i32,
    pub off_qualities: i32,
    pub io_ratio: f32,
    pub object: *mut c_void,
    pub user: *mut c_void,
    pub id: i32,
    pub version: i32,
    pub process: Option<Process>,
    pub process_double: *mut c_void,
    pub future: [u8; 56],
}

pub mod flag {
    pub const EDITOR: i32 = 1;
    pub const REPLACING: i32 = 1 << 4;
    pub const CHUNKS: i32 = 1 << 5;
    pub const SYNTH: i32 = 1 << 8;
}

/// What the host asks of a plugin.
pub mod ask {
    pub const OPEN: i32 = 0;
    pub const CLOSE: i32 = 1;
    pub const SET_PROGRAM: i32 = 2;
    pub const GET_PROGRAM: i32 = 3;
    pub const PARAM_LABEL: i32 = 6;
    pub const PARAM_DISPLAY: i32 = 7;
    pub const PARAM_NAME: i32 = 8;
    pub const SAMPLE_RATE: i32 = 10;
    pub const BLOCK_SIZE: i32 = 11;
    pub const MAINS: i32 = 12;
    pub const EDIT_RECT: i32 = 13;
    pub const EDIT_OPEN: i32 = 14;
    pub const EDIT_CLOSE: i32 = 15;
    pub const EDIT_IDLE: i32 = 19;
    pub const GET_CHUNK: i32 = 23;
    pub const SET_CHUNK: i32 = 24;
    pub const EVENTS: i32 = 25;
    pub const CAN_AUTOMATE: i32 = 26;
    pub const CATEGORY: i32 = 35;
    pub const EFFECT_NAME: i32 = 45;
    pub const VENDOR: i32 = 47;
    pub const PRODUCT: i32 = 48;
    pub const VENDOR_VERSION: i32 = 49;
    pub const NEXT_IN_SHELL: i32 = 70;
    pub const START: i32 = 71;
    pub const STOP: i32 = 72;
}

/// `CATEGORY` of a file that holds several plugins.
pub const SHELL: isize = 10;
/// `CATEGORY` of an instrument.
pub const SYNTH: isize = 2;

/// What a plugin tells or asks its host.
pub mod tell {
    pub const AUTOMATE: i32 = 0;
    pub const VERSION: i32 = 1;
    pub const CURRENT_ID: i32 = 2;
    pub const IDLE: i32 = 3;
    pub const TIME: i32 = 7;
    pub const IO_CHANGED: i32 = 13;
    pub const SIZE_WINDOW: i32 = 15;
    pub const SAMPLE_RATE: i32 = 16;
    pub const BLOCK_SIZE: i32 = 17;
    pub const PROCESS_LEVEL: i32 = 23;
    pub const VENDOR: i32 = 32;
    pub const PRODUCT: i32 = 33;
    pub const VENDOR_VERSION: i32 = 34;
    pub const CAN_DO: i32 = 37;
    pub const LANGUAGE: i32 = 38;
    pub const DISPLAY_CHANGED: i32 = 42;
    pub const BEGIN_EDIT: i32 = 43;
    pub const END_EDIT: i32 = 44;
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Time {
    pub sample: f64,
    pub sample_rate: f64,
    pub nanoseconds: f64,
    pub beat: f64,
    pub tempo: f64,
    pub bar_start: f64,
    pub cycle_start: f64,
    pub cycle_end: f64,
    pub beats_per_bar: i32,
    pub beat_unit: i32,
    pub smpte_offset: i32,
    pub smpte_rate: i32,
    pub samples_to_clock: i32,
    pub flags: i32,
}

pub mod time {
    pub const CHANGED: i32 = 1;
    pub const PLAYING: i32 = 1 << 1;
    pub const BEAT: i32 = 1 << 9;
    pub const TEMPO: i32 = 1 << 10;
    pub const BARS: i32 = 1 << 11;
    pub const SIGNATURE: i32 = 1 << 13;
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Midi {
    /// 1.
    pub kind: i32,
    pub size: i32,
    /// Samples from the start of the block.
    pub offset: i32,
    pub flags: i32,
    pub note_length: i32,
    pub note_offset: i32,
    pub data: [u8; 4],
    pub detune: i8,
    pub off_velocity: u8,
    pub reserved: [u8; 2],
}

pub const EVENTS: usize = 1024;

/// The plugin reads as many places as `count` says.
#[repr(C)]
pub struct Events {
    pub count: i32,
    pub reserved: isize,
    pub list: [*mut Midi; EVENTS],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Rect {
    pub top: i16,
    pub left: i16,
    pub bottom: i16,
    pub right: i16,
}

const _: () = {
    assert!(size_of::<Midi>() == 32);
    assert!(size_of::<Time>() == 88);
    #[cfg(target_pointer_width = "64")]
    assert!(size_of::<Effect>() == 192);
};
