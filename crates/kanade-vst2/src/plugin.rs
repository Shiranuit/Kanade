use std::cell::{Cell, UnsafeCell};
use std::ffi::{CStr, c_void};
use std::path::Path;
use std::sync::atomic::{AtomicI32, AtomicIsize, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use kanade_vst3::com::Feedback;

use crate::abi::*;
use crate::{Error, Param, PluginState, Result, Transport, fail, scan};

/// Stands for the pitch wheel in [`Processor::set_param`]: from 0 to 1, with 0.5 in the middle.
pub const WHEEL: u32 = u32::MAX;

/// A loaded plugin file. It stays in memory until every plugin made from it is gone.
pub struct Module {
    entry: Entry,
    _library: Option<libloading::Library>,
}

impl Module {
    pub fn load(path: &Path) -> Result<Arc<Self>> {
        match scan::look(path) {
            scan::Kind::Works => {}
            scan::Kind::Old32 => return fail(format!("{} is a plugin for 32-bit programs, and Kanade is a 64-bit one. Look for its 64-bit version", path.display())),
            scan::Kind::No if !path.exists() => return fail(format!("{} is missing", path.display())),
            scan::Kind::No => return fail(format!("{} is not a VST2 plugin", path.display())),
        }
        unsafe {
            // Libraries it needs are looked for beside it.
            #[cfg(windows)]
            let library: libloading::Library = libloading::os::windows::Library::load_with_flags(path, libloading::os::windows::LOAD_WITH_ALTERED_SEARCH_PATH)
                .map_err(|e| Error(format!("Could not open {}: {e}", path.display())))?
                .into();
            #[cfg(not(windows))]
            let library = libloading::Library::new(path).map_err(|e| Error(format!("Could not open {}: {e}", path.display())))?;
            let entry = scan::ENTRIES.iter().find_map(|n| library.get::<Entry>(n.as_bytes()).ok().map(|f| *f));
            let Some(entry) = entry else { return fail(format!("{} is not a VST2 plugin", path.display())) };
            Ok(Arc::new(Self { entry, _library: Some(library) }))
        }
    }
}

#[derive(Debug, Clone)]
pub struct Info {
    /// Every VST2 plugin has a number of its own.
    pub id: i32,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub instrument: bool,
}

/// What the plugin may ask for at any time, from any thread.
struct Host {
    /// Written by the audio thread before each block, and read by the plugin while it plays.
    time: UnsafeCell<Time>,
    rate: AtomicU64,
    block: AtomicI32,
    offline: AtomicI32,
    /// Which plugin of a file with several is wanted.
    wanted: AtomicI32,
    feedback: Mutex<Feedback>,
    /// The window its interface is in, or 0.
    window: AtomicIsize,
    resize: Mutex<Option<(i32, i32)>>,
}
unsafe impl Sync for Host {}

thread_local! {
    /// The host of a plugin that is being made and cannot be asked yet.
    static MAKING: Cell<*const Host> = const { Cell::new(std::ptr::null()) };
    /// This thread makes sound now.
    static PLAYING: Cell<bool> = const { Cell::new(false) };
    /// We are moving one of its knobs, so what it says about that is no news.
    static TURNING: Cell<bool> = const { Cell::new(false) };
}

fn put(to: *mut c_void, text: &CStr) -> isize {
    if to.is_null() { return 0 }
    let b = text.to_bytes_with_nul();
    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), to.cast(), b.len()) };
    1
}

