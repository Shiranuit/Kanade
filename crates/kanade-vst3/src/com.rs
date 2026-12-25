//! The objects a VST3 plugin expects its host to provide.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_void};
use std::sync::Mutex;

use vst3::Steinberg::Vst::*;
use vst3::Steinberg::Vst::IAttributeList_::AttrID;
use vst3::Steinberg::*;
use vst3::{Class, ComWrapper, Interface};

/// Copies text into a fixed UTF-16 buffer, always ending with a zero.
pub fn write_utf16(text: &str, out: &mut [TChar]) {
    let Some(last) = out.len().checked_sub(1) else { return };
    let mut n = 0;
    for (slot, unit) in out[..last].iter_mut().zip(text.encode_utf16()) {
        *slot = unit as TChar;
        n += 1;
    }
    out[n] = 0;
}

pub fn read_utf16(text: &[TChar]) -> String {
    let units: Vec<u16> = text.iter().copied().take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&units)
}

pub fn read_char8(text: &[char8]) -> String {
    let bytes: Vec<u8> = text.iter().map(|&c| c as u8).take_while(|&c| c != 0).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

// ---------------------------------------------------------------- memory stream

/// A growable block of memory that plugins read their state from and write it to.
#[derive(Default)]
pub struct MemoryStream {
    data: RefCell<Vec<u8>>,
    at: Cell<usize>,
}

impl MemoryStream {
    pub fn new(data: Vec<u8>) -> Self {
        Self { data: RefCell::new(data), at: Cell::new(0) }
    }
    pub fn take(&self) -> Vec<u8> {
        self.at.set(0);
        self.data.take()
    }
}

impl Class for MemoryStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for MemoryStream {
    unsafe fn read(&self, buffer: *mut c_void, count: int32, done: *mut int32) -> tresult {
        if buffer.is_null() || count < 0 {
            return kInvalidArgument;
        }
        let data = self.data.borrow();
        let start = self.at.get().min(data.len());
        let n = (count as usize).min(data.len() - start);
        unsafe {
            std::ptr::copy_nonoverlapping(data[start..].as_ptr(), buffer as *mut u8, n);
            if !done.is_null() {
                *done = n as int32;
            }
        }
        self.at.set(start + n);
        kResultOk
    }

    unsafe fn write(&self, buffer: *mut c_void, count: int32, done: *mut int32) -> tresult {
        if buffer.is_null() || count < 0 {
            return kInvalidArgument;
        }
        let mut data = self.data.borrow_mut();
        let (start, n) = (self.at.get(), count as usize);
        if data.len() < start + n {
            data.resize(start + n, 0);
        }
        unsafe {
            std::ptr::copy_nonoverlapping(buffer as *const u8, data[start..].as_mut_ptr(), n);
            if !done.is_null() {
                *done = count;
            }
        }
        self.at.set(start + n);
        kResultOk
    }

    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let base = match mode {
            0 => 0,
            1 => self.at.get() as i64,
            2 => self.data.borrow().len() as i64,
            _ => return kInvalidArgument,
        };
        let Some(target) = base.checked_add(pos).filter(|t| *t >= 0) else { return kInvalidArgument };
        self.at.set(target as usize);
        if !result.is_null() {
            unsafe { *result = target };
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        if pos.is_null() {
            return kInvalidArgument;
        }
        unsafe { *pos = self.at.get() as i64 };
        kResultOk
    }
}

// ---------------------------------------------------------------- events and parameter changes

/// Notes for one block. The buffer is reused, so nothing is allocated while playing.
pub struct EventList {
    pub events: RefCell<Vec<Event>>,
}

impl EventList {
    pub fn new() -> Self {
        Self { events: RefCell::new(Vec::with_capacity(1024)) }
    }
}

impl Default for EventList {
    fn default() -> Self {
        Self::new()
    }
}

impl Class for EventList {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for EventList {
    unsafe fn getEventCount(&self) -> int32 {
        self.events.borrow().len() as int32
    }
    unsafe fn getEvent(&self, index: int32, e: *mut Event) -> tresult {
        match self.events.borrow().get(index as usize) {
            Some(event) if !e.is_null() => {
                unsafe { *e = *event };
                kResultOk
            }
            _ => kInvalidArgument,
        }
    }
    unsafe fn addEvent(&self, e: *mut Event) -> tresult {
        let mut events = self.events.borrow_mut();
        if e.is_null() || events.len() == events.capacity() {
            return kResultFalse;
        }
        events.push(unsafe { *e });
        kResultOk
    }
}

pub struct ParamQueue {
    id: Cell<ParamID>,
    points: RefCell<Vec<(int32, ParamValue)>>,
}

impl Class for ParamQueue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for ParamQueue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id.get()
    }
    unsafe fn getPointCount(&self) -> int32 {
        self.points.borrow().len() as int32
    }
    unsafe fn getPoint(&self, index: int32, offset: *mut int32, value: *mut ParamValue) -> tresult {
        match self.points.borrow().get(index as usize) {
            Some(&(o, v)) if !offset.is_null() && !value.is_null() => {
                unsafe {
                    *offset = o;
                    *value = v;
                }
                kResultOk
            }
            _ => kInvalidArgument,
        }
    }
    unsafe fn addPoint(&self, offset: int32, value: ParamValue, index: *mut int32) -> tresult {
        let mut points = self.points.borrow_mut();
        if points.len() == points.capacity() {
            return kResultFalse;
        }
        points.push((offset, value));
        if !index.is_null() {
            unsafe { *index = points.len() as int32 - 1 };
        }
        kResultOk
    }
}

