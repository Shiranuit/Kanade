//! Who made the sounds in a song: what the user said, what lies beside the files, and a list of credits.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use kanade_core::origin::{Origin, read_font, read_licence};
use kanade_core::{Content, EffectKind, Error, Id, Instrument, Project, Result, Source, fail};
use serde::{Deserialize, Serialize};

use crate::{Studio, lock};

/// Files or a plugin of one origin, and which tracks use them.
#[derive(Debug, Clone, PartialEq)]
pub struct Sourced {
    /// Without folders, and what kind of thing it is.
    pub names: Vec<String>,
    pub what: What,
    pub folder: Option<PathBuf>,
    pub tracks: Vec<Id>,
    pub origin: Option<Origin>,
    /// The file this was read from, when nobody wrote it down.
    pub from: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    Recordings,
    SoundFont,
    Plugin,
}

/// What was said about a folder or file for all songs.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Everywhere {
    path: PathBuf,
    origin: Origin,
}

/// A text beside the sounds that may name their licence. The likeliest first.
fn texts(folder: &Path) -> Vec<PathBuf> {
    let rank = |p: &Path| -> Option<u8> {
        let stem = p.file_stem()?.to_string_lossy().to_lowercase();
        let ending = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !["", "txt", "md", "html", "htm", "rtf"].contains(&&*ending) || std::fs::metadata(p).ok()?.len() > 1 << 20 { return None }
        if ["licence", "license", "copying"].iter().any(|w| stem.contains(w)) { return Some(0) }
        ["copyright", "terms", "credits", "readme", "legal"].iter().any(|w| stem.contains(w)).then_some(1)
    };
    let mut l: Vec<(u8, PathBuf)> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).filter_map(|p| Some((rank(&p)?, p))).collect();
    l.sort();
    l.into_iter().map(|x| x.1).collect()
}