unsafe extern "C" fn callback(effect: *mut Effect, what: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
    // The version must be answered even to a plugin nobody knows yet.
    if what == tell::VERSION { return 2400 }
    let own = if effect.is_null() { std::ptr::null() } else { unsafe { (*effect).host_2 as *const Host } };
    let own = if own.is_null() { MAKING.get() } else { own };
    let Some(host) = (unsafe { own.as_ref() }) else { return 0 };
    let news = |f: &dyn Fn(&mut Feedback)| f(&mut host.feedback.lock().unwrap_or_else(|e| e.into_inner()));
    match what {
        tell::AUTOMATE => {
            if !TURNING.get() && !PLAYING.get() { news(&|f| f.edits.push((index as u32, opt as f64))) }
            0
        }
        tell::CURRENT_ID => host.wanted.load(Relaxed) as isize,
        tell::TIME => host.time.get() as isize,
        tell::IO_CHANGED => {
            // The same sign as VST3 gives when the delay or the channels are different now.
            news(&|f| f.restart_flags |= 8);
            1
        }
        tell::SIZE_WINDOW => {
            if host.window.load(Relaxed) == 0 { return 0 }
            *host.resize.lock().unwrap_or_else(|e| e.into_inner()) = Some((index, value as i32));
            1
        }
        tell::SAMPLE_RATE => f64::from_bits(host.rate.load(Relaxed)) as isize,
        tell::BLOCK_SIZE => host.block.load(Relaxed) as isize,
        tell::PROCESS_LEVEL => if host.offline.load(Relaxed) != 0 { 4 } else if PLAYING.get() { 2 } else { 1 },
        tell::VENDOR | tell::PRODUCT => put(ptr, c"Kanade"),
        tell::VENDOR_VERSION => 100,
        tell::CAN_DO => {
            if ptr.is_null() { return 0 }
            let word = unsafe { CStr::from_ptr(ptr.cast()) }.to_bytes();
            [&b"sendVstEvents"[..], b"sendVstMidiEvent", b"sendVstTimeInfo", b"sizeWindow", b"startStopProcess", b"supplyIdle", b"shellCategory"].contains(&word) as isize
        }
        tell::LANGUAGE => 1,
        tell::DISPLAY_CHANGED => {
            if !TURNING.get() { news(&|f| f.dirty = true) }
            1
        }
        tell::BEGIN_EDIT | tell::END_EDIT | tell::IDLE => 1,
        _ => 0,
    }
}

/// The plugin itself, as both halves hold it.
struct Raw {
    effect: *mut Effect,
    // The plugin points at it, and its code lies in the module.
    host: Box<Host>,
    _module: Arc<Module>,
}
// VST2 plugins expect sound on one thread, and everything else on another.
unsafe impl Send for Raw {}
unsafe impl Sync for Raw {}

impl Raw {
    fn ask(&self, what: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
        unsafe { (*self.effect).dispatcher.map_or(0, |d| d(self.effect, what, index, value, ptr, opt)) }
    }
    fn simple(&self, what: i32) -> isize {
        self.ask(what, 0, 0, std::ptr::null_mut(), 0.0)
    }
    /// Officially 8 to 64 letters. Many plugins write more.
    fn text(&self, what: i32, index: i32) -> String {
        let mut b = [0u8; 1024];
        self.ask(what, index, 0, b.as_mut_ptr().cast(), 0.0);
        words(&b)
    }
    fn flags(&self) -> i32 {
        unsafe { (*self.effect).flags }
    }
    fn count(&self) -> i32 {
        unsafe { (*self.effect).params.max(0) }
    }
    fn value(&self, i: i32) -> f32 {
        unsafe { (*self.effect).get_parameter.map_or(0.0, |f| f(self.effect, i)) }
    }
    fn turn(&self, i: i32, value: f32) {
        if !(0..self.count()).contains(&i) || !value.is_finite() { return }
        let before = TURNING.replace(true);
        unsafe { if let Some(f) = (*self.effect).set_parameter { f(self.effect, i, value.clamp(0.0, 1.0)) } }
        TURNING.set(before);
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        self.simple(ask::CLOSE);
    }
}

fn words(b: &[u8]) -> String {
    let b = b.split(|c| *c == 0).next().unwrap_or_default();
    // Older ones write in the letters of Windows.
    std::str::from_utf8(b).map_or_else(|_| b.iter().map(|c| *c as char).collect::<String>(), str::to_owned).trim().to_owned()
}

