//! What kind of thing each installed plugin is, found out without loading any.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use std::sync::Arc;

use kanade_core::{PluginBlob, PluginRef, Result};
use kanade_vst2::scan as older;
use kanade_vst3::scan;

use crate::fl;

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    pub path: PathBuf,
    /// `None` when nothing says so.
    pub instrument: Option<bool>,
    /// Such as "Synths" or "Reverb".
    pub group: &'static str,
    /// Settings it starts with. Empty for its own.
    pub given: Arc<PluginBlob>,
    /// Ready-made sounds that Kanade can choose from, by names such as "Pads/Warm".
    pub sounds: Arc<Vec<(String, PathBuf)>>,
}

impl Found {
    pub fn plugin(&self) -> PluginRef {
        let mut r = PluginRef::new(self.path.clone(), "", self.name.clone());
        r.state = self.given.clone();
        r
    }
    /// It with one of its `sounds`.
    pub fn with(&self, sound: &(String, PathBuf)) -> Result<PluginRef> {
        let raw = fl::preset(&sound.1)?;
        let mut r = self.plugin();
        r.state = raw;
        r.name = format!("{} ({})", self.name, sound.0.rsplit('/').next().unwrap_or_default());
        Ok(r)
    }
}

/// The group of instruments that run inside FL Studio.
pub const FL_STUDIO: &str = "FL Studio";

/// Installed plugins, also from folders of the user's own, by name. With `inside_fl` also the instruments that run inside FL Studio.
pub fn library(more: &[PathBuf], inside_fl: bool) -> Vec<Found> {
    let known = from_fl_studio();
    let mut out: Vec<Found> = everywhere(more)
        .into_iter()
        .map(|path| {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let kind = own_words(&path).or_else(|| known.get(&plain(&scan::binary(&path))).or_else(|| known.get(&plain(&path))).cloned()).unwrap_or_default();
            let (instrument, group) = sort(&name, &kind);
            Found { name, path, instrument, group, given: Default::default(), sounds: Default::default() }
        })
        .collect();
    if let Some(place) = fl::Place::find().filter(|_| inside_fl) {
        out.extend(place.instruments().into_iter().filter_map(|i| Some(Found { path: place.plugin.clone(), instrument: Some(true), group: FL_STUDIO, given: fl::preset(&i.start).ok()?, sounds: Arc::new(i.all()), name: i.name })));
    }
    out.sort_by_key(|x| x.name.to_lowercase());
    out
}

/// The files of all plugins. One that is there as VST3 and as VST2 is given only as VST3.
pub(crate) fn everywhere(more: &[PathBuf]) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = scan::standard_folders().iter().chain(more).flat_map(|f| scan::find(f)).collect();
    let name = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase().replace([' ', '_'], "").trim_end_matches("x64").to_owned();
    let newer: std::collections::HashSet<String> = paths.iter().map(|p| name(p)).collect();
    paths.extend(older::standard_folders().iter().chain(more).flat_map(|f| older::find(f)).filter(|p| !newer.contains(&name(p))));
    paths.sort();
    paths.dedup();
    paths
}

fn plain(p: &Path) -> String {
    p.to_string_lossy().to_lowercase().replace('/', "\\")
}

/// Newer plugins carry a description beside their code, in JSON with extra commas.
fn own_words(path: &Path) -> Option<String> {
    let text = ["Contents/moduleinfo.json", "Contents/Resources/moduleinfo.json"].iter().find_map(|f| std::fs::read_to_string(path.join(f)).ok())?;
    let list = text.split_once("\"Sub Categories\"")?.1.split_once('[')?.1.split_once(']')?.0;
    Some(list.split('"').skip(1).step_by(2).collect::<Vec<_>>().join("|"))
}

/// FL Studio keeps a note about every plugin it has scanned.
fn from_fl_studio() -> HashMap<String, String> {
    fn walk(folder: &Path, depth: usize, out: &mut HashMap<String, String>) {
        for path in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.is_dir() && depth < 4 {
                walk(&path, depth + 1, out);
            } else if path.extension().is_some_and(|e| e == "nfo")
                && let Ok(data) = std::fs::read(&path) {
                    let text = String::from_utf8_lossy(&data);
                    let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
                    if let (Some(file), Some(kind)) = (get("ps_file_filename_0="), get("ps_file_category_0=")) {
                        out.insert(plain(Path::new(file)), kind.to_owned());
                    }
                }
        }
    }
    let mut out = HashMap::new();
    if let Some(d) = documents() {
        walk(&d.join("Image-Line/FL Studio/Presets/Plugin database/Installed"), 0, &mut out);
    }
    out
}

