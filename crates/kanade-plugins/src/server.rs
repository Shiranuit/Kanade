//! The plugin's process.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::{BorrowedHandle, IntoRawHandle};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use kanade_core::PluginBlob;
use kanade_engine::{BLOCK, Event};
use kanade_vst3::{PluginState, Transport, editor};
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetCurrentThreadId, GetProcessIoCounters, IO_COUNTERS, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL, TerminateProcess};
use windows_sys::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjects, PostThreadMessageW, QS_ALLINPUT, WM_NULL};

use crate::hosted::{Plugin, Processor};
use crate::protocol::{Ask, ParamInfo, Request, Say};
use crate::shared::Link;

unsafe extern "C" {
    fn _open_osfhandle(handle: isize, flags: i32) -> i32;
    fn _get_osfhandle(number: i32) -> isize;
    fn _dup2(from: i32, to: i32) -> i32;
}

/// Ends at once. Some plugins crash while cleaning up, and nothing here needs cleaning.
fn end() -> ! {
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    std::process::exit(0)
}

struct Running {
    editor: Option<editor::Editor>,
    size: (i32, i32),
    plugin: Plugin,
    sound: Arc<Mutex<Option<Processor>>>,
    /// Blocks of sound made so far.
    blocks: Arc<AtomicU64>,
    /// A knob was moved from outside since the settings were last read.
    touched: bool,
    rate: u32,
    offline: bool,
}

pub fn run(name: &str) -> ! {
    let Some(link) = Link::open(name) else { end() };
    // Plugins like to print. Their text must not mix with ours, so they get another output. They get another
    // input too: while we wait for a line, Windows stops everyone who only asks what the input is, and many
    // libraries do so when they are loaded.
    let (mut out, input) = unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        let ours = |which, number: i32| {
            let real = GetStdHandle(which);
            if real.is_null() || real == INVALID_HANDLE_VALUE {
                end()
            }
            let Ok(ours) = BorrowedHandle::borrow_raw(real).try_clone_to_owned() else { end() };
            if let Ok(nowhere) = File::options().read(true).write(true).open("NUL") {
                // The C library has looked already, so it must be told as well. This lets go of the old one.
                let new = _open_osfhandle(nowhere.into_raw_handle() as isize, 0);
                _dup2(new, number);
                SetStdHandle(which, _get_osfhandle(number) as _);
            }
            File::from(ours)
        };
        (ours(STD_OUTPUT_HANDLE, 1), ours(STD_INPUT_HANDLE, 0))
    };
    let mut say = move |s: Say| {
        let mut line = serde_json::to_string(&s).unwrap_or_default();
        line.push('\n');
        if out.write_all(line.as_bytes()).is_err() {
            end()
        }
    };

    editor::prepare_thread();
    let main = unsafe { GetCurrentThreadId() };
    let (send, asks) = mpsc::channel::<Request>();
    std::thread::spawn(move || {
        for line in BufReader::new(input).lines() {
            let Ok(line) = line else { break };
            if let Ok(r) = serde_json::from_str(&line) {
                let _ = send.send(r);
                unsafe { PostThreadMessageW(main, WM_NULL, 0, 0) };
            }
        }
        // Kanade is gone, or has let go of us.
        std::thread::sleep(Duration::from_secs(2));
        end()
    });

    let link = Arc::new(link);
    let mut running: Option<Running> = None;
    loop {
        while let Ok(Request { n, ask }) = asks.try_recv() {
            if matches!(ask, Ask::Quit) {
                if let Some(mut r) = running.take() {
                    drop(r.editor.take());
                    // Taking the processor away stops the sound before the plugin is switched off.
                    drop(r.sound.lock().map(|mut s| s.take()));
                    r.plugin.deactivate();
                }
                end()
            }
            say(match answer(&mut running, ask, &link) {
                Ok(value) => Say::Reply { n, value },
                Err(error) => Say::Failed { n, error },
            });
        }
        if !editor::pump() {
            end()
        }
        if let Some(r) = &mut running {
            if let Some(e) = &r.editor { e.idle() }
            if r.editor.as_ref().is_some_and(|e| e.is_closed()) {
                r.editor = None;
                say(Say::WindowClosed);
            }
            if let Some(size) = r.editor.as_ref().filter(|e| e.parent() != 0).map(|e| e.size()).filter(|s| *s != r.size) {
                r.size = size;
                say(Say::Size { width: size.0, height: size.1 });
            }
            let feedback = r.plugin.feedback();
            if !feedback.edits.is_empty() {
                r.touched = true;
                if r.plugin.is_split() && let Ok(mut s) = r.sound.lock() {
                    // The window only moves knobs; the sound follows when told.
                    feedback.edits.iter().for_each(|(id, v)| { if let Some(s) = s.as_mut() { s.set_param(0, *id, *v) } });
                }
                let mut last = std::collections::BTreeMap::new();
                feedback.edits.iter().for_each(|(id, v)| { last.insert(*id, *v); });
                last.into_iter().for_each(|(id, value)| say(Say::Moved { id, value }));
            }
            if feedback.dirty || feedback.restart_flags != 0 || !feedback.edits.is_empty() {
                say(Say::Changed);
            }
            // The plugin asks to be reloaded, or its layout or delay is different now.
            if feedback.restart_flags & (1 | 2 | 8) != 0 {
                let mut s = r.sound.lock().unwrap_or_else(|e| e.into_inner());
                *s = None;
                r.plugin.deactivate();
                *s = r.plugin.activate(r.rate as f64, BLOCK, r.offline).ok();
                say(Say::Latency { samples: r.plugin.latency() });
            }
        }
        unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 20, QS_ALLINPUT) };
    }
}

