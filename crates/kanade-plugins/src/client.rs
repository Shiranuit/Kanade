//! Kanade's side: starts plugin processes and talks to them.
// Plugins only run on Windows for now, so elsewhere much of this waits unused.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

use kanade_core::{Error, Id, PluginBlob, PluginRef, Result, fail};
use kanade_engine::{Context, Event, Host, Unit};
use serde_json::Value;

use crate::protocol::{Ask, Blob, Opened, ParamInfo, Request, Say};

type Answer = std::result::Result<Value, String>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the reader thread and everyone else share.
#[derive(Default)]
struct Status {
    waiting: Mutex<HashMap<u32, mpsc::Sender<Answer>>>,
    changed: AtomicBool,
    window: AtomicBool,
    dead: AtomicBool,
    latency: AtomicU32,
    size: Mutex<Option<(i32, i32)>>,
    /// Why the interface could not be shown inside Kanade.
    trouble: Mutex<Option<String>>,
    /// Knobs moved in the plugin's window since the last look.
    moved: Mutex<Vec<(u32, f64)>>,
}

/// One running plugin.
pub struct Remote {
    pub name: String,
    pub info: Opened,
    child: Mutex<Child>,
    input: Mutex<Option<ChildStdin>>,
    status: Arc<Status>,
    next: AtomicU32,
    /// The settings the song and the plugin last agreed on.
    known: Mutex<Arc<PluginBlob>>,
}

/// Programs that hold a plugin now, by their process number.
static PROCESSES: Mutex<Vec<u32>> = Mutex::new(vec![]);

pub fn processes() -> Vec<u32> {
    lock(&PROCESSES).clone()
}

/// The program that holds a plugin sits beside the running one.
fn program() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("KANADE_PLUGIN") {
        return Ok(p.into());
    }
    let me = std::env::current_exe()?;
    let file = format!("kanade-plugin{}", std::env::consts::EXE_SUFFIX);
    // Tests and examples run one folder deeper than the programs.
    me.ancestors().skip(1).take(2).map(|d| d.join(&file)).find(|p| p.is_file()).ok_or_else(|| Error(format!("{file} is missing beside {}", me.display())))
}

impl Remote {
    fn request(&self, ask: Ask, patience: Duration) -> Result<Value> {
        let n = self.next.fetch_add(1, Relaxed);
        let (send, answer) = mpsc::channel();
        lock(&self.status.waiting).insert(n, send);
        let mut line = serde_json::to_string(&Request { n, ask }).map_err(|e| Error(e.to_string()))?;
        line.push('\n');
        let sent = lock(&self.input).as_mut().is_some_and(|i| i.write_all(line.as_bytes()).and_then(|_| i.flush()).is_ok());
        let result = if !sent || self.status.dead.load(Acquire) { Err(mpsc::RecvTimeoutError::Disconnected) } else { answer.recv_timeout(patience) };
        lock(&self.status.waiting).remove(&n);
        match result {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => fail(format!("{}: {e}", self.name)),
            Err(mpsc::RecvTimeoutError::Timeout) => fail(format!("{} does not answer. It may be waiting for you in a window of its own", self.name)),
            Err(_) => fail(format!("{} has crashed", self.name)),
        }
    }

    pub fn is_alive(&self) -> bool {
        !self.status.dead.load(Acquire)
    }
    /// Ends a plugin that hangs. The song goes on without it.
    pub fn stop_by_force(&self) {
        let _ = lock(&self.child).kill();
    }
    pub fn window_open(&self) -> bool {
        self.status.window.load(Relaxed)
    }
    pub fn show(&self, title: &str) -> Result<()> {
        self.request(Ask::Show { title: title.into() }, Duration::from_secs(30))?;
        self.status.window.store(true, Relaxed);
        Ok(())
    }
    /// Shows the interface inside one of Kanade's windows. Does not wait for it.
    pub fn place(&self, parent: isize, area: [i32; 4], scroll: [i32; 2]) {
        let Ok(mut line) = serde_json::to_string(&Request { n: 0, ask: Ask::Place { parent: parent as i64, area, scroll } }) else { return };
        line.push('\n');
        if let Some(i) = lock(&self.input).as_mut() { let _ = i.write_all(line.as_bytes()).and_then(|_| i.flush()); }
    }
    /// How large the interface inside Kanade is, once it is there.
    pub fn size(&self) -> Option<(i32, i32)> {
        *lock(&self.status.size)
    }
    pub fn trouble(&self) -> Option<String> {
        lock(&self.status.trouble).clone()
    }
    pub fn hide(&self) -> Result<()> {
        self.request(Ask::Hide, Duration::from_secs(10))?;
        self.status.window.store(false, Relaxed);
        Ok(())
    }
    pub fn params(&self) -> Result<Vec<ParamInfo>> {
        serde_json::from_value(self.request(Ask::Params, Duration::from_secs(20))?).map_err(|e| Error(e.to_string()))
    }
    /// Moves a knob. Gives back its new value as the plugin writes it.
    pub fn set(&self, id: u32, value: f64) -> Result<String> {
        let text = self.request(Ask::Set { id, value }, Duration::from_secs(10))?;
        self.status.changed.store(true, Relaxed);
        Ok(text.as_str().unwrap_or_default().into())
    }
    pub fn take_moved(&self) -> Vec<(u32, f64)> {
        std::mem::take(&mut lock(&self.status.moved))
    }
    /// Samples of delay the plugin causes now.
    pub fn latency(&self) -> usize {
        self.status.latency.load(Relaxed) as usize
    }