/// Parameter movements for one block, from a pool made in advance.
pub struct ParamChanges {
    pool: Vec<ComWrapper<ParamQueue>>,
    used: Cell<usize>,
}

impl ParamChanges {
    pub fn new() -> Self {
        let pool = (0..256)
            .map(|_| ComWrapper::new(ParamQueue { id: Cell::new(0), points: RefCell::new(Vec::with_capacity(64)) }))
            .collect();
        Self { pool, used: Cell::new(0) }
    }
    pub fn clear(&self) {
        self.used.set(0);
    }
    fn queue(&self, id: ParamID) -> Option<usize> {
        let used = self.used.get();
        if let Some(i) = self.pool[..used].iter().position(|q| q.id.get() == id) {
            return Some(i);
        }
        let q = self.pool.get(used)?;
        q.id.set(id);
        q.points.borrow_mut().clear();
        self.used.set(used + 1);
        Some(used)
    }
    pub fn add(&self, id: ParamID, offset: i32, value: f64) {
        if let Some(i) = self.queue(id) {
            let mut points = self.pool[i].points.borrow_mut();
            if points.len() < points.capacity() {
                points.push((offset, value));
            }
        }
    }
}

impl Default for ParamChanges {
    fn default() -> Self {
        Self::new()
    }
}

impl Class for ParamChanges {
    type Interfaces = (IParameterChanges,);
}

impl IParameterChangesTrait for ParamChanges {
    unsafe fn getParameterCount(&self) -> int32 {
        self.used.get() as int32
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        match self.pool[..self.used.get()].get(index as usize) {
            Some(q) => q.as_com_ref::<IParamValueQueue>().map_or(std::ptr::null_mut(), |r| r.as_ptr()),
            None => std::ptr::null_mut(),
        }
    }
    unsafe fn addParameterData(&self, id: *const ParamID, index: *mut int32) -> *mut IParamValueQueue {
        if id.is_null() {
            return std::ptr::null_mut();
        }
        let Some(i) = self.queue(unsafe { *id }) else { return std::ptr::null_mut() };
        if !index.is_null() {
            unsafe { *index = i as int32 };
        }
        self.pool[i].as_com_ref::<IParamValueQueue>().map_or(std::ptr::null_mut(), |r| r.as_ptr())
    }
}

// ---------------------------------------------------------------- messages between the two halves of a plugin

enum Attr {
    Int(i64),
    Float(f64),
    Text(Vec<TChar>),
    Bytes(Vec<u8>),
}

#[derive(Default)]
pub struct Attributes {
    map: RefCell<HashMap<CString, Attr>>,
}

impl Attributes {
    fn set(&self, id: AttrID, value: Attr) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        self.map.borrow_mut().insert(unsafe { CStr::from_ptr(id) }.to_owned(), value);
        kResultOk
    }
    fn get(&self, id: AttrID, read: impl FnOnce(&Attr) -> bool) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        match self.map.borrow().get(unsafe { CStr::from_ptr(id) }) {
            Some(v) if read(v) => kResultOk,
            _ => kResultFalse,
        }
    }
}

impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}

impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: AttrID, value: int64) -> tresult {
        self.set(id, Attr::Int(value))
    }
    unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
        self.get(id, |a| if let Attr::Int(v) = a { unsafe { *value = *v }; true } else { false })
    }
    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        self.set(id, Attr::Float(value))
    }
    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        self.get(id, |a| if let Attr::Float(v) = a { unsafe { *value = *v }; true } else { false })
    }
    unsafe fn setString(&self, id: AttrID, string: *const TChar) -> tresult {
        if string.is_null() {
            return kInvalidArgument;
        }
        let mut text = Vec::new();
        let mut p = string;
        unsafe {
            while *p != 0 {
                text.push(*p);
                p = p.add(1);
            }
        }
        text.push(0);
        self.set(id, Attr::Text(text))
    }
    unsafe fn getString(&self, id: AttrID, string: *mut TChar, size: uint32) -> tresult {
        self.get(id, |a| {
            let Attr::Text(t) = a else { return false };
            let room = size as usize / 2;
            if room == 0 {
                return false;
            }
            let n = t.len().min(room);
            unsafe {
                std::ptr::copy_nonoverlapping(t.as_ptr(), string, n);
                *string.add(n - 1) = 0;
            }
            true
        })
    }
    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, size: uint32) -> tresult {
        if data.is_null() && size > 0 {
            return kInvalidArgument;
        }
        let bytes = if size == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) }.to_vec() };
        self.set(id, Attr::Bytes(bytes))
    }
    unsafe fn getBinary(&self, id: AttrID, data: *mut *const c_void, size: *mut uint32) -> tresult {
        self.get(id, |a| {
            let Attr::Bytes(b) = a else { return false };
            unsafe {
                *data = b.as_ptr() as *const c_void;
                *size = b.len() as uint32;
            }
            true
        })
    }
}

pub struct Message {
    id: RefCell<CString>,
    attributes: ComWrapper<Attributes>,
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.borrow().as_ptr()
    }
    unsafe fn setMessageID(&self, id: FIDString) {
        if !id.is_null() {
            *self.id.borrow_mut() = unsafe { CStr::from_ptr(id) }.to_owned();
        }
    }
    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        self.attributes.as_com_ref::<IAttributeList>().map_or(std::ptr::null_mut(), |r| r.as_ptr())
    }
}

// ---------------------------------------------------------------- the host itself

pub struct HostApp;

impl Class for HostApp {
    type Interfaces = (IHostApplication,);
}

impl IHostApplicationTrait for HostApp {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        if name.is_null() {
            return kInvalidArgument;
        }
        write_utf16("Kanade", unsafe { &mut *name });
        kResultOk
    }

    unsafe fn createInstance(&self, cid: *mut TUID, _iid: *mut TUID, obj: *mut *mut c_void) -> tresult {
        if cid.is_null() || obj.is_null() {
            return kInvalidArgument;
        }
        let wanted = unsafe { *(cid as *const [u8; 16]) };
        let made = if wanted == IMessage::IID {
            let message = Message { id: RefCell::default(), attributes: ComWrapper::new(Attributes::default()) };
            ComWrapper::new(message).to_com_ptr::<IMessage>().map(|p| p.into_raw() as *mut c_void)
        } else if wanted == IAttributeList::IID {
            ComWrapper::new(Attributes::default()).to_com_ptr::<IAttributeList>().map(|p| p.into_raw() as *mut c_void)
        } else {
            None
        };
        match made {
            Some(p) => {
                unsafe { *obj = p };
                kResultOk
            }
            None => {
                unsafe { *obj = std::ptr::null_mut() };
                kNoInterface
            }
        }
    }
}

/// What the plugin told its host since the last look.
#[derive(Default)]
pub struct Feedback {
    /// Knobs the user turned in the plugin's own window.
    pub edits: Vec<(ParamID, f64)>,
    pub restart_flags: i32,
    pub dirty: bool,
}

#[derive(Default)]
pub struct Handler {
    pub feedback: Mutex<Feedback>,
}

impl Class for Handler {
    type Interfaces = (IComponentHandler, IComponentHandler2);
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
        kResultOk
    }
    unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
        if let Ok(mut f) = self.feedback.lock() {
            f.edits.push((id, value));
            f.dirty = true;
        }
        kResultOk
    }
    unsafe fn endEdit(&self, _id: ParamID) -> tresult {
        kResultOk
    }
    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        if let Ok(mut f) = self.feedback.lock() {
            f.restart_flags |= flags;
        }
        kResultOk
    }
}

impl IComponentHandler2Trait for Handler {
    unsafe fn setDirty(&self, state: TBool) -> tresult {
        if let Ok(mut f) = self.feedback.lock() {
            f.dirty |= state != 0;
        }
        kResultOk
    }
    unsafe fn requestOpenEditor(&self, _name: FIDString) -> tresult {
        kResultFalse
    }
    unsafe fn startGroupEdit(&self) -> tresult {
        kResultOk
    }
    unsafe fn finishGroupEdit(&self) -> tresult {
        kResultOk
    }
}
