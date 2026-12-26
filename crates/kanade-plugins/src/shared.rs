//! Memory and signals seen by both processes.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::*};

use kanade_engine::{BLOCK, Event};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile};
use windows_sys::Win32::System::Threading::{CreateEventW, EVENT_ALL_ACCESS, OpenEventW, SetEvent, WaitForMultipleObjects};

pub const EVENTS: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Wire {
    offset: u32,
    kind: u32,
    id: u32,
    pitch: u32,
    value: f32,
}

impl Wire {
    pub fn new(offset: usize, e: Event) -> Self {
        let offset = offset as u32;
        match e {
            Event::On { pitch, velocity, id, bends } => Self { offset, kind: if bends { 6 } else { 1 }, id, pitch: pitch as u32, value: velocity },
            Event::Off { pitch, id } => Self { offset, kind: 2, id, pitch: pitch as u32, value: 0.0 },
            Event::Bend { id, by, .. } => Self { offset, kind: 5, id, pitch: 0, value: by },
            Event::Param { id, value } => Self { offset, kind: 3, id, pitch: 0, value },
            Event::AllOff => Self { offset, kind: 4, ..Default::default() },
        }
    }
    pub fn read(self) -> (u32, Option<Event>) {
        let event = match self.kind {
            1 | 6 => Some(Event::On { pitch: self.pitch as u8, velocity: self.value, id: self.id, bends: self.kind == 6 }),
            5 => Some(Event::Bend { id: self.id, by: self.value, gain: 1.0 }),
            2 => Some(Event::Off { pitch: self.pitch as u8, id: self.id }),
            3 => Some(Event::Param { id: self.id, value: self.value }),
            4 => Some(Event::AllOff),
            _ => None,
        };
        (self.offset, event)
    }
    pub fn offset(&self) -> u32 {
        self.offset
    }
    pub fn now(mut self) -> Self {
        self.offset = 0;
        self
    }
}

/// One block on its way to the plugin and back. The side whose turn it is owns it.
#[repr(C)]
pub struct Exchange {
    /// Counts blocks asked for, and blocks finished.
    pub asked: AtomicU32,
    pub done: AtomicU32,
    pub frames: u32,
    pub playing: u32,
    pub beats_per_bar: u32,
    pub count: u32,
    pub bpm: f64,
    pub beat: f64,
    pub sample: i64,
    pub events: [Wire; EVENTS],
    pub sound: [[f32; BLOCK]; 2],
}

pub struct Link {
    memory: HANDLE,
    view: *mut Exchange,
    ask: HANDLE,
    answer: HANDLE,
}

// The handles may be used from any thread; access to the memory follows the turn counters.
unsafe impl Send for Link {}
unsafe impl Sync for Link {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

impl Link {
    pub fn create(name: &str) -> Option<Self> {
        let size = size_of::<Exchange>() as u32;
        unsafe {
            Self::new(
                CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, 0, size, wide(name).as_ptr()),
                CreateEventW(std::ptr::null(), 0, 0, wide(&format!("{name}-ask")).as_ptr()),
                CreateEventW(std::ptr::null(), 0, 0, wide(&format!("{name}-answer")).as_ptr()),
            )
        }
    }
    pub fn open(name: &str) -> Option<Self> {
        unsafe {
            Self::new(
                OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, wide(name).as_ptr()),
                OpenEventW(EVENT_ALL_ACCESS, 0, wide(&format!("{name}-ask")).as_ptr()),
                OpenEventW(EVENT_ALL_ACCESS, 0, wide(&format!("{name}-answer")).as_ptr()),
            )
        }
    }
    unsafe fn new(memory: HANDLE, ask: HANDLE, answer: HANDLE) -> Option<Self> {
        let view = if memory.is_null() { std::ptr::null_mut() } else { unsafe { MapViewOfFile(memory, FILE_MAP_ALL_ACCESS, 0, 0, size_of::<Exchange>()).Value } };
        let link = Self { memory, view: view as *mut Exchange, ask, answer };
        (!link.view.is_null() && !ask.is_null() && !answer.is_null()).then_some(link)
    }
    pub fn view(&self) -> *mut Exchange {
        self.view
    }
    /// Hands the block to the plugin. Returns its number.
    pub fn send(&self) -> u32 {
        unsafe {
            let n = (*self.view).asked.load(Relaxed).wrapping_add(1);
            (*self.view).asked.store(n, Release);
            SetEvent(self.ask);
            n
        }
    }
    pub fn finished(&self, n: u32) -> bool {
        unsafe { (*self.view).done.load(Acquire) == n }
    }
    /// Waits for block `n`, but no longer than `ms`, and not for a process that has ended.
    pub fn wait(&self, n: u32, ms: u32, process: HANDLE) -> bool {
        let start = std::time::Instant::now();
        while !self.finished(n) {
            let left = (ms as u64).saturating_sub(start.elapsed().as_millis() as u64);
            if left == 0 || unsafe { WaitForMultipleObjects(2, [self.answer, process].as_ptr(), 0, left as u32) } != WAIT_OBJECT_0 {
                return self.finished(n);
            }
        }
        true
    }
    /// The plugin's side: waits for the next block, or returns `None` after a while.
    pub fn next(&self) -> Option<u32> {
        unsafe {
            WaitForMultipleObjects(1, &self.ask, 0, 200);
            let n = (*self.view).asked.load(Acquire);
            (n != (*self.view).done.load(Relaxed)).then_some(n)
        }
    }
    pub fn finish(&self, n: u32) {
        unsafe {
            (*self.view).done.store(n, Release);
            SetEvent(self.answer);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        unsafe {
            if !self.view.is_null() {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view as *mut c_void });
            }
            for h in [self.memory, self.ask, self.answer] {
                if !h.is_null() {
                    CloseHandle(h);
                }
            }
        }
    }
}
