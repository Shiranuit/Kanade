//! `.kanade` files: a zip with the song as readable JSON, plugin settings, and optionally the samples.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use zip::write::SimpleFileOptions;

use crate::{Content, EffectKind, Error, FORMAT, Id, Instrument, PluginBlob, PluginRef, Project, Result, Source, fail, old};

fn problem(e: impl std::fmt::Display) -> Error {
    Error(format!("The song file could not be handled: {e}"))
}

/// Could this file hold a song?
pub fn is_song(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "kanade") && path.is_file()
}

/// Every plugin in the song with the id of the track or effect that owns it.
pub fn plugins(p: &Project) -> Vec<(Id, &PluginRef)> {
    let a = p.tracks.iter().filter_map(|t| if let Some(Instrument::Plugin(r)) = t.instrument().map(|i| &**i) { Some((t.id, r)) } else { None });
    let b = p.effects().filter_map(|e| if let EffectKind::Plugin(r) = &*e.kind { Some((e.id, r)) } else { None });
    // Recordings that are not heard at the moment have effects too.
    let c = p.choices.iter().flat_map(|c| &c.options).flat_map(|o| &o.clips).flat_map(|c| c.effects()).filter_map(|e| if let EffectKind::Plugin(r) = &*e.kind { Some((e.id, r)) } else { None });
    a.chain(b).chain(c).collect()
}

pub fn set_plugin_state(p: &mut Project, owner: Id, state: Arc<PluginBlob>) -> bool {
    if p.track(owner).is_ok() {
        if let Ok(Instrument::Plugin(r)) = p.sound_mut(owner) {
            r.state = state;
            return true;
        }
    } else if let Some(e) = p.tracks.iter_mut().flat_map(|t| &mut t.effects).chain(p.clips.iter_mut().chain(p.choices.iter_mut().flat_map(|c| &mut c.options).flat_map(|o| &mut o.clips)).flat_map(|c| c.effects_mut().into_iter().flatten())).find(|e| e.id == owner)
        && let EffectKind::Plugin(r) = Arc::make_mut(&mut e.kind) {
            r.state = state;
            return true;
        }
    false
}

/// Runs `f` on every file the song needs.
pub fn each_path(p: &mut Project, mut f: impl FnMut(&mut PathBuf)) {
    for t in &mut p.tracks {
        let Source::Instrument(i) = &mut t.source else { continue };
        if matches!(&**i, Instrument::Sampler { .. } | Instrument::SoundFont { .. }) {
            match Arc::make_mut(i) {
                Instrument::Sampler { zones, .. } => zones.iter_mut().for_each(|z| f(&mut z.path)),
                Instrument::SoundFont { path, .. } => f(path),
                _ => {}
            }
        }
    }
    for c in p.clips.iter_mut().chain(p.choices.iter_mut().flat_map(|c| &mut c.options).flat_map(|o| &mut o.clips)) {
        if let Content::Audio { path, .. } = &mut c.content {
            f(path);
        }
    }
}