impl Studio {
    /// The recordings that come with FL Studio, unless the user does not want them.
    pub fn fl_recordings(&self) -> Option<&'static Path> {
        kanade_plugins::fl::recordings().filter(|_| self.settings.get().fl_samples)
    }
    /// Where the browser finds recordings: folders of the user's, and FL Studio's.
    pub fn sound_folders(&self) -> Vec<PathBuf> {
        let mut l = self.settings.get().folders;
        if let Some(f) = self.fl_recordings() && !l.iter().any(|x| x == f) { l.push(f.to_owned()) }
        l
    }
    /// Installed plugins, as the user wants them.
    pub fn plugins(&self) -> Vec<kanade_plugins::Found> {
        let x = self.settings.get();
        kanade_plugins::library(&x.plugin_folders, x.fl_instruments)
    }

    fn everywhere(&self) -> Vec<Everywhere> {
        std::fs::read(&self.origins).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }

    /// Looks for a licence beside a file and in the folders above, but not beyond the folder of sounds it lies in.
    fn licence_near(&self, folder: &Path) -> Option<(Origin, PathBuf)> {
        let roots = self.sound_folders();
        for (i, f) in folder.ancestors().take(12).enumerate() {
            // The top of a disk says nothing about a sound, and neither does the user's own folder.
            if f.parent().is_none_or(|p| p.parent().is_none() && i > 0) { return None }
            for t in texts(f) {
                let Ok(data) = std::fs::read(&t) else { continue };
                let text = String::from_utf8_lossy(&data);
                let found = read_licence(&text);
                let named = t.file_stem().is_some_and(|s| { let s = s.to_string_lossy().to_lowercase(); s.contains("licen") || s.contains("copying") });
                if found.is_none() && !named { continue }
                let title = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                return Some((Origin { title, licence: found.unwrap_or("Own terms".into()), ..Default::default() }, t));
            }
            if roots.iter().any(|r| r == f) { return None }
        }
        None
    }

    fn origin_of(&self, p: &Project, path: &Path, known: &[Everywhere], seen: &mut BTreeMap<PathBuf, Option<(Origin, PathBuf)>>) -> (Option<Origin>, Option<PathBuf>) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if let Some(o) = p.origins.iter().find(|o| o.holds(&name)) { return (Some(Origin { of: vec![], ..o.clone() }), None) }
        if let Some(k) = known.iter().filter(|k| path.starts_with(&k.path)).max_by_key(|k| k.path.components().count()) { return (Some(k.origin.clone()), None) }
        if path.starts_with(&self.recordings) { return (Some(Origin { title: "Own recordings".into(), licence: "Recorded in Kanade".into(), ..Default::default() }), None) }
        if kanade_plugins::fl::recordings().is_some_and(|f| path.starts_with(f)) {
            return (Some(Origin { title: "FL Studio".into(), maker: "Image-Line".into(), licence: "Own terms".into(), link: "https://image-line.com/image-line-software-eula".into(), note: "For music of your own that adds to them and changes them. Single sounds, as in a game, need a licence from Image-Line, and none may be passed on as recordings".into(), ..Default::default() }), None);
        }
        let folder = path.parent().unwrap_or(path).to_owned();
        let near = seen.entry(folder.clone()).or_insert_with(|| self.licence_near(&folder)).clone();
        let own = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sf2")).then(|| read_font(path)).flatten();
        match (near, own) {
            // A file beside it says more about the licence, the SoundFont more about who made it.
            (Some((n, from)), Some(o)) => (Some(Origin { licence: n.licence, ..o }), Some(from)),
            (Some((n, from)), None) => (Some(n), Some(from)),
            (None, Some(o)) => (Some(o), Some(path.to_owned())),
            (None, None) => (None, None),
        }
    }

    /// Every sound that was not made in Kanade, sorted into groups of the same origin. Unknown ones come first.
    pub fn origins(&self, p: &Project) -> Vec<Sourced> {
        let known = self.everywhere();
        let mut seen = BTreeMap::new();
        let mut files: Vec<(PathBuf, What, Id)> = vec![];
        let mut plugins: Vec<(String, Id)> = vec![];
        for t in &p.tracks {
            if let Source::Instrument(i) = &t.source {
                match &**i {
                    Instrument::Sampler { zones, .. } => files.extend(zones.iter().map(|z| (z.path.clone(), What::Recordings, t.id))),
                    Instrument::SoundFont { path, .. } => files.push((path.clone(), What::SoundFont, t.id)),
                    Instrument::Plugin(r) => plugins.push((r.name.clone(), t.id)),
                    Instrument::Patch(x) => files.extend(x.files().map(|f| (f.clone(), What::Recordings, t.id))),
                    Instrument::Synth(_) => {}
                }
            }
            plugins.extend(t.effects.iter().filter_map(|e| if let EffectKind::Plugin(r) = &*e.kind { Some((r.name.clone(), t.id)) } else { None }));
        }
        for c in &p.clips {
            if let Content::Audio { path, .. } = &c.content { files.push((path.clone(), What::Recordings, c.track)) }
            plugins.extend(c.effects().iter().filter_map(|e| if let EffectKind::Plugin(r) = &*e.kind { Some((r.name.clone(), c.track)) } else { None }));
        }
        for t in &p.tracks { for e in &t.effects { if let EffectKind::Patch(x) = &*e.kind { files.extend(x.files().map(|f| (f.clone(), What::Recordings, t.id))) } } }
        let mut out: Vec<Sourced> = vec![];
        let mut add = |name: String, what: What, folder: Option<PathBuf>, track: Id, origin: Option<Origin>, from: Option<PathBuf>| {
            let x = match out.iter_mut().find(|x| x.what == what && x.origin == origin && x.from == from && (x.folder == folder || origin.is_some()) && what != What::Plugin || x.what == what && x.names[0] == name) {
                Some(x) => x,
                None => { out.push(Sourced { names: vec![], what, folder, tracks: vec![], origin, from }); let n = out.len(); &mut out[n - 1] }
            };
            if !x.names.contains(&name) { x.names.push(name) }
            if !x.tracks.contains(&track) { x.tracks.push(track) }
        };
        for (path, what, track) in files {
            let (o, from) = self.origin_of(p, &path, &known, &mut seen);
            add(path.file_name().unwrap_or_default().to_string_lossy().into_owned(), what, path.parent().map(Path::to_owned), track, o, from);
        }
        for (track, x) in kanade_core::file::patches(p) {
            for set in x.parts.iter().filter_map(|q| q.kind.set()) {
                let about = kanade_engine::packs::about(set);
                let title = about.as_ref().map_or_else(|| set.to_owned(), |a| a.title.clone());
                add(title, What::Recordings, None, track, about.map(|a| Origin { title: a.work.clone(), maker: a.maker.clone(), licence: a.licence.clone(), link: a.link.clone(), ..Default::default() }), None);
            }
        }
        for (name, track) in plugins {
            let o = p.origins.iter().find(|o| o.holds(&name)).map(|o| Origin { of: vec![], ..o.clone() });
            add(name, What::Plugin, None, track, o, None);
        }
        out.sort_by_key(|x| (x.what == What::Plugin, x.origin.is_some()));
        out
    }

    /// Writes down where some sounds come from: for this song, or with a path for all songs.
    pub fn everywhere_from(&self, path: &Path, origin: Origin) -> Result<()> {
        if !path.is_absolute() || !path.exists() { return fail(format!("{} does not exist", path.display())) }
        let _one = lock(&self.facts);
        let mut all = self.everywhere();
        all.retain(|k| k.path != path);
        if !origin.is_empty() { all.push(Everywhere { path: path.to_owned(), origin: Origin { of: vec![], ..origin } }) }
        if let Some(d) = self.origins.parent() { std::fs::create_dir_all(d)? }
        std::fs::write(&self.origins, serde_json::to_vec_pretty(&all).map_err(|e| Error(e.to_string()))?)?;
        Ok(())
    }
    /// Before a song leaves with its sounds inside, what lies beside them is written into it.
    pub(crate) fn take_along(&self, p: &mut Project) {
        for x in self.origins(p) {
            if let (Some(o), Some(_)) = (&x.origin, &x.from) { note(p, &x.names, o.clone()) }
        }
    }

    pub fn credits(&self, p: &Project) -> String {
        let mut t = format!("{}{}\n", p.name, if p.author.is_empty() { String::new() } else { format!(" by {}", p.author) });
        for x in self.origins(p) {
            let on: Vec<&str> = x.tracks.iter().filter_map(|t| p.track(*t).ok()).map(|t| t.name.as_str()).collect();
            let _ = match &x.origin {
                Some(o) => writeln!(t, "\n{}{}", title(&x, o), [("by ", &o.maker), ("Licence: ", &o.licence), ("", &o.link), ("", &o.note)].iter().filter(|(_, v)| !v.trim().is_empty()).map(|(w, v)| format!("\n  {w}{}", v.trim().replace('\n', "\n  "))).collect::<String>()),
                None if x.what == What::Plugin => writeln!(t, "\n{} (plugin)", x.names[0]),
                None => writeln!(t, "\n{}\n  UNKNOWN ORIGIN", names(&x.names, 6)),
            };
            let _ = writeln!(t, "  Heard in: {}", on.join(", "));
        }
        t
    }
}