pub struct Plugin {
    raw: Arc<Raw>,
    pub info: Info,
    active: bool,
}

const BANK: &[u8; 4] = b"K2b1";
const KNOBS: &[u8; 4] = b"K2k1";

impl Plugin {
    /// `id` chooses one of several in a file. 0 takes the first.
    pub fn new(module: &Arc<Module>, id: i32) -> Result<Self> {
        let raw = Self::make(module, id)?;
        // A file with several plugins first gives a list of them.
        if raw.simple(ask::CATEGORY) == SHELL && id == 0 {
            let mut b = [0u8; 1024];
            let first = raw.ask(ask::NEXT_IN_SHELL, 0, 0, b.as_mut_ptr().cast(), 0.0) as i32;
            if first != 0 {
                drop(raw);
                return Self::new(module, first);
            }
        }
        let own = unsafe { (*raw.effect).id };
        if id != 0 && own != id { return fail("This file does not contain that plugin") }
        let file = |s: String| if s.is_empty() { "Plugin".into() } else { s };
        let name = Some(raw.text(ask::EFFECT_NAME, 0)).filter(|n| !n.is_empty()).unwrap_or_else(|| file(raw.text(ask::PRODUCT, 0)));
        let info = Info {
            id: own,
            name,
            vendor: raw.text(ask::VENDOR, 0),
            version: match raw.simple(ask::VENDOR_VERSION) { 0 => unsafe { (*raw.effect).version }.to_string(), v => v.to_string() },
            instrument: raw.flags() & flag::SYNTH != 0 || raw.simple(ask::CATEGORY) == SYNTH,
        };
        Ok(Self { raw: Arc::new(raw), info, active: false })
    }

    fn make(module: &Arc<Module>, id: i32) -> Result<Raw> {
        let host = Box::new(Host {
            time: UnsafeCell::new(Time { sample_rate: 48000.0, tempo: 120.0, beats_per_bar: 4, beat_unit: 4, flags: time::BEAT | time::TEMPO | time::BARS | time::SIGNATURE, ..Default::default() }),
            rate: AtomicU64::new(48000f64.to_bits()),
            block: AtomicI32::new(512),
            offline: AtomicI32::new(0),
            wanted: AtomicI32::new(id),
            feedback: Mutex::default(),
            window: AtomicIsize::new(0),
            resize: Mutex::default(),
        });
        let before = MAKING.replace(&*host);
        let effect = unsafe { (module.entry)(callback) };
        MAKING.set(before);
        if effect.is_null() || unsafe { (*effect).magic } != MAGIC { return fail("The plugin did not start") }
        unsafe { (*effect).host_2 = &raw const *host as isize };
        let raw = Raw { effect, host, _module: module.clone() };
        raw.simple(ask::OPEN);
        Ok(raw)
    }

    /// Prepares the plugin and returns the part that runs on the audio thread.
    pub fn activate(&mut self, sample_rate: f64, max_block: usize, offline: bool) -> Result<Processor> {
        self.deactivate();
        let raw = &self.raw;
        raw.host.rate.store(sample_rate.to_bits(), Relaxed);
        raw.host.block.store(max_block as i32, Relaxed);
        raw.host.offline.store(offline as i32, Relaxed);
        raw.ask(ask::SAMPLE_RATE, 0, 0, std::ptr::null_mut(), sample_rate as f32);
        raw.ask(ask::BLOCK_SIZE, 0, max_block as isize, std::ptr::null_mut(), 0.0);
        raw.ask(ask::MAINS, 0, 1, std::ptr::null_mut(), 0.0);
        raw.simple(ask::START);
        self.active = true;
        Processor::new(raw.clone(), max_block)
    }

    pub fn deactivate(&mut self) {
        if std::mem::take(&mut self.active) {
            self.raw.simple(ask::STOP);
            self.raw.simple(ask::MAINS);
        }
    }