    /// The plugin's settings, if they changed since the song last knew them.
    pub fn changed_state(&self) -> Result<Option<Arc<PluginBlob>>> {
        if !self.is_alive() || !self.status.changed.swap(false, Relaxed) {
            return Ok(None);
        }
        let value = self.request(Ask::State, Duration::from_secs(60)).inspect_err(|_| self.status.changed.store(true, Relaxed))?;
        let blob: Blob = serde_json::from_value(value).map_err(|e| Error(e.to_string()))?;
        let blob = Arc::new(PluginBlob::from(blob));
        let mut known = lock(&self.known);
        if *known == blob || blob.component.is_empty() {
            return Ok(None);
        }
        *known = blob.clone();
        Ok(Some(blob))
    }

    fn restore(&self, state: &Arc<PluginBlob>) {
        let mut known = lock(&self.known);
        if *known == *state || state.component.is_empty() {
            return;
        }
        *known = state.clone();
        drop(known);
        let _ = self.request(Ask::Restore { state: Blob::from(&**state) }, Duration::from_secs(60));
        self.status.changed.store(false, Relaxed);
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let own = lock(&self.child).id();
        lock(&PROCESSES).retain(|p| *p != own);
        // Asked first, and stopped if it does not listen.
        if let Some(mut i) = lock(&self.input).take() {
            let _ = i.write_all(b"{\"n\":0,\"do\":\"quit\"}\n");
        }
        let child = self.child.get_mut().unwrap_or_else(|e| e.into_inner());
        let end = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < end {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The running plugins of one song.
#[derive(Clone, Default)]
pub struct Plugins {
    list: Arc<Mutex<HashMap<Id, Arc<Remote>>>>,
}

impl Plugins {
    pub fn get(&self, owner: Id) -> Option<Arc<Remote>> {
        lock(&self.list).get(&owner).cloned()
    }
    /// Lets go of every plugin.
    pub fn clear(&self) {
        let old = std::mem::take(&mut *lock(&self.list));
        drop(old);
    }
    pub fn all(&self) -> Vec<(Id, Arc<Remote>)> {
        lock(&self.list).iter().map(|(i, r)| (*i, r.clone())).collect()
    }
}

#[cfg(windows)]
/// Runs a plugin in a process of its own, and waits until it is ready.
fn start(plugin: &PluginRef, rate: u32, offline: bool, patience: Duration) -> Result<(Arc<Remote>, RemoteUnit)> {
    use crate::shared::Link;
    use std::os::windows::{io::AsRawHandle, process::CommandExt};
    static COUNT: AtomicU32 = AtomicU32::new(0);
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if !plugin.path.exists() {
        return fail(format!("{} is not installed: {} is missing", plugin.name, plugin.path.display()));
    }
    let salt = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let name = format!("Local\\kanade-{}-{}-{salt:x}", std::process::id(), COUNT.fetch_add(1, Relaxed));
    let link = Link::create(&name).ok_or_else(|| Error("No memory could be shared with the plugin".into()))?;
    let mut child = Command::new(program()?).arg(&name).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW).spawn()?;
    lock(&PROCESSES).push(child.id());
    let output = child.stdout.take().ok_or_else(|| Error("The plugin's process has no output".into()))?;
    let process = child.as_raw_handle() as usize;
    let status = Arc::new(Status::default());
    let seen = status.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else { break };
            match serde_json::from_str(&line) {
                Ok(Say::Reply { n, value }) => drop(lock(&seen.waiting).remove(&n).map(|w| w.send(Ok(value)))),
                Ok(Say::Failed { n: 0, error }) => *lock(&seen.trouble) = Some(error),
                Ok(Say::Failed { n, error }) => drop(lock(&seen.waiting).remove(&n).map(|w| w.send(Err(error)))),
                Ok(Say::Size { width, height }) => *lock(&seen.size) = Some((width, height)),
                Ok(Say::Changed) => seen.changed.store(true, Relaxed),
                Ok(Say::Moved { id, value }) => {
                    let mut moved = lock(&seen.moved);
                    moved.retain(|m| m.0 != id);
                    moved.push((id, value));
                }
                Ok(Say::WindowClosed) => seen.window.store(false, Relaxed),
                Ok(Say::Latency { samples }) => seen.latency.store(samples, Relaxed),
                Err(_) => {}
            }
        }
        seen.dead.store(true, Release);
        seen.window.store(false, Relaxed);
        lock(&seen.waiting).clear();
    });
    let mut remote = Remote {
        name: plugin.name.clone(),
        info: Opened { name: plugin.name.clone(), vendor: String::new(), version: String::new(), class: plugin.class.clone(), instrument: false, latency: 0 },
        input: Mutex::new(child.stdin.take()),
        child: Mutex::new(child),
        status,
        next: AtomicU32::new(1),
        known: Mutex::new(plugin.state.clone()),
    };
    let ask = Ask::Open { path: plugin.path.clone(), class: plugin.class.clone(), rate, offline, state: Blob::from(&*plugin.state) };
    let opened = remote.request(ask, patience)?;
    remote.info = serde_json::from_value(opened).map_err(|e| Error(e.to_string()))?;
    remote.status.latency.store(remote.info.latency, Relaxed);
    // A new plugin has settings the song does not know yet.
    remote.status.changed.store(plugin.state.component.is_empty(), Relaxed);
    let remote = Arc::new(remote);
    let unit = RemoteUnit { latency: remote.latency(), instrument: remote.info.instrument, remote: remote.clone(), link, process, offline, waiting: None, events: Vec::with_capacity(crate::shared::EVENTS) };
    Ok((remote, unit))
}

