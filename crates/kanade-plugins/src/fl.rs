//! The instruments that come with FL Studio.
//!
//! They only run inside FL Studio, which can itself run as a VST2 plugin. Its settings are a project of its
//! own, and its preset files are written in the same way. So a preset is put into FL's empty project, and
//! FL plays it unseen. Without FL Studio on the computer, there is simply nothing to offer.

use std::path::{Path, PathBuf};

use std::sync::{Arc, LazyLock};

use kanade_core::{Error, PluginBlob, Result, fail};

/// Stands before a preset file in settings that are yet to be made into a project.
pub const GIVEN: &[u8; 4] = b"K2f1";

/// The numbers of FL Studio among VST2 plugins: with one output, and with many.
pub const NUMBERS: [i32; 2] = [0x464c_3031, 0x464c_3136];

/// Whether this plugin is FL Studio.
pub fn is(plugin: &kanade_core::PluginRef) -> bool {
    plugin.state.component.starts_with(GIVEN) || u32::from_str_radix(&plugin.class, 16).is_ok_and(|c| NUMBERS.contains(&(c as i32)))
}

/// FL Studio does not follow the host's sample rate: as a plugin too, it uses the one of its own sound settings.
pub fn rate() -> f64 {
    #[cfg(windows)]
    {
        use kanade_vst2::scan::{Hive, registry_number};
        let of = |v: u32| registry_number(Hive::User, &format!("Software\\Image-Line\\FL Studio {v}\\Devices\\Audio output"), "Sample rate");
        // The newest one that is there.
        if let Some(r) = (20..60).rev().find_map(of).filter(|r| (22_050..=192_000).contains(r)) { return r as f64 }
    }
    44_100.0
}

#[derive(Debug, Clone, PartialEq)]
pub struct Instrument {
    pub name: String,
    /// A preset with its first sound.
    pub start: PathBuf,
    /// Folders with further sounds.
    pub sounds: Vec<PathBuf>,
}

/// Where FL Studio is.
#[derive(Debug, Clone)]
pub struct Place {
    /// FL Studio as a plugin.
    pub plugin: PathBuf,
    pub program: PathBuf,
    /// The user's own files for FL Studio.
    pub own: Option<PathBuf>,
}

/// Controls and helpers that make no sound of their own, things that need another service, samplers that are empty until they
/// are given a recording (Kanade has its own), and two that stay silent in here.
const SILENT: [&str; 17] = [
    "Dashboard", "Fruity Dance", "Fruity Envelope Controller", "Fruity Keyboard Controller", "Fruity Video Player", "Fruity Voltage Controller", "Fruity Wrapper",
    "MIDI Out", "ReWired", "FL Studio Mobile", "Fruity Slicer", "Wave Traveller", "DirectWave", "Slicex", "Fruity Granulizer", "Wasp", "Wasp XT",
];

/// The folder of FL Studio, if it is installed. `KANADE_FL` names another one, or none, for tests.
pub fn program() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("KANADE_FL") { return Some(PathBuf::from(p)).filter(|p| p.is_dir()) }
    #[cfg(windows)]
    return kanade_vst2::scan::registry(kanade_vst2::scan::Hive::Machine, PATHS, "FL Studio")?.parent().map(Path::to_owned).filter(|p| p.is_dir());
    #[cfg(not(windows))]
    None
}

/// The recordings that come with FL Studio, in folders such as Drums and Vocals. Looked for once.
pub fn recordings() -> Option<&'static Path> {
    static HERE: LazyLock<Option<PathBuf>> = LazyLock::new(|| program().map(|p| p.join("Data/Patches/Packs")).filter(|p| p.is_dir()));
    HERE.as_deref()
}

#[cfg(windows)]
const PATHS: &str = "SOFTWARE\\Image-Line\\Shared\\Paths";