    pub fn latency(&self) -> u32 {
        unsafe { (*self.raw.effect).delay.max(0) as u32 }
    }

    pub fn params(&self) -> Vec<Param> {
        (0..self.raw.count())
            .map(|i| Param {
                id: i as u32,
                name: Some(self.raw.text(ask::PARAM_NAME, i)).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Knob {}", i + 1)),
                units: self.raw.text(ask::PARAM_LABEL, i),
                default: 0.0,
                steps: 0,
                automatable: self.raw.ask(ask::CAN_AUTOMATE, i, 0, std::ptr::null_mut(), 0.0) != 0,
                read_only: false,
            })
            .collect()
    }

    /// Value between 0 and 1, and the text the plugin shows for it.
    pub fn param(&self, id: u32) -> Option<(f64, String)> {
        let i = i32::try_from(id).ok().filter(|i| *i < self.raw.count())?;
        Some((self.raw.value(i) as f64, self.raw.text(ask::PARAM_DISPLAY, i)))
    }

    pub fn set_param(&self, id: u32, value: f64) {
        if let Ok(i) = i32::try_from(id) { self.raw.turn(i, value as f32) }
    }

    /// The pitch wheel, as [`Processor::set_param`] knows it.
    pub fn midi_controller(&self, controller: i16) -> Option<u32> {
        (controller == 129).then_some(WHEEL)
    }