/// Looks whether a song that was written by hand holds together.
pub fn valid(p: &Project) -> Result<()> {
    let mut ids = std::collections::HashSet::new();
    let all = p.tracks.iter().map(|t| t.id).chain(p.patterns.iter().map(|q| q.id)).chain(p.clips.iter().map(|c| c.id)).chain(p.layers.iter().map(|l| l.id)).chain(p.effects().map(|e| e.id));
    for id in all { if !ids.insert(id) { return fail(format!("The number {id} is used twice")) } }
    if ids.iter().any(|i| *i >= p.next_id) { return fail("`next_id` must be above all numbers in use") }
    if !p.track(crate::MASTER).is_ok_and(|t| t.is_bus() && t.output.is_none()) { return fail("The master track is missing, or it is no shared track") }
    if p.beats_per_bar == 0 || p.tempo.is_empty() || p.tempo[0].beat != 0.0 || p.tempo.iter().any(|t| !(10.0..=999.0).contains(&t.bpm)) || p.tempo.windows(2).any(|w| w[1].beat <= w[0].beat) { return fail("The tempo must begin at beat 0, rise in beats, and lie between 10 and 999") }
    for t in &p.tracks {
        for to in t.output.iter().chain(t.sends.iter().map(|s| &s.to)) {
            if !p.track(*to)?.is_bus() { return fail(format!("{} sends sound to a track that is not shared", t.name)) }
            if p.would_loop(t.id, *to) { return fail(format!("Sound would run in a circle from {}", t.name)) }
        }
        if let Some(Instrument::Patch(x)) = t.instrument().map(|i| &**i) { x.program(false)?; }
    }
    for e in p.effects() { if let EffectKind::Patch(x) = &*e.kind { x.program(true)?; } }
    for q in &p.patterns {
        if !(q.length > 0.0 && q.length < 1e6) || q.notes.iter().any(|n| !(n.start >= 0.0 && n.start < 1e6 && n.length > 0.0 && n.length < 1e6 && n.pitch < 128 && (1..128).contains(&n.velocity))) { return fail(format!("The pattern {} has a note that is out of range", q.name)) }
    }
    for c in &p.clips {
        if !(c.start >= 0.0 && c.start < 1e6 && c.length > 0.0 && c.length < 1e6 && c.offset >= 0.0) { return fail(format!("The clip {} lies outside the song", c.id)) }
        p.track(c.track)?;
        if let Some(q) = c.pattern() { p.pattern(q)?; }
    }
    Ok(())
}

/// A version, as it is listed in the file.
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    id: Id,
    name: String,
    at: u64,
}

