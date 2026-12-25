use std::ffi::{CString, c_void};
use std::path::Path;
use std::sync::Arc;

use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{ComPtr, ComWrapper, Interface};

use crate::com::{EventList, Handler, HostApp, MemoryStream, ParamChanges, read_char8, read_utf16};
use crate::{Error, Result, fail};

#[derive(Debug, Clone)]
pub struct ClassInfo {
    pub id: [u8; 16],
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub instrument: bool,
}

type GetFactory = unsafe extern "system" fn() -> *mut IPluginFactory;
type DllHook = unsafe extern "system" fn() -> bool;

/// A loaded plugin file. It stays in memory until every plugin made from it is gone.
pub struct Module {
    factory: Option<ComPtr<IPluginFactory>>,
    library: libloading::Library,
}

impl Module {
    pub fn load(path: &Path) -> Result<Arc<Self>> {
        let file = crate::scan::binary(path);
        unsafe {
            let library = libloading::Library::new(&file).map_err(|e| Error(format!("Could not open {}: {e}", file.display())))?;
            if let Ok(init) = library.get::<DllHook>(b"InitDll\0") {
                if !init() {
                    return fail(format!("{} refused to start", file.display()));
                }
            }
            let get = library.get::<GetFactory>(b"GetPluginFactory\0").map_err(|_| Error(format!("{} is not a VST3 plugin", file.display())))?;
            let Some(factory) = ComPtr::from_raw(get()) else { return fail("The plugin has no factory") };
            Ok(Arc::new(Self { factory: Some(factory), library }))
        }
    }

    fn factory(&self) -> &ComPtr<IPluginFactory> {
        self.factory.as_ref().expect("factory lives as long as the module")
    }

    pub fn classes(&self) -> Vec<ClassInfo> {
        let factory = self.factory();
        let newer = factory.cast::<IPluginFactory2>();
        let mut out = Vec::new();
        unsafe {
            for i in 0..factory.countClasses() {
                let mut info: PClassInfo = std::mem::zeroed();
                if factory.getClassInfo(i, &mut info) != kResultOk || read_char8(&info.category) != "Audio Module Class" {
                    continue;
                }
                let mut class = ClassInfo { id: info.cid.map(|b| b as u8), name: read_char8(&info.name), vendor: String::new(), version: String::new(), instrument: false };
                let mut more: PClassInfo2 = std::mem::zeroed();
                if newer.as_ref().is_some_and(|f| f.getClassInfo2(i, &mut more) == kResultOk) {
                    class.vendor = read_char8(&more.vendor);
                    class.version = read_char8(&more.version);
                    class.instrument = read_char8(&more.subCategories).contains("Instrument");
                }
                out.push(class);
            }
        }
        out
    }