#[cfg(windows)]
fn documents() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath}};
    unsafe {
        let mut text = std::ptr::null_mut();
        let ok = SHGetKnownFolderPath(&FOLDERID_Documents, 0, std::ptr::null_mut(), &mut text) == 0;
        let out = (ok && !text.is_null()).then(|| {
            let n = (0..).take_while(|i| *text.add(*i) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(text, n)).into()
        });
        CoTaskMemFree(text as *const _);
        out
    }
}

/// FL Studio is not looked for elsewhere.
#[cfg(not(windows))]
fn documents() -> Option<PathBuf> {
    None
}

/// `kind` is the plugin's own description, such as "Fx|Reverb". Many only say "Fx"; then the name helps.
fn sort(name: &str, kind: &str) -> (Option<bool>, &'static str) {
    let said = kind.to_lowercase();
    let instrument = if said.contains("instrument") { Some(true) } else if said.contains("fx") { Some(false) } else { name.to_lowercase().contains("vsti").then_some(true) };
    if instrument != Some(false) {
        let group = [("drum", "Drums"), ("sampler", "Samplers"), ("piano", "Pianos"), ("synth", "Synths")].iter().find(|x| said.contains(x.0)).map(|x| x.1);
        let n = name.to_lowercase();
        let group = group.or_else(|| [("kontakt", "Samplers"), ("reaktor", "Synths"), ("drum", "Drums")].iter().find(|x| n.contains(x.0)).map(|x| x.1));
        if instrument.is_some() || group == Some("Samplers") || group == Some("Synths") {
            return (Some(true), group.unwrap_or("Other instruments"));
        }
    }
    const WORDS: [(&str, &str); 45] = [
        ("master", "Mastering"), ("ozone", "Mastering"), ("equal", "EQ and filter"), ("|eq", "EQ and filter"), (" eq", "EQ and filter"), ("filter", "EQ and filter"), ("wah", "EQ and filter"),
        ("reverb", "Reverb and delay"), ("delay", "Reverb and delay"), ("echo", "Reverb and delay"), ("convol", "Reverb and delay"), ("space", "Reverb and delay"),
        ("dynamic", "Loudness"), ("comp", "Loudness"), ("limit", "Loudness"), ("press", "Loudness"), ("gate", "Loudness"), ("transient", "Loudness"), ("agc", "Loudness"), ("loudness", "Loudness"), ("punch", "Loudness"),
        ("distort", "Distortion"), ("satur", "Distortion"), ("wavesh", "Distortion"), ("crush", "Distortion"), ("combust", "Distortion"), ("rift", "Distortion"),
        ("modulat", "Movement"), ("chorus", "Movement"), ("flang", "Movement"), ("phas", "Movement"), ("tremolo", "Movement"), ("vibrato", "Movement"), ("rotary", "Movement"), ("autopan", "Movement"), ("ringmod", "Movement"), ("freqshift", "Movement"),
        ("pitch", "Pitch and voice"), ("tune", "Pitch and voice"), ("unison", "Pitch and voice"), ("vocal", "Pitch and voice"),
        ("analy", "Measuring"), ("oscillo", "Measuring"), ("stereo", "Stereo"), ("spatial", "Stereo"),
    ];
    // What the plugin says about itself counts more than its name.
    let find = |t: &str| WORDS.iter().find(|w| t.contains(w.0)).map(|w| w.1);
    let group = find(&said).or_else(|| find(&name.to_lowercase()));
    match (instrument, group) {
        (None, None) => (None, "Not sorted"),
        (_, g) => (Some(false), g.unwrap_or("Other effects")),
    }
}

#[cfg(test)]
mod tests {
    use super::sort;

    #[test]
    fn plugins_go_where_one_would_look() {
        assert_eq!(sort("Omnisphere", "Instrument|Synth"), (Some(true), "Synths"));
        assert_eq!(sort("Kontakt 8", "Instrument"), (Some(true), "Samplers"));
        assert_eq!(sort("Reaktor 6", ""), (Some(true), "Synths"));
        assert_eq!(sort("MEqualizer", "Fx"), (Some(false), "EQ and filter"));
        assert_eq!(sort("Ozone 11", ""), (Some(false), "Mastering"));
        assert_eq!(sort("Thing", "Fx|Reverb"), (Some(false), "Reverb and delay"));
        assert_eq!(sort("Thing", "Fx"), (Some(false), "Other effects"));
        assert_eq!(sort("Thing", ""), (None, "Not sorted"));
        assert_eq!(sort("Thing VSTi", ""), (Some(true), "Other instruments"));
    }
}