#[cfg(windows)]
impl Host for Plugins {
    fn open(&mut self, owner: Id, plugin: &PluginRef, rate: u32, offline: bool) -> Result<Box<dyn Unit>> {
        // FL Studio gets stuck now and then while it starts, with no window that could tell. Then it starts afresh.
        let (remote, unit) = if crate::fl::is(plugin) {
            start(plugin, rate, offline, Duration::from_secs(25)).or_else(|_| start(plugin, rate, offline, Duration::from_secs(60)))?
        } else {
            start(plugin, rate, offline, Duration::from_secs(90))?
        };
        lock(&self.list).insert(owner, remote);
        Ok(Box::new(unit))
    }
    fn restore(&mut self, owner: Id, plugin: &PluginRef) {
        if let Some(r) = self.get(owner) {
            r.restore(&plugin.state);
        }
    }
    fn close(&mut self, owner: Id) {
        lock(&self.list).remove(&owner);
    }
}

#[cfg(not(windows))]
impl Host for Plugins {
    fn open(&mut self, _: Id, plugin: &PluginRef, _: u32, _: bool) -> Result<Box<dyn Unit>> {
        fail(format!("{}: plugins only work on Windows for now", plugin.name))
    }
}

/// The plugin as the engine sees it.
#[cfg(windows)]
struct RemoteUnit {
    link: crate::shared::Link,
    process: usize,
    instrument: bool,
    offline: bool,
    latency: usize,
    /// A block the plugin did not finish in time.
    waiting: Option<u32>,
    events: Vec<crate::shared::Wire>,
    /// Keeps the process running, and its handle valid, as long as the engine may use it.
    remote: Arc<Remote>,
}

#[cfg(windows)]
impl RemoteUnit {
    /// Without an answer, an instrument is silent and an effect lets the sound through.
    fn skip(&mut self, l: &mut [f32], r: &mut [f32]) {
        if self.instrument {
            l.fill(0.0);
            r.fill(0.0);
        }
        // Kept for later, or a missed release would leave a note hanging.
        self.events.iter_mut().for_each(|e| *e = e.now());
    }
}

#[cfg(windows)]
impl Unit for RemoteUnit {
    fn event(&mut self, offset: usize, e: Event) {
        if self.events.len() < self.events.capacity() {
            // Plugins expect them in time order.
            let at = self.events.partition_point(|w| w.offset() as usize <= offset);
            self.events.insert(at, crate::shared::Wire::new(offset, e));
        }
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &Context) {
        if self.remote.status.dead.load(Relaxed) || self.waiting.is_some_and(|n| !self.link.finished(n)) {
            return self.skip(l, r);
        }
        self.waiting = None;
        let n = l.len();
        // Ours until `send`.
        let x = unsafe { &mut *self.link.view() };
        x.frames = n as u32;
        x.playing = c.playing as u32;
        x.beats_per_bar = c.beats_per_bar;
        (x.bpm, x.beat, x.sample) = (c.bpm, c.beat, c.sample);
        x.count = self.events.len() as u32;
        x.events[..self.events.len()].copy_from_slice(&self.events);
        x.sound[0][..n].copy_from_slice(l);
        x.sound[1][..n].copy_from_slice(r);
        let ticket = self.link.send();
        // Live sound cannot wait long. A file can, for plugins that load while they play.
        if self.link.wait(ticket, if self.offline { 60_000 } else { 40 }, self.process as _) {
            let x = unsafe { &*self.link.view() };
            l.copy_from_slice(&x.sound[0][..n]);
            r.copy_from_slice(&x.sound[1][..n]);
            self.events.clear();
        } else {
            self.waiting = Some(ticket);
            // These were handed over and will be played late.
            self.events.clear();
            self.skip(l, r);
        }
    }

    fn latency(&self) -> usize {
        self.latency
    }
}
