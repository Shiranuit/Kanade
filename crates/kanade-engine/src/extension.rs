//! Runs extensions: small WebAssembly programs that work out sound.
//!
//! They are closed in: a program that asks for anything from outside is not accepted, it can use a fixed amount of
//! memory, and each piece of sound may cost only so many steps. One that goes wrong falls silent, and nothing else does.
//!
//! What a program exports:
//! - `memory`
//! - `about() -> i32`: where a text (JSON, closed by a zero) lies that describes it
//! - `inputs() -> i32`: where 8 rows of 32 numbers (f32) lie that Kanade fills
//! - `outputs() -> i32`: where it leaves one row of 32 numbers, or two for left and right
//! - `setup(rate: f32, voices: i32)`, if it wants to know
//! - `start(voice: i32)`, if it remembers something: a note begins
//! - `run(voice: i32, samples: i32)`: the next 1 to 32 samples

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use kanade_core::extension::{About, Extension, INPUTS};
use kanade_core::{Error, Result, fail};
use wasmtime::{Config, Engine, Extern, Func, ImportType, Instance, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc, WasmParams, WasmResults};

use crate::patch::{PIECE, Row};

/// The largest program, and the most memory it can use.
const LARGEST: usize = 16 << 20;
const MEMORY: usize = 64 << 20;
/// Steps for getting ready, and for one piece of sound.
const READY: u64 = 400_000_000;
const RUN: u64 = 400_000;

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut c = Config::new();
        c.consume_fuel(true);
        // The same sound on every computer.
        c.cranelift_nan_canonicalization(true);
        c.relaxed_simd_deterministic(true);
        // Without catching faults of the whole program, which plugins do as well.
        c.signals_based_traps(false);
        c.memory_reservation(0);
        c.memory_guard_size(0);
        c.memory_reservation_for_growth(1 << 20);
        Engine::new(&c).expect("these settings go together")
    })
}

pub(crate) fn bad(what: &str, e: impl std::fmt::Display) -> Error {
    Error(format!("The extension {what}: {e:#}"))
}

/// Translated programs, as many notes use the same one.
fn module(code: &[u8]) -> Result<Module> {
    static DONE: Mutex<Option<HashMap<Vec<u8>, Module>>> = Mutex::new(None);
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    let done = done.get_or_insert_default();
    if let Some(m) = done.get(code) { return Ok(m.clone()) }
    if code.len() > LARGEST { return fail("The extension is too large") }
    let m = Module::new(engine(), code).map_err(|e| bad("is no usable WebAssembly", e))?;
    if let Some(i) = m.imports().find(|i| !crate::desk::known(i)) { return fail(format!("The extension asks for {}.{} from outside. Only `ask`, `send` and `take` of `kanade` exist: build it for wasm32-unknown-unknown, without system functions", i.module(), i.name())) }
    done.insert(code.to_owned(), m.clone());
    Ok(m)
}

pub(crate) struct Runner {
    store: Store<StoreLimits>,
    memory: Memory,
    start: Option<TypedFunc<i32, ()>>,
    run: TypedFunc<(i32, i32), ()>,
    inputs: usize,
    outputs: usize,
    stereo: bool,
    code: Arc<[u8]>,
    broken: bool,
}

pub(crate) struct Open<T: 'static> {
    pub store: Store<T>,
    instance: Instance,
    pub memory: Memory,
}

pub(crate) fn limits() -> StoreLimits {
    StoreLimitsBuilder::new().memory_size(MEMORY).table_elements(10_000).instances(1).memories(1).tables(4).build()
}
/// Where sound is made, nothing can be asked: it must never wait.
fn deaf(store: &mut Store<StoreLimits>, i: &ImportType) -> Extern {
    match i.name() {
        "ask" => Func::wrap(store, |_: i32, _: i32| -> wasmtime::Result<i32> { Err(wasmtime::Error::msg("nothing can be asked while making sound")) }),
        "send" => Func::wrap(store, |_: i32, _: i32| -> wasmtime::Result<()> { Err(wasmtime::Error::msg("nothing can be sent while making sound")) }),
        _ => Func::wrap(store, |_: i32| -> wasmtime::Result<()> { Err(wasmtime::Error::msg("nothing can be taken while making sound")) }),
    }.into()
}
fn quiet(code: &[u8]) -> Result<Open<StoreLimits>> {
    Open::new(code, limits(), |l| l, deaf)
}