/// Bytes this process has read from files.
fn read_so_far() -> u64 {
    let mut c = IO_COUNTERS::default();
    unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut c) };
    c.ReadTransferCount
}

fn answer(running: &mut Option<Running>, ask: Ask, link: &Arc<Link>) -> Result<Value, String> {
    if let Ask::Open { path, class, rate, offline, state } = ask {
        let mut plugin = Plugin::open(&path, &class)?;
        let mut processor = plugin.activate(rate as f64, BLOCK, offline)?;
        let blob = PluginBlob::from(state);
        if !blob.component.is_empty() {
            plugin.set_state(&PluginState { component: blob.component, controller: blob.controller })?;
        }
        // Many plugins finish loading only once they are asked for sound.
        let still = Transport { playing: false, tempo: 120.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
        for _ in 0..8 {
            processor.process(&mut [0.0; BLOCK], &mut [0.0; BLOCK], &still);
            editor::pump();
        }
        // Some go on reading their recordings long after they say they are ready, and stay silent until then.
        if plugin.loads_late() {
            let (begin, mut last, mut quiet) = (Instant::now(), read_so_far(), Instant::now());
            while quiet.elapsed() < Duration::from_millis(500) && begin.elapsed() < Duration::from_secs(10) {
                processor.process(&mut [0.0; BLOCK], &mut [0.0; BLOCK], &still);
                editor::pump();
                std::thread::sleep(Duration::from_millis(5));
                let now = read_so_far();
                if now != last { (last, quiet) = (now, Instant::now()) }
            }
        }
        let opened = plugin.opened();
        let sound = Arc::new(Mutex::new(Some(processor)));
        let blocks = Arc::new(AtomicU64::new(0));
        let (shared, link, count) = (sound.clone(), link.clone(), blocks.clone());
        // The knob behind the pitch wheel, for plugins that have one.
        let wheel = plugin.midi_controller(129);
        std::thread::spawn(move || {
            if !offline {
                unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
            }
            make_sound(&link, &shared, &count, wheel)
        });
        plugin.feedback();
        *running = Some(Running { editor: None, size: (0, 0), plugin, sound, blocks, touched: false, rate, offline });
        return Ok(json!(opened));
    }
    let r = running.as_mut().ok_or("No plugin is open")?;
    match ask {
        Ask::State => {
            // The sound side learns about moved knobs with its next block, and only then are they
            // part of the settings. Without playback nobody asks for a block, so one is made here.
            if std::mem::take(&mut r.touched) {
                let (start, end) = (r.blocks.load(Relaxed), Instant::now() + Duration::from_millis(60));
                while r.blocks.load(Relaxed) < start + 2 && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(1));
                }
                if r.blocks.load(Relaxed) < start + 2
                    && let Some(p) = r.sound.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                        p.process(&mut [0.0; BLOCK], &mut [0.0; BLOCK], &Transport { playing: false, tempo: 120.0, beat: 0.0, sample: 0, beats_per_bar: 4 });
                    }
                editor::pump();
            }
            let s = r.plugin.state();
            Ok(json!(crate::protocol::Blob::from(&PluginBlob { component: s.component, controller: s.controller })))
        }
        Ask::Restore { state } => {
            let b = PluginBlob::from(state);
            // A VST2 plugin must not play while its settings are exchanged.
            let _quiet = (!r.plugin.is_split()).then(|| r.sound.lock().unwrap_or_else(|e| e.into_inner()));
            r.plugin.set_state(&PluginState { component: b.component, controller: b.controller })?;
            Ok(Value::Null)
        }
        Ask::Params => {
            let list: Vec<ParamInfo> = r
                .plugin
                .params()
                .into_iter()
                .filter(|p| !p.read_only)
                .filter_map(|p| {
                    let (value, text) = r.plugin.param(p.id)?;
                    let text = if p.units.is_empty() || text.ends_with(&p.units) { text } else { format!("{text} {}", p.units) };
                    Some(ParamInfo { id: p.id, name: p.name, value, text, automatable: p.automatable })
                })
                .collect();
            Ok(json!(list))
        }
        Ask::Set { id, value } => {
            r.touched = true;
            r.plugin.set_param(id, value);
            if r.plugin.is_split() && let Some(s) = r.sound.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                s.set_param(0, id, value);
            }
            Ok(json!(r.plugin.param(id).map(|p| p.1)))
        }
        Ask::Show { title } => {
            match &r.editor {
                Some(e) if e.parent() == 0 => e.focus(),
                _ => {
                    // The old one must be gone first: a plugin has only one interface.
                    r.editor = None;
                    r.editor = Some(editor::Editor::open(r.plugin.face()?, &title, 0).map_err(|e| e.0)?);
                }
            }
            Ok(json!(r.editor.as_ref().map(|e| e.window())))
        }
        Ask::Place { parent, area, scroll } => {
            let parent = parent as isize;
            match &r.editor {
                // It has a window of its own just now.
                Some(e) if e.parent() == 0 => {}
                Some(e) if parent == 0 => e.park(),
                None if parent == 0 => {}
                e => {
                    if e.as_ref().is_none_or(|e| e.parent() != parent) {
                        r.editor = None;
                        r.size = (0, 0);
                        r.editor = Some(editor::Editor::open(r.plugin.face()?, "", parent).map_err(|e| e.0)?);
                    }
                    if let Some(e) = &r.editor { e.place(area, scroll) }
                }
            }
            Ok(Value::Null)
        }
        Ask::Hide => {
            r.editor = None;
            Ok(Value::Null)
        }
        Ask::Open { .. } | Ask::Quit => Ok(Value::Null),
    }
}