/// Saves the song. With `collect`, its samples travel inside the file.
pub fn save(project: &Project, path: &Path, collect: bool) -> Result<()> {
    // The song first, then its versions, each in a folder of its own.
    let mut all: Vec<(String, Project)> = std::iter::once((String::new(), project.clone())).chain(project.versions.iter().map(|v| (format!("versions/{}/", v.id), (*v.song).clone()))).collect();
    let base = path.parent().map(Path::to_owned).unwrap_or_default();
    let mut samples: BTreeMap<PathBuf, String> = BTreeMap::new();
    if collect {
        let mut missing = vec![];
        for (_, p) in &mut all { each_path(p, |f| {
            let n = samples.len();
            let name = samples.entry(f.clone()).or_insert_with(|| format!("samples/{n:04}-{}", f.file_name().unwrap_or_default().to_string_lossy())).clone();
            if !f.is_file() {
                missing.push(f.display().to_string());
            }
            *f = PathBuf::from(name);
        }) }
        if !missing.is_empty() {
            missing.sort();
            missing.dedup();
            return fail(format!("These files are missing, so they cannot be packed: {}", missing.join(", ")));
        }
    } else {
        // Files beside the song are stored relative to it, so the folder can move.
        for (_, p) in &mut all { each_path(p, |f| {
            if let Ok(r) = f.strip_prefix(&base)
                && !base.as_os_str().is_empty() {
                    *f = r.to_owned();
                }
        }) }
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let packed = SimpleFileOptions::default().large_file(true);
    let plain = packed.compression_method(zip::CompressionMethod::Stored);
    if !project.versions.is_empty() {
        let list: Vec<Kept> = project.versions.iter().map(|v| Kept { id: v.id, name: v.name.clone(), at: v.at }).collect();
        zip.start_file("versions.json", packed).map_err(problem)?;
        zip.write_all(&serde_json::to_vec_pretty(&list).map_err(problem)?)?;
    }
    for (folder, p) in &all {
    zip.start_file(format!("{folder}song.json"), packed).map_err(problem)?;
    zip.write_all(&serde_json::to_vec_pretty(p).map_err(problem)?)?;
    for (id, r) in plugins(p) {
        for (kind, data) in [("component", &r.state.component), ("controller", &r.state.controller)] {
            if !data.is_empty() {
                zip.start_file(format!("{folder}plugins/{id}.{kind}"), packed).map_err(problem)?;
                zip.write_all(data)?;
            }
        }
    }
    }
    for (file, name) in &samples {
        zip.start_file(name.as_str(), plain).map_err(problem)?;
        std::io::copy(&mut std::fs::File::open(file)?, &mut zip)?;
    }
    let data = zip.finish().map_err(problem)?.into_inner();
    // Written beside the old file first, so a crash never costs the song.
    let temp = path.with_extension("kanade-saving");
    std::fs::write(&temp, data)?;
    std::fs::rename(&temp, path)?;
    Ok(())
}

/// Opens a song. Packed samples are unpacked into `cache`.
pub fn load(path: &Path, cache: &Path) -> Result<Project> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).map_err(|e| Error(format!("Could not open {}: {e}", path.display())))?).map_err(problem)?;
    let read = |zip: &mut Archive, name: &str| -> Result<Vec<u8>> {
        let mut data = vec![];
        if let Ok(mut f) = zip.by_name(name) { f.read_to_end(&mut data)?; }
        Ok(data)
    };
    let one = |zip: &mut Archive, folder: &str| -> Result<Project> {
        let text = read(zip, &format!("{folder}song.json"))?;
        if text.is_empty() { return fail("This is not a Kanade song") }
        #[derive(serde::Deserialize)]
        struct Head { format: u32 }
        let mut p: Project = match serde_json::from_slice::<Head>(&text).map_err(problem)?.format {
            FORMAT => serde_json::from_slice(&text).map_err(problem)?,
            1 => old::upgrade(serde_json::from_slice(&text).map_err(problem)?),
            _ => return fail("This song was made with a newer version of Kanade"),
        };
        let owners: Vec<Id> = plugins(&p).iter().map(|x| x.0).collect();
        for id in owners {
            let state = PluginBlob { component: read(zip, &format!("{folder}plugins/{id}.component"))?, controller: read(zip, &format!("{folder}plugins/{id}.controller"))? };
            set_plugin_state(&mut p, id, Arc::new(state));
        }
        Ok(p)
    };
    let mut p = one(&mut zip, "")?;
    let list = read(&mut zip, "versions.json")?;
    let list: Vec<Kept> = if list.is_empty() { vec![] } else { serde_json::from_slice(&list).map_err(problem)? };
    let mut versions = list.into_iter().map(|v| Ok((one(&mut zip, &format!("versions/{}/", v.id))?, v))).collect::<Result<Vec<_>>>()?;
    let base = path.parent().map(Path::to_owned).unwrap_or_default();
    let stem = path.file_stem().unwrap_or_default();
    let names: Vec<String> = zip.file_names().filter(|n| n.starts_with("samples/")).map(str::to_owned).collect();
    let inside = cache.join(stem);
    for name in &names {
        let mut f = zip.by_name(name).map_err(problem)?;
        // Never trust a path from inside an archive.
        let Some(safe) = f.enclosed_name() else { return fail("The song contains a file with an unsafe name") };
        let target = inside.join(safe);
        if std::fs::metadata(&target).is_ok_and(|m| m.len() == f.size()) {
            continue;
        }
        std::fs::create_dir_all(target.parent().unwrap_or(&inside))?;
        std::io::copy(&mut f, &mut std::fs::File::create(&target)?)?;
    }
    let home = |p: &mut Project| each_path(p, |f| {
        if f.is_relative() {
            let packed = names.iter().any(|n| Path::new(n) == f);
            *f = if packed { inside.join(&*f) } else { base.join(&*f) };
        }
    });
    home(&mut p);
    versions.iter_mut().for_each(|v| home(&mut v.0));
    // Notes that have not changed since are kept once.
    for (q, _) in &mut versions {
        for x in &mut q.patterns { if let Some(same) = p.patterns.iter().find(|y| y == &&*x) { *x = same.clone() } }
    }
    p.versions = versions.into_iter().map(|(song, v)| Arc::new(crate::Version { id: v.id, name: v.name, at: v.at, song: Arc::new(song) })).collect();
    Ok(p)
}

type Archive = zip::ZipArchive<std::fs::File>;
