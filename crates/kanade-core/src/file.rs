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
    a.chain(b).collect()
}

pub fn set_plugin_state(p: &mut Project, owner: Id, state: Arc<PluginBlob>) -> bool {
    if p.track(owner).is_ok() {
        if let Ok(Instrument::Plugin(r)) = p.sound_mut(owner) {
            r.state = state;
            return true;
        }
    } else if let Ok(e) = p.effect_mut(owner)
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
    for c in &mut p.clips {
        if let Content::Audio { path, .. } = &mut c.content {
            f(path);
        }
    }
}

/// Saves the song. With `collect`, its samples travel inside the file.
pub fn save(project: &Project, path: &Path, collect: bool) -> Result<()> {
    let mut p = project.clone();
    let base = path.parent().map(Path::to_owned).unwrap_or_default();
    let mut samples: BTreeMap<PathBuf, String> = BTreeMap::new();
    if collect {
        let mut missing = vec![];
        each_path(&mut p, |f| {
            let n = samples.len();
            let name = samples.entry(f.clone()).or_insert_with(|| format!("samples/{n:04}-{}", f.file_name().unwrap_or_default().to_string_lossy())).clone();
            if !f.is_file() {
                missing.push(f.display().to_string());
            }
            *f = PathBuf::from(name);
        });
        if !missing.is_empty() {
            missing.dedup();
            return fail(format!("These files are missing, so they cannot be packed: {}", missing.join(", ")));
        }
    } else {
        // Files beside the song are stored relative to it, so the folder can move.
        each_path(&mut p, |f| {
            if let Ok(r) = f.strip_prefix(&base)
                && !base.as_os_str().is_empty() {
                    *f = r.to_owned();
                }
        });
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let packed = SimpleFileOptions::default().large_file(true);
    let plain = packed.compression_method(zip::CompressionMethod::Stored);
    zip.start_file("song.json", packed).map_err(problem)?;
    zip.write_all(&serde_json::to_vec_pretty(&p).map_err(problem)?)?;
    for (id, r) in plugins(&p) {
        for (kind, data) in [("component", &r.state.component), ("controller", &r.state.controller)] {
            if !data.is_empty() {
                zip.start_file(format!("plugins/{id}.{kind}"), packed).map_err(problem)?;
                zip.write_all(data)?;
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
    let mut text = String::new();
    zip.by_name("song.json").map_err(|_| Error("This is not a Kanade song".into()))?.read_to_string(&mut text)?;
    #[derive(serde::Deserialize)]
    struct Head { format: u32 }
    let mut p: Project = match serde_json::from_str::<Head>(&text).map_err(problem)?.format {
        FORMAT => serde_json::from_str(&text).map_err(problem)?,
        1 => old::upgrade(serde_json::from_str(&text).map_err(problem)?),
        _ => return fail("This song was made with a newer version of Kanade"),
    };
    let mut read = |name: String| -> Result<Vec<u8>> {
        let mut data = vec![];
        if let Ok(mut f) = zip.by_name(&name) {
            f.read_to_end(&mut data)?;
        }
        Ok(data)
    };
    let owners: Vec<Id> = plugins(&p).iter().map(|x| x.0).collect();
    for id in owners {
        let state = PluginBlob { component: read(format!("plugins/{id}.component"))?, controller: read(format!("plugins/{id}.controller"))? };
        set_plugin_state(&mut p, id, Arc::new(state));
    }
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
    each_path(&mut p, |f| {
        if f.is_relative() {
            let packed = names.iter().any(|n| Path::new(n) == f);
            *f = if packed { inside.join(&*f) } else { base.join(&*f) };
        }
    });
    Ok(p)
}