    /// What it told us since the last look.
    pub fn feedback(&self) -> Feedback {
        std::mem::take(&mut self.raw.host.feedback.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn state(&self) -> PluginState {
        let program = (self.raw.simple(ask::GET_PROGRAM) as i32).to_le_bytes();
        let mut out = vec![];
        if self.raw.flags() & flag::CHUNKS != 0 {
            let mut data: *mut c_void = std::ptr::null_mut();
            let n = self.raw.ask(ask::GET_CHUNK, 0, 0, (&raw mut data).cast(), 0.0);
            if n > 0 && !data.is_null() {
                out.extend(BANK.iter().chain(&program));
                // It belongs to the plugin, and only until the next question.
                out.extend(unsafe { std::slice::from_raw_parts(data as *const u8, n as usize) });
            }
        } else {
            out.extend(KNOBS.iter().chain(&program));
            out.extend((0..self.raw.count()).flat_map(|i| self.raw.value(i).to_le_bytes()));
        }
        PluginState { component: out, controller: vec![] }
    }

    /// No sound may be made meanwhile.
    pub fn set_state(&self, state: &PluginState) -> Result<()> {
        let s = &state.component;
        if s.is_empty() { return Ok(()) }
        let (Some(kind), Some(program), Some(rest)) = (s.first_chunk::<4>(), s.get(4..8), s.get(8..)) else { return fail(format!("{} did not accept its saved settings", self.info.name)) };
        let program = i32::from_le_bytes([program[0], program[1], program[2], program[3]]);
        let program = (0..unsafe { (*self.raw.effect).programs }).contains(&program).then_some(program);
        let before = TURNING.replace(true);
        let done = match kind {
            BANK if self.raw.flags() & flag::CHUNKS != 0 => {
                let mut own = rest.to_vec();
                self.raw.ask(ask::SET_CHUNK, 0, own.len() as isize, own.as_mut_ptr().cast(), 0.0);
                true
            }
            KNOBS => {
                if let Some(p) = program { self.raw.ask(ask::SET_PROGRAM, 0, p as isize, std::ptr::null_mut(), 0.0); }
                rest.chunks_exact(4).enumerate().for_each(|(i, b)| self.raw.turn(i as i32, f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
                true
            }
            _ => false,
        };
        TURNING.set(before);
        if done { Ok(()) } else { fail(format!("{} did not accept its saved settings", self.info.name)) }
    }

    pub fn view(&self) -> Option<View> {
        (self.raw.flags() & flag::EDITOR != 0).then(|| View { raw: self.raw.clone() })
    }
}

impl Drop for Plugin {
    fn drop(&mut self) {
        self.deactivate();
    }
}

/// The plugin's own interface. It draws itself into a window of ours.
pub struct View {
    raw: Arc<Raw>,
}

impl View {
    pub fn size(&self) -> Option<(i32, i32)> {
        let mut r: *const Rect = std::ptr::null();
        self.raw.ask(ask::EDIT_RECT, 0, 0, (&raw mut r).cast(), 0.0);
        let r = unsafe { r.as_ref()? };
        let (w, h) = (r.right as i32 - r.left as i32, r.bottom as i32 - r.top as i32);
        (w > 0 && h > 0).then_some((w, h))
    }
    pub fn open(&self, window: isize) {
        self.raw.host.window.store(window, Relaxed);
        self.raw.ask(ask::EDIT_OPEN, 0, 0, window as *mut c_void, 0.0);
    }
    /// To be called about 50 times a second: many draw only then. Gives the size it now wants, if that is new.
    pub fn idle(&self) -> Option<(i32, i32)> {
        self.raw.simple(ask::EDIT_IDLE);
        self.raw.host.resize.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|(w, h)| (1..=16_000).contains(w) && (1..=16_000).contains(h))
    }
    pub fn close(&self) {
        self.raw.simple(ask::EDIT_CLOSE);
        self.raw.host.window.store(0, Relaxed);
    }
}

#[cfg(windows)]
impl kanade_vst3::editor::Face for View {
    fn size(&self) -> Option<(i32, i32)> { View::size(self) }
    fn attach(&self, window: isize) -> Result<()> {
        self.open(window);
        Ok(())
    }
    fn idle(&self) -> Option<(i32, i32)> { View::idle(self) }
    fn detach(&self) { self.close() }
}

/// The half of a plugin that makes sound. Lives on the audio thread and never allocates there.
pub struct Processor {
    raw: Arc<Raw>,
    midi: Box<[Midi; EVENTS]>,
    count: usize,
    events: Box<Events>,
    ins: Vec<Vec<f32>>,
    outs: Vec<Vec<f32>>,
    in_ptrs: Vec<*mut f32>,
    out_ptrs: Vec<*mut f32>,
    max_block: usize,
    /// The note that sounds on each key. MIDI knows only one.
    keys: [Option<i32>; 128],
    was_playing: bool,
}
// Only one thread ever calls it at a time.
unsafe impl Send for Processor {}

impl Processor {
    fn new(raw: Arc<Raw>, max_block: usize) -> Result<Self> {
        let (i, o) = unsafe { ((*raw.effect).inputs, (*raw.effect).outputs) };
        if !(0..=256).contains(&i) || !(0..=256).contains(&o) { return fail("The plugin says it has an impossible number of channels") }
        let make = |n: i32| vec![vec![0f32; max_block]; n as usize];
        Ok(Self {
            raw,
            midi: Box::new([Midi::default(); EVENTS]),
            count: 0,
            events: Box::new(Events { count: 0, reserved: 0, list: [std::ptr::null_mut(); EVENTS] }),
            ins: make(i),
            outs: make(o),
            in_ptrs: vec![std::ptr::null_mut(); i as usize],
            out_ptrs: vec![std::ptr::null_mut(); o as usize],
            max_block,
            keys: [None; 128],
            was_playing: false,
        })
    }

    fn push(&mut self, offset: u32, data: [u8; 3]) {
        if self.count < EVENTS {
            self.midi[self.count] = Midi { kind: 1, size: size_of::<Midi>() as i32, offset: offset as i32, data: [data[0], data[1], data[2], 0], ..Default::default() };
            self.count += 1;
        }
    }

    /// `velocity` is 0..1; `offset` counts samples from the start of the next block.
    pub fn note_on(&mut self, offset: u32, pitch: u8, velocity: f32, id: i32) {
        let key = pitch.min(127);
        // The same key again: the old note ends here, or its end would silence the new one.
        if self.keys[key as usize].replace(id).is_some() { self.push(offset, [0x80, key, 0]) }
        self.push(offset, [0x90, key, (velocity * 127.0).round().clamp(1.0, 127.0) as u8]);
    }

    pub fn note_off(&mut self, offset: u32, pitch: u8, id: i32) {
        let key = pitch.min(127);
        if self.keys[key as usize] == Some(id) {
            self.keys[key as usize] = None;
            self.push(offset, [0x80, key, 0]);
        }
    }

    pub fn set_param(&mut self, offset: u32, id: u32, value: f64) {
        if id == WHEEL {
            let v = (value.clamp(0.0, 1.0) * 16384.0).round().min(16383.0) as u16;
            self.push(offset, [0xE0, (v & 127) as u8, (v >> 7) as u8]);
        } else if let Ok(i) = i32::try_from(id) {
            // VST2 knows no places within a block for knobs.
            self.raw.turn(i, value as f32);
        }
    }

    /// Runs one block in place: `left`/`right` go in and come out changed (instruments ignore the input).
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], t: &Transport) -> bool {
        let n = left.len().min(right.len());
        if n > self.max_block { return false }
        match self.ins.as_mut_slice() {
            [] => {}
            [mono] => mono[..n].iter_mut().zip(left.iter().zip(right.iter())).for_each(|(m, (l, r))| *m = (l + r) * 0.5),
            [l, r, ..] => {
                l[..n].copy_from_slice(&left[..n]);
                r[..n].copy_from_slice(&right[..n]);
            }
        }
        self.outs.iter_mut().for_each(|c| c[..n].fill(0.0));
        // Pointed at anew every block: a plugin may have swapped them.
        self.in_ptrs.iter_mut().zip(&mut self.ins).chain(self.out_ptrs.iter_mut().zip(&mut self.outs)).for_each(|(p, c)| *p = c.as_mut_ptr());

        let bar = t.beats_per_bar.max(1) as f64;
        let changed = std::mem::replace(&mut self.was_playing, t.playing) != t.playing;
        let flags = time::BEAT | time::TEMPO | time::BARS | time::SIGNATURE | if t.playing { time::PLAYING } else { 0 } | if changed { time::CHANGED } else { 0 };
        let rate = f64::from_bits(self.raw.host.rate.load(Relaxed));
        let before = PLAYING.replace(true);
        unsafe {
            *self.raw.host.time.get() = Time { sample: t.sample as f64, sample_rate: rate, beat: t.beat, tempo: t.tempo, bar_start: (t.beat / bar).floor() * bar, beats_per_bar: t.beats_per_bar, beat_unit: 4, flags, ..Default::default() };
            if self.count > 0 {
                for i in 0..self.count {
                    self.midi[i].offset = self.midi[i].offset.min(n as i32 - 1).max(0);
                    self.events.list[i] = &raw mut self.midi[i]
                }
                self.events.count = self.count as i32;
                self.raw.ask(ask::EVENTS, 0, 0, (&raw mut *self.events).cast(), 0.0);
            }
            let e = self.raw.effect;
            let run = if (*e).flags & flag::REPLACING != 0 { (*e).process } else { (*e).process_adding };
            if let Some(f) = run { f(e, self.in_ptrs.as_ptr(), self.out_ptrs.as_ptr(), n as i32) }
        }
        PLAYING.set(before);
        // Kept until here: some plugins read them only while they make sound.
        self.count = 0;
        match self.outs.as_slice() {
            [] => {}
            [mono] => {
                left[..n].copy_from_slice(&mono[..n]);
                right[..n].copy_from_slice(&mono[..n]);
            }
            [l, r, ..] => {
                left[..n].copy_from_slice(&l[..n]);
                right[..n].copy_from_slice(&r[..n]);
            }
        }
        // A misbehaving plugin must not poison the whole mix.
        left[..n].iter_mut().chain(&mut right[..n]).filter(|s| !s.is_finite()).for_each(|s| *s = 0.0);
        true
    }
}