fn make_sound(link: &Link, processor: &Mutex<Option<Processor>>, blocks: &AtomicU64, wheel: Option<u32>) {
    kanade_engine::fast_floats();
    let mut held: Vec<(u8, u32)> = Vec::with_capacity(256);
    // One wheel for all notes: it follows the latest note that bends.
    let (mut lead, mut turned) = (0, 0f32);
    loop {
        let Some(n) = link.next() else { continue };
        // Ours until `finish`.
        let x = unsafe { &mut *link.view() };
        let frames = (x.frames as usize).min(BLOCK);
        if let Some(p) = processor.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            for w in &x.events[..(x.count as usize).min(x.events.len())] {
                let (offset, event) = w.read();
                match event {
                    Some(Event::On { pitch, velocity, id, bends }) => {
                        if let Some(w) = wheel && turned != 0.0 && (bends || !held.iter().any(|h| h.1 == lead)) {
                            p.set_param(offset, w, 0.5);
                            turned = 0.0;
                        }
                        if bends { lead = id }
                        p.note_on(offset, pitch, velocity, id as i32);
                        if held.len() < held.capacity() {
                            held.push((pitch, id));
                        }
                    }
                    Some(Event::Off { pitch, id }) => {
                        p.note_off(offset, pitch, id as i32);
                        held.retain(|h| h.1 != id);
                    }
                    Some(Event::Bend { id, by, .. }) => if let Some(w) = wheel && id == lead {
                        turned = by.clamp(-1.0, 1.0);
                        p.set_param(offset, w, 0.5 + turned as f64 * 0.5);
                    },
                    Some(Event::Param { id, value }) => p.set_param(offset, id, value as f64),
                    Some(Event::AllOff) => held.drain(..).for_each(|(pitch, id)| p.note_off(offset, pitch, id as i32)),
                    None => {}
                }
            }
            let t = Transport { playing: x.playing != 0, tempo: x.bpm, beat: x.beat, sample: x.sample, beats_per_bar: x.beats_per_bar as i32 };
            let [l, r] = &mut x.sound;
            p.process(&mut l[..frames], &mut r[..frames], &t);
            blocks.fetch_add(1, Relaxed);
        }
        link.finish(n);
    }
}