impl<T: 'static> Open<T> {
    pub fn new(code: &[u8], data: T, limiter: fn(&mut T) -> &mut StoreLimits, import: fn(&mut Store<T>, &ImportType) -> Extern) -> Result<Self> {
        let module = module(code)?;
        let mut store = Store::new(engine(), data);
        store.limiter(move |l| limiter(l));
        store.set_fuel(READY).map_err(|e| bad("cannot start", e))?;
        let instance = { let given: Vec<Extern> = module.imports().map(|i| import(&mut store, &i)).collect(); Instance::new(&mut store, &module, &given) }.map_err(|e| bad("cannot start", e))?;
        let Some(memory) = instance.get_memory(&mut store, "memory") else { return fail("The extension does not export `memory`") };
        Ok(Self { store, instance, memory })
    }
    pub fn function<P: WasmParams, R: WasmResults>(&mut self, name: &str) -> Result<TypedFunc<P, R>> {
        self.instance.get_typed_func(&mut self.store, name).map_err(|e| bad(&format!("needs the function `{name}`"), e))
    }
    /// Calls a function that tells where something lies, and checks that it fits.
    fn place(&mut self, name: &str, bytes: usize) -> Result<usize> {
        let at = self.function::<(), i32>(name)?.call(&mut self.store, ()).map_err(|e| bad(&format!("failed in `{name}`"), e))? as u32 as usize;
        if at % 4 != 0 || at + bytes > self.memory.data_size(&self.store) { return fail(format!("The extension gives a place outside its memory for `{name}`")) }
        Ok(at)
    }
}

/// Asks a program what it is, and tries it once.
pub fn about(code: &[u8]) -> Result<About> {
    let mut o = quiet(code)?;
    let at = o.place("about", 1)?;
    let text = &o.memory.data(&o.store)[at..];
    let Some(end) = text.iter().take(20_000).position(|b| *b == 0) else { return fail("The extension's description has no end") };
    let mut about: About = serde_json::from_slice(&text[..end]).map_err(|e| bad("describes itself wrongly", e))?;
    about.sound = o.instance.get_func(&mut o.store, "run").is_some();
    if about.desk() { o.function::<i32, i32>("room")?; o.function::<i32, ()>("event")?; }
    if !about.sound { return Ok(about) }
    let mut r = Runner::new(&Extension { about: about.clone(), code: code.into(), file: None }, 48000.0, 1)?;
    r.start(0);
    let quiet = [0.0; PIECE];
    let mut out = [[0.0; PIECE]; 3];
    r.run(0, &[&quiet; INPUTS], &mut out, PIECE);
    if r.broken { return fail(format!("The extension {} stops with a fault, or takes too long, when it is run", about.name)) }
    Ok(about)
}

/// Lets songs and patches use extensions.
pub fn prepare() {
    kanade_core::extension::reads(about);
}

impl Runner {
    pub fn new(e: &Extension, rate: f32, voices: usize) -> Result<Self> {
        let mut o = quiet(&e.code)?;
        let inputs = o.place("inputs", INPUTS * PIECE * 4)?;
        let outputs = o.place("outputs", PIECE * 4 * if e.about.stereo { 2 } else { 1 })?;
        if o.instance.get_func(&mut o.store, "setup").is_some() { o.function::<(f32, i32), ()>("setup")?.call(&mut o.store, (rate, voices as i32)).map_err(|e| bad("failed in `setup`", e))? }
        let start = if o.instance.get_func(&mut o.store, "start").is_some() { Some(o.function("start")?) } else { None };
        let run = o.function("run")?;
        Ok(Self { memory: o.memory, start, run, inputs, outputs, stereo: e.about.stereo, code: e.code.clone(), store: o.store, broken: false })
    }
    pub fn same(&self, other: &Self) -> bool {
        self.code == other.code
    }
    pub fn start(&mut self, voice: usize) {
        if self.broken { return }
        if let Some(f) = &self.start { self.broken = self.store.set_fuel(RUN * 4).is_err() || f.call(&mut self.store, voice as i32).is_err() }
    }
    /// Gives both sides together, the left and the right one.
    pub fn run(&mut self, voice: usize, input: &[&Row; INPUTS], out: &mut [Row; 3], n: usize) {
        if !self.broken {
            let data = self.memory.data_mut(&mut self.store);
            for (i, row) in input.iter().enumerate() {
                for (place, x) in data[self.inputs + i * PIECE * 4..].chunks_exact_mut(4).zip(&row[..n]) { place.copy_from_slice(&x.to_le_bytes()) }
            }
            self.broken = self.store.set_fuel(RUN).is_err() || self.run.call(&mut self.store, (voice as i32, n as i32)).is_err();
        }
        if self.broken { return out.iter_mut().for_each(|r| r[..n].fill(0.0)) }
        let data = self.memory.data(&self.store);
        let mut read = |side: usize, to: usize| for (x, place) in out[to][..n].iter_mut().zip(data[self.outputs + side * PIECE * 4..].chunks_exact(4)) {
            let v = f32::from_le_bytes([place[0], place[1], place[2], place[3]]);
            *x = if v.is_finite() { v.clamp(-1e6, 1e6) } else { 0.0 };
        };
        if !self.stereo { return read(0, 0) }
        read(0, 1);
        read(1, 2);
        for i in 0..n { out[0][i] = (out[1][i] + out[2][i]) * 0.5 }
    }
}