impl Place {
    /// The FL Studio of this computer, if it is there together with its plugin.
    pub fn find() -> Option<Self> {
        #[cfg(windows)]
        {
            use kanade_vst2::scan::{Hive, registry, standard_folders};
            let program = program()?;
            let name = "FL Studio VSTi.dll";
            let plugin = standard_folders().into_iter().map(|f| f.join(name)).chain([program.join("System/Plugin/VSTi/x64").join(name)]).find(|p| p.is_file())?;
            let own = registry(Hive::User, PATHS, "Shared data").map(|p| p.join("FL Studio"));
            Some(Self { plugin, program, own })
        }
        #[cfg(not(windows))]
        None
    }

    pub fn instruments(&self) -> Vec<Instrument> {
        let folder = |p: PathBuf| Some(p).filter(|p| p.is_dir());
        let mut starts = vec![];
        for f in [Some(self.program.join("Data/Patches/Plugin database/Generators")), self.own.as_ref().map(|o| o.join("Presets/Plugin database/Generators"))].into_iter().flatten() { presets(&f, &mut starts) }
        let mut out: Vec<Instrument> = inside(&self.program.join("Plugins/Fruity/Generators"))
            .into_iter()
            .filter(|p| p.is_dir())
            .filter_map(|p| {
                let name = p.file_name()?.to_string_lossy().into_owned();
                if SILENT.contains(&name.as_str()) { return None }
                let sounds: Vec<PathBuf> = [Some(self.program.join("Data/Patches/Plugin presets/Generators")), self.own.as_ref().map(|o| o.join("Presets/Plugin presets/Generators"))]
                    .into_iter().flatten().filter_map(|f| folder(f.join(&name))).collect();
                let same = |f: &Path| f.file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(&name));
                // Patcher is empty by itself.
                let start = starts.iter().find(|f| same(f) && name != "Patcher").cloned().or_else(|| {
                    let mut l = vec![];
                    sounds.iter().for_each(|f| presets(f, &mut l));
                    l.iter().find(|f| f.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("default"))).or(l.first()).cloned()
                })?;
                Some(Instrument { name, start, sounds })
            })
            .collect();
        out.sort_by_key(|i| i.name.to_lowercase());
        out
    }
}

/// The settings that make a plugin of FL Studio play this preset file. The song keeps the preset itself.
pub fn preset(file: &Path) -> Result<Arc<PluginBlob>> {
    let raw = std::fs::read(file).map_err(|e| Error(format!("{}: {e}", file.display())))?;
    // Tells at once when it cannot work.
    sound(&raw)?;
    Ok(Arc::new(PluginBlob { component: GIVEN.iter().copied().chain(raw).collect(), controller: vec![] }))
}

impl Instrument {
    /// All its sounds, by names such as "Pads/Warm", with their files.
    pub fn all(&self) -> Vec<(String, PathBuf)> {
        let mut out: Vec<(String, PathBuf)> = self.sounds.iter().flat_map(|root| {
            let mut l = vec![];
            presets(root, &mut l);
            l.into_iter().map(move |f| (f.strip_prefix(root).unwrap_or(&f).with_extension("").to_string_lossy().replace('\\', "/"), f))
        }).collect();
        out.sort_by_key(|x| x.0.to_lowercase());
        out
    }
}

fn inside(folder: &Path) -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    l.sort();
    l
}

fn presets(folder: &Path, out: &mut Vec<PathBuf>) {
    for p in inside(folder) {
        if p.is_dir() {
            // Those only play with a subscription.
            if p.file_name().is_none_or(|n| n != "FL Cloud") { presets(&p, out) }
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("fst")) {
            out.push(p)
        }
    }
}

// --- the files

struct Entry {
    id: u8,
    data: Vec<u8>,
}