    fn create<I: Interface>(&self, id: &[u8; 16]) -> Option<ComPtr<I>> {
        let mut obj: *mut c_void = std::ptr::null_mut();
        unsafe {
            let ok = self.factory().createInstance(id.as_ptr() as FIDString, I::IID.as_ptr() as FIDString, &mut obj);
            if ok == kResultOk { ComPtr::from_raw(obj as *mut I) } else { None }
        }
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        self.factory = None;
        unsafe {
            if let Ok(exit) = self.library.get::<DllHook>(b"ExitDll\0") {
                exit();
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Param {
    pub id: u32,
    pub name: String,
    pub units: String,
    pub default: f64,
    pub steps: i32,
    pub automatable: bool,
    pub read_only: bool,
}

/// Everything needed to bring a plugin back exactly as it was.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginState {
    pub component: Vec<u8>,
    pub controller: Vec<u8>,
}

pub struct Plugin {
    // Dropped in this order: the module must go last.
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    controller: Option<ComPtr<IEditController>>,
    split: bool,
    pub handler: ComWrapper<Handler>,
    _host: ComWrapper<HostApp>,
    pub info: ClassInfo,
    active: bool,
    _module: Arc<Module>,
}

impl Plugin {
    pub fn new(module: &Arc<Module>, class: &ClassInfo) -> Result<Self> {
        let host = ComWrapper::new(HostApp);
        let context = host.to_com_ptr::<FUnknown>().ok_or(Error("host context".into()))?;
        let handler = ComWrapper::new(Handler::default());
        unsafe {
            if let Some(f) = module.factory().cast::<IPluginFactory3>() {
                f.setHostContext(context.as_ptr());
            }
            let Some(component) = module.create::<IComponent>(&class.id) else { return fail(format!("{} could not be created", class.name)) };
            if component.initialize(context.as_ptr()) != kResultOk {
                return fail(format!("{} could not start", class.name));
            }
            let Some(processor) = component.cast::<IAudioProcessor>() else { return fail(format!("{} does not process audio", class.name)) };
            let (mut controller, mut split) = (component.cast::<IEditController>(), false);
            if controller.is_none() {
                let mut id: TUID = [0; 16];
                if component.getControllerClassId(&mut id) == kResultOk {
                    controller = module.create::<IEditController>(&id.map(|b| b as u8));
                    if let Some(c) = &controller {
                        split = true;
                        if c.initialize(context.as_ptr()) != kResultOk {
                            return fail(format!("{} could not start its controls", class.name));
                        }
                    }
                }
            }
            let plugin = Self { component, processor, controller, split, handler, _host: host, info: class.clone(), active: false, _module: module.clone() };
            if let Some(c) = &plugin.controller {
                if let Some(h) = plugin.handler.to_com_ptr::<IComponentHandler>() {
                    c.setComponentHandler(h.as_ptr());
                }
                if plugin.split {
                    if let (Some(a), Some(b)) = (plugin.component.cast::<IConnectionPoint>(), c.cast::<IConnectionPoint>()) {
                        a.connect(b.as_ptr());
                        b.connect(a.as_ptr());
                    }
                    let stream = ComWrapper::new(MemoryStream::default());
                    if let Some(s) = stream.to_com_ptr::<IBStream>() {
                        if plugin.component.getState(s.as_ptr()) == kResultOk {
                            s.seek(0, 0, std::ptr::null_mut());
                            c.setComponentState(s.as_ptr());
                        }
                    }
                }
            }
            Ok(plugin)
        }
    }

    pub fn controller(&self) -> Option<&ComPtr<IEditController>> {
        self.controller.as_ref()
    }

    /// Prepares the plugin and returns the part that runs on the audio thread.
    pub fn activate(&mut self, sample_rate: f64, max_block: usize, offline: bool) -> Result<Processor> {
        self.deactivate();
        unsafe {
            let audio = MediaTypes_::kAudio as MediaType;
            let event = MediaTypes_::kEvent as MediaType;
            let (input, output) = (BusDirections_::kInput as BusDirection, BusDirections_::kOutput as BusDirection);
            let ins = self.component.getBusCount(audio, input);
            let outs = self.component.getBusCount(audio, output);
            let mut wanted_in = vec![3 as SpeakerArrangement; ins.max(0) as usize];
            let mut wanted_out = vec![3 as SpeakerArrangement; outs.max(0) as usize];
            self.processor.setBusArrangements(wanted_in.as_mut_ptr(), ins, wanted_out.as_mut_ptr(), outs);
            let mut setup = ProcessSetup {
                processMode: if offline { 2 } else { 0 },
                symbolicSampleSize: 0,
                maxSamplesPerBlock: max_block as int32,
                sampleRate: sample_rate,
            };
            if self.processor.setupProcessing(&mut setup) != kResultOk {
                return fail(format!("{} does not accept {sample_rate} Hz", self.info.name));
            }
            let channels = |dir, count| -> Vec<usize> {
                (0..count)
                    .map(|i| {
                        let mut bus: BusInfo = std::mem::zeroed();
                        let ok = self.component.getBusInfo(audio, dir, i, &mut bus) == kResultOk;
                        if ok { bus.channelCount.max(0) as usize } else { 0 }
                    })
                    .collect()
            };
            let (in_channels, out_channels) = (channels(input, ins), channels(output, outs));
            // Only the main buses are used; extra outputs stay switched off.
            for i in 0..ins {
                self.component.activateBus(audio, input, i, (i == 0) as TBool);
            }
            for i in 0..outs {
                self.component.activateBus(audio, output, i, (i == 0) as TBool);
            }
            if self.component.getBusCount(event, input) > 0 {
                self.component.activateBus(event, input, 0, 1);
            }
            if self.component.setActive(1) != kResultOk {
                return fail(format!("{} could not be switched on", self.info.name));
            }
            self.active = true;
            self.processor.setProcessing(1);
            Ok(Processor::new(self.processor.clone(), in_channels, out_channels, sample_rate, max_block, offline, self.latency()))
        }
    }

    pub fn deactivate(&mut self) {
        if self.active {
            unsafe {
                self.processor.setProcessing(0);
                self.component.setActive(0);
            }
            self.active = false;
        }
    }

    pub fn latency(&self) -> u32 {
        unsafe { self.processor.getLatencySamples() }
    }

    pub fn params(&self) -> Vec<Param> {
        let Some(c) = &self.controller else { return Vec::new() };
        unsafe {
            (0..c.getParameterCount())
                .filter_map(|i| {
                    let mut p: ParameterInfo = std::mem::zeroed();
                    (c.getParameterInfo(i, &mut p) == kResultOk).then(|| Param {
                        id: p.id,
                        name: read_utf16(&p.title),
                        units: read_utf16(&p.units),
                        default: p.defaultNormalizedValue,
                        steps: p.stepCount,
                        automatable: p.flags & 1 != 0,
                        read_only: p.flags & 2 != 0,
                    })
                })
                .collect()
        }
    }

    /// Value between 0 and 1, and the text the plugin shows for it.
    pub fn param(&self, id: u32) -> Option<(f64, String)> {
        let c = self.controller.as_ref()?;
        unsafe {
            let value = c.getParamNormalized(id);
            let mut text: String128 = [0; 128];
            c.getParamStringByValue(id, value, &mut text);
            Some((value, read_utf16(&text)))
        }
    }

    /// Moves the knob shown to the user. The audio side hears it through [`Processor::set_param`].
    pub fn set_param(&self, id: u32, value: f64) {
        if let Some(c) = &self.controller {
            unsafe { c.setParamNormalized(id, value.clamp(0.0, 1.0)) };
        }
    }

    /// The parameter a MIDI controller moves (128 = pressure, 129 = pitch bend).
    pub fn midi_controller(&self, controller: i16) -> Option<u32> {
        let map = self.controller.as_ref()?.cast::<IMidiMapping>()?;
        let mut id = 0;
        unsafe { (map.getMidiControllerAssignment(0, 0, controller, &mut id) == kResultOk).then_some(id) }
    }

    pub fn state(&self) -> PluginState {
        let read = |get: &dyn Fn(*mut IBStream) -> tresult| {
            let stream = ComWrapper::new(MemoryStream::default());
            match stream.to_com_ptr::<IBStream>() {
                Some(s) if get(s.as_ptr()) == kResultOk => stream.take(),
                _ => Vec::new(),
            }
        };
        PluginState {
            component: read(&|s| unsafe { self.component.getState(s) }),
            controller: self.controller.as_ref().filter(|_| self.split).map_or(Vec::new(), |c| read(&|s| unsafe { c.getState(s) })),
        }
    }

    pub fn set_state(&self, state: &PluginState) -> Result<()> {
        let give = |data: &[u8], set: &dyn Fn(*mut IBStream) -> tresult| {
            let stream = ComWrapper::new(MemoryStream::new(data.to_vec()));
            stream.to_com_ptr::<IBStream>().map_or(kResultFalse, |s| set(s.as_ptr()))
        };
        if state.component.is_empty() {
            return Ok(());
        }
        if give(&state.component, &|s| unsafe { self.component.setState(s) }) != kResultOk {
            return fail(format!("{} did not accept its saved settings", self.info.name));
        }
        if let Some(c) = self.controller.as_ref().filter(|_| self.split) {
            give(&state.component, &|s| unsafe { c.setComponentState(s) });
            if !state.controller.is_empty() {
                give(&state.controller, &|s| unsafe { c.setState(s) });
            }
        }
        Ok(())
    }

    pub fn create_view(&self) -> Option<ComPtr<IPlugView>> {
        let c = self.controller.as_ref()?;
        let kind = CString::new("editor").ok()?;
        unsafe { ComPtr::from_raw(c.createView(kind.as_ptr())) }
    }
}

impl Drop for Plugin {
    fn drop(&mut self) {
        self.deactivate();
        unsafe {
            if let Some(c) = &self.controller {
                if self.split {
                    if let (Some(a), Some(b)) = (self.component.cast::<IConnectionPoint>(), c.cast::<IConnectionPoint>()) {
                        a.disconnect(b.as_ptr());
                        b.disconnect(a.as_ptr());
                    }
                }
                c.setComponentHandler(std::ptr::null_mut());
                if self.split {
                    c.terminate();
                }
            }
            self.component.terminate();
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Transport {
    pub playing: bool,
    pub tempo: f64,
    /// Position in quarter notes.
    pub beat: f64,
    pub sample: i64,
    pub beats_per_bar: i32,
}

/// The half of a plugin that makes sound. Lives on the audio thread and never allocates there.
pub struct Processor {
    processor: ComPtr<IAudioProcessor>,
    events: ComWrapper<EventList>,
    changes: ComWrapper<ParamChanges>,
    out_changes: ComWrapper<ParamChanges>,
    in_store: Vec<Vec<Vec<f32>>>,
    out_store: Vec<Vec<Vec<f32>>>,
    in_ptrs: Vec<Vec<*mut f32>>,
    out_ptrs: Vec<Vec<*mut f32>>,
    in_buses: Vec<AudioBusBuffers>,
    out_buses: Vec<AudioBusBuffers>,
    sample_rate: f64,
    max_block: usize,
    mode: i32,
    pub latency: u32,
}

// Only one thread ever calls it at a time, which is what VST3 asks for.
unsafe impl Send for Processor {}

impl Processor {
    fn new(processor: ComPtr<IAudioProcessor>, ins: Vec<usize>, outs: Vec<usize>, sample_rate: f64, max_block: usize, offline: bool, latency: u32) -> Self {
        let store = |buses: &[usize]| -> Vec<Vec<Vec<f32>>> { buses.iter().map(|&n| vec![vec![0.0; max_block]; n]).collect() };
        let (mut in_store, mut out_store) = (store(&ins), store(&outs));
        let ptrs = |s: &mut Vec<Vec<Vec<f32>>>| -> Vec<Vec<*mut f32>> { s.iter_mut().map(|b| b.iter_mut().map(|c| c.as_mut_ptr()).collect()).collect() };
        let (mut in_ptrs, mut out_ptrs) = (ptrs(&mut in_store), ptrs(&mut out_store));
        let buses = |p: &mut Vec<Vec<*mut f32>>| -> Vec<AudioBusBuffers> {
            p.iter_mut()
                .map(|b| AudioBusBuffers { numChannels: b.len() as int32, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: b.as_mut_ptr() } })
                .collect()
        };
        let (in_buses, out_buses) = (buses(&mut in_ptrs), buses(&mut out_ptrs));
        Self {
            processor,
            events: ComWrapper::new(EventList::new()),
            changes: ComWrapper::new(ParamChanges::new()),
            out_changes: ComWrapper::new(ParamChanges::new()),
            in_store,
            out_store,
            in_ptrs,
            out_ptrs,
            in_buses,
            out_buses,
            sample_rate,
            max_block,
            mode: if offline { 2 } else { 0 },
            latency,
        }
    }

    fn push(&mut self, event: Event) {
        let mut events = self.events.events.borrow_mut();
        if events.len() < events.capacity() {
            events.push(event);
        }
    }

    /// `velocity` is 0..1; `offset` counts samples from the start of the next block.
    pub fn note_on(&mut self, offset: u32, pitch: u8, velocity: f32, id: i32) {
        self.push(Event {
            busIndex: 0,
            sampleOffset: offset as int32,
            ppqPosition: 0.0,
            flags: 0,
            r#type: 0,
            __field0: Event__type0 { noteOn: NoteOnEvent { channel: 0, pitch: pitch as i16, tuning: 0.0, velocity, length: 0, noteId: id } },
        });
    }

    pub fn note_off(&mut self, offset: u32, pitch: u8, id: i32) {
        self.push(Event {
            busIndex: 0,
            sampleOffset: offset as int32,
            ppqPosition: 0.0,
            flags: 0,
            r#type: 1,
            __field0: Event__type0 { noteOff: NoteOffEvent { channel: 0, pitch: pitch as i16, velocity: 0.0, noteId: id, tuning: 0.0 } },
        });
    }

    pub fn set_param(&mut self, offset: u32, id: u32, value: f64) {
        self.changes.add(id, offset as i32, value.clamp(0.0, 1.0));
    }

    /// Runs one block in place: `left`/`right` go in and come out changed (instruments ignore the input).
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], transport: &Transport) -> bool {
        let n = left.len().min(right.len());
        if n > self.max_block {
            return false;
        }
        if let Some(bus) = self.in_store.first_mut() {
            match bus.as_mut_slice() {
                [mono] => mono[..n].iter_mut().zip(left.iter().zip(right.iter())).for_each(|(m, (l, r))| *m = (l + r) * 0.5),
                [l, r, ..] => {
                    l[..n].copy_from_slice(&left[..n]);
                    r[..n].copy_from_slice(&right[..n]);
                }
                _ => {}
            }
        }
        for channel in self.out_store.iter_mut().flatten() {
            channel[..n].fill(0.0);
        }
        // Buffers are re-pointed every block: a plugin may have swapped the pointers.
        for (bus, ptrs) in self.in_store.iter_mut().zip(&mut self.in_ptrs).chain(self.out_store.iter_mut().zip(&mut self.out_ptrs)) {
            for (channel, p) in bus.iter_mut().zip(ptrs) {
                *p = channel.as_mut_ptr();
            }
        }
        for bus in self.in_buses.iter_mut().chain(&mut self.out_buses) {
            bus.silenceFlags = 0;
        }
        self.out_changes.clear();
        let ok = unsafe {
            let mut context: ProcessContext = std::mem::zeroed();
            // tempo, time signature, musical position and bar position are valid
            context.state = 1024 | 8192 | 512 | 2048 | if transport.playing { 2 } else { 0 };
            context.sampleRate = self.sample_rate;
            context.projectTimeSamples = transport.sample;
            context.projectTimeMusic = transport.beat;
            let bar = transport.beats_per_bar.max(1) as f64;
            context.barPositionMusic = (transport.beat / bar).floor() * bar;
            context.tempo = transport.tempo;
            context.timeSigNumerator = transport.beats_per_bar;
            context.timeSigDenominator = 4;
            let ptr = |r: Option<vst3::ComRef<'_, IParameterChanges>>| r.map_or(std::ptr::null_mut(), |r| r.as_ptr());
            let mut data = ProcessData {
                processMode: self.mode,
                symbolicSampleSize: 0,
                numSamples: n as int32,
                numInputs: self.in_buses.len() as int32,
                numOutputs: self.out_buses.len() as int32,
                inputs: self.in_buses.as_mut_ptr(),
                outputs: self.out_buses.as_mut_ptr(),
                inputParameterChanges: ptr(self.changes.as_com_ref()),
                outputParameterChanges: ptr(self.out_changes.as_com_ref()),
                inputEvents: self.events.as_com_ref::<IEventList>().map_or(std::ptr::null_mut(), |r| r.as_ptr()),
                outputEvents: std::ptr::null_mut(),
                processContext: &mut context,
            };
            self.processor.process(&mut data) == kResultOk
        };
        self.events.events.borrow_mut().clear();
        self.changes.clear();
        if let Some(bus) = self.out_store.first() {
            match bus.as_slice() {
                [mono] => {
                    left[..n].copy_from_slice(&mono[..n]);
                    right[..n].copy_from_slice(&mono[..n]);
                }
                [l, r, ..] => {
                    left[..n].copy_from_slice(&l[..n]);
                    right[..n].copy_from_slice(&r[..n]);
                }
                _ => {}
            }
        }
        // A misbehaving plugin must not poison the whole mix.
        for s in left[..n].iter_mut().chain(&mut right[..n]) {
            if !s.is_finite() {
                *s = 0.0;
            }
        }
        ok
    }
}