pub fn title(x: &Sourced, o: &Origin) -> String {
    if o.title.trim().is_empty() { names(&x.names, 4) } else { o.title.clone() }
}

pub fn names(l: &[String], most: usize) -> String {
    let more = l.len().saturating_sub(most);
    l.iter().take(most).cloned().collect::<Vec<_>>().join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
}

/// Notes the origin of some sounds in a song. An empty one takes back what was said.
pub fn note(p: &mut Project, of: &[String], origin: Origin) {
    for o in &mut p.origins { o.of.retain(|n| !of.iter().any(|x| x.eq_ignore_ascii_case(n))) }
    if !origin.is_empty() {
        match p.origins.iter_mut().find(|o| Origin { of: vec![], ..(*o).clone() } == Origin { of: vec![], ..origin.clone() }) {
            Some(o) => o.of.extend(of.iter().cloned()),
            None => p.origins.push(Origin { of: of.to_vec(), ..origin }),
        }
    }
    p.origins.retain(|o| !o.of.is_empty());
}

/// For the description of an export.
pub fn listed(s: &Studio, p: &Project) -> Vec<serde_json::Value> {
    s.origins(p).iter().map(|x| {
        let o = x.origin.clone().unwrap_or_default();
        serde_json::json!({ "names": x.names, "kind": match x.what { What::Plugin => "plugin", What::SoundFont => "soundfont", What::Recordings => "recordings" }, "known": x.origin.is_some(), "title": o.title, "maker": o.maker, "licence": o.licence, "link": o.link, "note": o.note })
    }).collect()
}

pub fn describe(p: &Project, l: &[Sourced]) -> String {
    let mut t = String::new();
    for x in l {
        let on: Vec<&str> = x.tracks.iter().filter_map(|t| p.track(*t).ok()).map(|t| t.name.as_str()).collect();
        let what = match &x.origin {
            Some(o) => format!("{}{}, {} ({}){}{}", if o.title.is_empty() { String::new() } else { format!("{}, ", o.title) }, if o.maker.is_empty() { "maker not named".into() } else { format!("by {}", o.maker) }, if o.licence.is_empty() { "no licence noted" } else { &o.licence }, o.terms().words(), if o.link.is_empty() { String::new() } else { format!(", {}", o.link) }, x.from.as_ref().map_or(String::new(), |f| format!(". Read from {}", f.display()))),
            None if x.what == What::Plugin => "plugin; what it plays is covered by its own terms".into(),
            None => format!("UNKNOWN ORIGIN{}", x.folder.as_ref().map_or(String::new(), |f| format!(", in {}", f.display()))),
        };
        let _ = writeln!(t, "{}: {what}. Used by {}", names(&x.names, 4), on.join(", "));
    }
    if t.is_empty() { t = "Everything in this song was made in Kanade".into() }
    t
}