const CHANNEL: u8 = 64;
const CHANNEL_KIND: u8 = 21;
const FLAG: u8 = 41;
const COLOR: u8 = 128;
const ICON: u8 = 155;
const VERSION: u8 = 199;
const PLUGIN: u8 = 201;
const NAME: u8 = 203;
const WINDOW: u8 = 212;
const SETTINGS: u8 = 213;
/// What belongs to the instrument of a channel, in the order FL Studio writes it.
const PARTS: [u8; 6] = [PLUGIN, WINDOW, NAME, ICON, COLOR, SETTINGS];

fn split(raw: &[u8]) -> Result<(&[u8], Vec<Entry>)> {
    fn read(raw: &[u8]) -> Option<(&[u8], Vec<Entry>)> {
        let u32_at = |i: usize| Some(u32::from_le_bytes(raw.get(i..i + 4)?.try_into().ok()?) as usize);
        if raw.get(..4)? != b"FLhd" { return None }
        let mut at = 8usize.checked_add(u32_at(4)?)?;
        let head = raw.get(8..at)?;
        if raw.get(at..at + 4)? != b"FLdt" { return None }
        let end = (at + 8).checked_add(u32_at(at + 4)?)?;
        let raw = raw.get(..end)?;
        at += 8;
        let mut list = vec![];
        while at < end {
            let id = raw[at];
            at += 1;
            let n = match id {
                0..64 => 1,
                64..128 => 2,
                128..192 => 4,
                _ => {
                    let (mut n, mut shift) = (0usize, 0);
                    loop {
                        let b = *raw.get(at)?;
                        at += 1;
                        n |= ((b & 127) as usize) << shift;
                        shift += 7;
                        if b < 128 { break n }
                        if shift > 28 { return None }
                    }
                }
            };
            list.push(Entry { id, data: raw.get(at..at.checked_add(n)?)?.to_vec() });
            at += n;
        }
        Some((head, list))
    }
    read(raw).ok_or_else(|| Error("This is no FL Studio file, or it is damaged".into()))
}

fn join(head: &[u8], list: &[Entry]) -> Vec<u8> {
    let mut body = vec![];
    for e in list {
        body.push(e.id);
        if e.id >= 192 {
            let mut n = e.data.len();
            while n >= 128 {
                body.push((n & 127) as u8 | 128);
                n >>= 7;
            }
            body.push(n as u8);
        }
        body.extend(&e.data);
    }
    let mut out = b"FLhd".to_vec();
    out.extend((head.len() as u32).to_le_bytes());
    out.extend(head);
    out.extend(b"FLdt");
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

/// The parts of a preset file that make its sound.
fn sound(raw: &[u8]) -> Result<Vec<Entry>> {
    let (_, list) = split(raw)?;
    // Since version 11.5, text is written in two bytes for each letter.
    let version = list.iter().find(|e| e.id == VERSION).map(|e| String::from_utf8_lossy(&e.data).into_owned()).unwrap_or_default();
    let mut numbers = version.split('.').map(|n| n.trim_matches('\0').parse::<u32>().unwrap_or(0));
    let new = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)) >= (11, 5);
    let mut out: Vec<Entry> = list.into_iter().filter(|e| PARTS.contains(&e.id)).collect();
    for e in out.iter_mut().filter(|_| !new) {
        match e.id {
            PLUGIN | NAME => e.data = e.data.iter().take_while(|b| **b != 0).chain(&[0]).flat_map(|b| (*b as u16).to_le_bytes()).collect(),
            // Old files have leftovers there.
            WINDOW => e.data.iter_mut().skip(20).for_each(|b| *b = 0),
            _ => {}
        }
    }
    let named = out.iter().any(|e| e.id == PLUGIN && e.data.iter().any(|b| *b != 0));
    if !named || out.iter().find(|e| e.id == WINDOW).is_none_or(|e| e.data.len() != 52) {
        return fail("This preset holds no FL Studio instrument that Kanade can use");
    }
    Ok(out)
}

