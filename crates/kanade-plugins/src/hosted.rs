//! A plugin of either kind, VST3 or VST2, so that everything else need not care.

use std::path::Path;

use kanade_vst2 as v2;
use kanade_vst3::{self as v3, Param, PluginState, Transport, com::Feedback, editor::Face};

use crate::protocol::{Opened, hex};

type Result<T> = std::result::Result<T, String>;

pub enum Plugin {
    V3(v3::Plugin),
    /// With the sample rate of the song.
    V2(v2::Plugin, f64),
}

pub enum Processor {
    V3(v3::Processor),
    V2(v2::Processor),
    /// One that insists on a sample rate of its own.
    Own(v2::Rated),
}

/// The same call to whichever it is.
macro_rules! both {
    ($t:ident, $x:expr, $p:ident => $e:expr) => { match $x { $t::V3($p) => $e, $t::V2($p, ..) => $e } };
    (all $x:expr, $p:ident => $e:expr) => { match $x { Self::V3($p) => $e, Self::V2($p) => $e, Self::Own($p) => $e } };
}

impl Plugin {
    /// `class` chooses one of several in a file. Empty takes the first.
    pub fn open(path: &Path, class: &str) -> Result<Self> {
        const OTHER: &str = "This file does not contain that plugin";
        if v2::scan::is_file(path) {
            let id = if class.is_empty() { 0 } else { u32::from_str_radix(class, 16).map_err(|_| OTHER)? as i32 };
            let module = v2::Module::load(path).map_err(|e| e.0)?;
            return v2::Plugin::new(&module, id).map(|p| Self::V2(p, 0.0)).map_err(|e| e.0);
        }
        let module = v3::Module::load(path).map_err(|e| e.0)?;
        let classes = module.classes();
        let info = classes.iter().find(|c| hex(&c.id) == class).or(classes.first().filter(|_| class.is_empty())).ok_or(OTHER)?;
        v3::Plugin::new(&module, info).map(Self::V3).map_err(|e| e.0)
    }
    pub fn opened(&self) -> Opened {
        let (name, vendor, version, class, instrument) = match self {
            Self::V3(p) => (&p.info.name, &p.info.vendor, &p.info.version, hex(&p.info.id), p.info.instrument),
            Self::V2(p, _) => (&p.info.name, &p.info.vendor, &p.info.version, format!("{:08x}", p.info.id), p.info.instrument),
        };
        Opened { name: name.clone(), vendor: vendor.clone(), version: version.clone(), class, instrument, latency: self.latency() }
    }
    pub fn activate(&mut self, rate: f64, block: usize, offline: bool) -> Result<Processor> {
        match self {
            Self::V3(p) => p.activate(rate, block, offline).map(Processor::V3),
            Self::V2(p, song) => {
                *song = rate;
                let own = own_rate(p).unwrap_or(rate);
                if own == rate { p.activate(rate, block, offline).map(Processor::V2) } else {
                    p.activate(own, v2::rated::inner_block(own, rate, block), offline).map(|x| Processor::Own(v2::Rated::new(x, own, rate, block)))
                }
            }
        }
        .map_err(|e| e.0)
    }
    pub fn deactivate(&mut self) { both!(Self, self, p => p.deactivate()) }
    pub fn latency(&self) -> u32 {
        match self {
            Self::V3(p) => p.latency(),
            Self::V2(p, song) => match own_rate(p) {
                Some(own) if *song > 0.0 && own != *song => v2::rated::latency(own, *song, p.latency()),
                _ => p.latency(),
            },
        }
    }
    /// It says that it is ready while it still reads its sounds.
    pub fn loads_late(&self) -> bool { matches!(self, Self::V2(p, _) if crate::fl::NUMBERS.contains(&p.info.id)) }
    pub fn params(&self) -> Vec<Param> { both!(Self, self, p => p.params()) }
    pub fn param(&self, id: u32) -> Option<(f64, String)> { both!(Self, self, p => p.param(id)) }
    pub fn set_param(&self, id: u32, value: f64) { both!(Self, self, p => p.set_param(id, value)) }
    pub fn midi_controller(&self, n: i16) -> Option<u32> { both!(Self, self, p => p.midi_controller(n)) }
    pub fn state(&self) -> PluginState { both!(Self, self, p => p.state()) }
    pub fn set_state(&self, s: &PluginState) -> Result<()> {
        // A preset for an instrument of FL Studio, which still has to become a project of its own.
        if let (Self::V2(p, _), Some(preset)) = (self, s.component.strip_prefix(crate::fl::GIVEN)) {
            let component = crate::fl::fit(&p.state().component, preset).map_err(|e| e.0)?;
            return p.set_state(&PluginState { component, controller: vec![] }).map_err(|e| e.0);
        }
        both!(Self, self, p => p.set_state(s)).map_err(|e| e.0)
    }
    /// What it told us since the last look.
    pub fn feedback(&self) -> Feedback {
        match self {
            Self::V3(p) => std::mem::take(&mut *p.handler.feedback.lock().unwrap_or_else(|e| e.into_inner())),
            Self::V2(p, _) => p.feedback(),
        }
    }
    pub fn face(&self) -> Result<Box<dyn Face>> {
        match self {
            Self::V3(p) => p.face().map_err(|e| e.0),
            Self::V2(p, _) => Ok(Box::new(p.view().ok_or_else(|| format!("{} has no window", p.info.name))?)),
        }
    }
    /// VST2 plugins have one set of knobs for the window and the sound. VST3 plugins have two, and we carry
    /// news from one to the other.
    pub fn is_split(&self) -> bool { matches!(self, Self::V3(_)) }
}

/// The sample rate of a plugin that does not follow ours.
fn own_rate(p: &v2::Plugin) -> Option<f64> { crate::fl::NUMBERS.contains(&p.info.id).then(crate::fl::rate) }

impl Processor {
    pub fn note_on(&mut self, at: u32, pitch: u8, velocity: f32, id: i32) { both!(all self, p => p.note_on(at, pitch, velocity, id)) }
    pub fn note_off(&mut self, at: u32, pitch: u8, id: i32) { both!(all self, p => p.note_off(at, pitch, id)) }
    pub fn set_param(&mut self, at: u32, id: u32, value: f64) { both!(all self, p => p.set_param(at, id, value)) }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], t: &Transport) -> bool { both!(all self, p => p.process(l, r, t)) }
}