/// Settings of FL Studio as a plugin, with the first channel of their project playing `preset`.
pub fn fit(settings: &[u8], preset: &[u8]) -> Result<Vec<u8>> {
    let at = settings.windows(4).position(|w| w == b"FLhd").ok_or_else(|| Error("FL Studio's settings look different than expected".into()))?;
    let (head, mut list) = split(&settings[at..])?;
    let start = list.iter().position(|e| e.id == CHANNEL).ok_or_else(|| Error("FL Studio's project is without a channel".into()))?;
    let end = (start + 1..list.len()).find(|i| ![CHANNEL_KIND, FLAG].contains(&list[*i].id) && !PARTS.contains(&list[*i].id)).unwrap_or(list.len());
    let mut new = sound(preset)?;
    let state = new.iter().position(|e| e.id == SETTINGS).map(|i| new.remove(i));
    new.sort_by_key(|e| PARTS.iter().position(|p| *p == e.id));
    new.dedup_by_key(|e| e.id);
    let old = list.splice(start..end, []).collect::<Vec<_>>();
    let (mut block, mut new) = (vec![], Some(new));
    for mut e in old {
        match e.id {
            // 2 is an instrument.
            CHANNEL_KIND => { e.data = vec![2]; block.push(e) }
            id if PARTS.contains(&id) => block.extend(new.take().into_iter().flatten()),
            _ => block.push(e),
        }
    }
    block.extend(new.into_iter().flatten());
    block.extend(state);
    list.splice(start..start, block);
    let mut out = settings[..at].to_vec();
    out.extend(join(head, &list));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: u8, data: &[u8]) -> Entry { Entry { id, data: data.to_vec() } }
    fn wide(s: &str) -> Vec<u8> { s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() }

    #[test]
    fn a_preset_takes_the_place_of_the_first_channel() {
        let project = join(&[0, 0, 1, 0, 96, 0], &[
            e(VERSION, b"24.1.1.4285\0"), e(CHANNEL, &[0, 0]), e(CHANNEL_KIND, &[0]), e(PLUGIN, &[0, 0]), e(WINDOW, &[1; 52]), e(NAME, &wide("Sampler")), e(COLOR, &[1, 2, 3, 0]), e(FLAG, &[0]),
            e(0, &[1]), e(CHANNEL, &[1, 0]), e(CHANNEL_KIND, &[0]), e(236, &[7; 300]),
        ]);
        let settings = [&[250, 255, 0][..], &project].concat();
        for old in [false, true] {
            let text = |s: &str| if old { format!("{s}\0").into_bytes() } else { wide(s) };
            let preset = join(&[], &[e(VERSION, if old { b"9.1.0\0" } else { b"20.8.3\0" }), e(17, &[4]), e(PLUGIN, &text("Sytrus")), e(NAME, &text("Harp")), e(WINDOW, &[9; 52]), e(SETTINGS, &[5; 200])]);
            let made = fit(&settings, &preset).unwrap();
            assert_eq!(made[..3], [250, 255, 0]);
            let (head, list) = split(&made[3..]).unwrap();
            assert_eq!(head, [0, 0, 1, 0, 96, 0]);
            assert_eq!(list.iter().map(|e| e.id).collect::<Vec<_>>(), [VERSION, CHANNEL, CHANNEL_KIND, PLUGIN, WINDOW, NAME, FLAG, SETTINGS, 0, CHANNEL, CHANNEL_KIND, 236]);
            assert_eq!((&list[2].data[..], &list[3].data, &list[7].data[..], &list[10].data[..], list[11].data.len()), (&[2][..], &wide("Sytrus"), &[5; 200][..], &[0][..], 300));
            assert_eq!(list[4].data[20..].iter().all(|b| *b == 0), old);
        }
        assert!(fit(&settings, b"something else").is_err());
        assert!(fit(b"no project", &project).is_err());
        assert!(fit(&settings, &join(&[], &[e(PLUGIN, &[0, 0])])).is_err());
        // Cut anywhere, a file is refused and nothing breaks.
        (0..project.len()).for_each(|n| assert!(split(&project[..n]).is_err()));
    }
}
