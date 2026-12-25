//! Writes a song to files that fit together: the whole, its layers and its tracks, with a description beside them.

use std::borrow::Cow;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use kanade_core::{Echo, Id, MASTER, Project, Recipe, Result, SongId, Stretch, fail};
use kanade_engine::{Request, render::Stereo};
use kanade_export::{self as sound, Format};
use serde::Serialize;

use crate::text::num;
use crate::{Studio, jobs, lock};

/// What a file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Holds {
    Mix,
    Layer,
    Track,
    Echo,
}

#[derive(Serialize)]
struct Described {
    file: String,
    holds: Holds,
    name: String,
    /// For an echo: the file it belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    of: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    needed: bool,
    samples: usize,
    /// LUFS, and the highest peak in dB.
    loudness: f64,
    peak: f64,
}

/// One file to write.
struct Piece {
    holds: Holds,
    name: String,
    of: Option<String>,
    needed: bool,
    path: PathBuf,
    sound: Stereo,
}

/// How a song is named as a file.
pub fn safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_end_matches('.');
    if s.is_empty() { "Untitled".into() } else { s.into() }
}

pub fn range(p: &Project, part: Stretch) -> Result<Option<(f64, f64)>> {
    match part {
        Stretch::Whole => Ok(None),
        Stretch::Loop if p.loop_range.is_none() => fail("The song has no looped part. Set one, or export the whole song"),
        Stretch::Loop => Ok(p.loop_range),
        Stretch::Beats { from, to } if from >= 0.0 && to > from => Ok(Some((from, to))),
        Stretch::Beats { from, to } => fail(format!("Nothing lies between beats {} and {}", num(from), num(to))),
    }
}

/// The layers that hold anything, and one for the tracks outside of them.
pub fn layers(p: &Project) -> Vec<(String, Vec<Id>, bool)> {
    let rows = |l: Option<Id>| p.rows().filter(|t| t.layer == l && p.clips.iter().any(|c| c.track == t.id)).map(|t| t.id).collect::<Vec<_>>();
    let mut list: Vec<_> = p.layers.iter().map(|l| (l.name.clone(), rows(Some(l.id)), l.needed)).collect();
    let mut rest = "Rest".to_owned();
    while p.layers.iter().any(|l| l.name == rest) { rest += "_" }
    list.push((rest, rows(None), false));
    list.retain(|l| !l.1.is_empty());
    list
}

/// Writes what the recipe asks for. `path` is the file of the whole song; the others are named after it.
/// `progress` runs from 0 to 1 and can stop the work by returning false.
pub fn export(s: &Studio, song: SongId, r: &Recipe, path: &Path, overwrite: bool, progress: impl FnMut(f32) -> bool + Send) -> Result<String> {
    let p = s.current(song)?;
    export_project(s, &p, r, path, overwrite, progress)
}

/// The same for a song that need not be open.
pub fn export_project(s: &Studio, p: &Project, r: &Recipe, path: &Path, overwrite: bool, mut progress: impl FnMut(f32) -> bool + Send) -> Result<String> {
    export_all(s, p, r, path, overwrite, &mut progress)
}

/// The description as it is written: in Kanade's own form, or as a script turns it.
fn words(s: &Studio, r: &Recipe, d: &serde_json::Value) -> Result<Vec<u8>> {
    let d = match &r.shape { Some(n) => s.reshape(n, d)?, None => d.clone() };
    Ok(match d { serde_json::Value::String(t) => t.into_bytes(), d => serde_json::to_vec_pretty(&d).unwrap_or_default() })
}

fn export_all(s: &Studio, p: &Project, r: &Recipe, path: &Path, overwrite: bool, progress: &mut (dyn FnMut(f32) -> bool + Send)) -> Result<String> {
    if let Some(n) = &r.each {
        let c = p.choices.iter().find(|c| c.name.eq_ignore_ascii_case(n)).ok_or_else(|| kanade_core::Error(format!("There are no alternatives for \"{n}\"")))?;
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let ending = path.extension().unwrap_or_default().to_string_lossy().into_owned();
        let (mut t, n) = (String::new(), c.options.len() as f32);
        for (i, o) in c.options.iter().enumerate() {
            let mut q = p.clone();
            q.switch(c.id, i)?;
            let file = path.with_file_name(format!("{stem} - {}.{ending}", safe(&o.name)));
            t += &format!("{}: {}", o.name, export_all(s, &q, &Recipe { each: None, ..r.clone() }, &file, overwrite, &mut |x| progress((i as f32 + x) / n))?);
        }
        return Ok(t);
    }
    if !r.sections { return Ok(write_part(s, p, r, path, overwrite, None, progress)?.0) }
    if r.order.is_some() || r.run.is_some() { return fail("Export either the sections on their own, or an order of them or a run of scenes") }
    let all = p.sections();
    if p.markers.is_empty() { return fail("The song has no sections. Set markers where they begin") }
    if !path.is_absolute() { return fail("Give a full path") }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ending = path.extension().unwrap_or_default().to_string_lossy().into_owned();
    let mut files: Vec<PathBuf> = vec![];
    for x in &all {
        let name = (1..).map(|i| path.with_file_name(if i == 1 { format!("{stem} - {}.{ending}", safe(&x.name)) } else { format!("{stem} - {} {i}.{ending}", safe(&x.name)) })).find(|f| !files.contains(f));
        files.extend(name);
    }
    let about = path.with_extension("json");
    if let Some(f) = files.iter().filter(|_| r.mix).chain(r.describe.then_some(&about)).find(|f| !overwrite && f.exists()) {
        return fail(format!("{} exists already. Choose another name, or set `overwrite`", f.display()));
    }
    let steps = all.len() as f32 + 1.0;
    // All sections change by as much as the whole song does, so that they still follow each other well.
    let level = match r.loudness {
        None => None,
        Some(l) => {
            let q = s.prepared(p, r.rate, None, false, |x| progress(x * 0.5 / steps))?;
            let mut x = s.cores.share(&[()], |_| s.play_out(&q, &Request { rate: r.rate, end: Some(p.end()), ..Default::default() }, |_| jobs::go_on())).remove(0)?;
            Some(sound::bring_to(&mut x.sound, r.rate, l, -1.0)?)
        }
    };
    let (mut t, mut parts) = (String::new(), vec![]);
    for (i, (x, f)) in all.iter().zip(&files).enumerate() {
        let own = Recipe { sections: false, loudness: None, part: Stretch::Beats { from: x.from, to: x.to }, ..r.clone() };
        let (words, mut d) = write_part(s, p, &Recipe { describe: false, shape: None, ..own }, f, overwrite, level, |y| progress((i as f32 + 1.0 + y) / steps))?;
        if let Some(o) = d.as_object_mut() { o.insert("section".into(), x.name.clone().into()); o.insert("role".into(), serde_json::json!(x.role)); }
        parts.push(d);
        let _ = writeln!(t, "{}: {words}", x.name);
    }
    if r.describe {
        let d = serde_json::json!({ "format": 1, "made_with": MADE_WITH, "name": p.name, "author": p.author, "origins": crate::origins::listed(s, &p), "orders": orders(p), "parts": parts, "tags": r.tags });
        std::fs::write(&about, words(s, r, &d)?)?;
        let _ = writeln!(t, "Description: {}", about.display());
    }
    Ok(t)
}

const MADE_WITH: &str = concat!("Kanade ", env!("CARGO_PKG_VERSION"));

fn orders(p: &Project) -> serde_json::Value {
    p.orders.iter().map(|o| serde_json::json!({ "name": o.name, "sections": o.sections })).collect()
}

/// Writes one part of a song. Returns what was done in words, and its description. `level` is a change in dB that is decided already.
fn write_part(s: &Studio, p: &Project, r: &Recipe, path: &Path, overwrite: bool, level: Option<f64>, progress: impl FnMut(f32) -> bool + Send) -> Result<(String, serde_json::Value)> {
    if !path.is_absolute() {
        return fail("Give a full path");
    }
    let format = Format::from_name(path, Some(r.bits).filter(|_| ["wav", "flac"].contains(&r.ending.as_str())), Some(r.quality))?;
    let exact = r.echo != Echo::Keep;
    if exact && matches!(format, Format::Mp3 { .. } | Format::M4a { .. }) {
        return fail("MP3 and M4A add a short silence, so they cannot loop without a seam. Use .ogg, .wav or .flac");
    }
    let rate = r.rate;
    if !(8000..=192_000).contains(&rate) {
        return fail("`rate` must lie between 8000 and 192000");
    }
    if !(r.mix || r.layers || r.tracks) {
        return fail("Choose what to write: the whole song, its layers or its tracks");
    }
    let p = Cow::Borrowed(p);
    let mut given = None;
    let p = match &r.order {
        Some(n) => {
            let id = p.orders.iter().find(|x| x.name.eq_ignore_ascii_case(n)).ok_or_else(|| kanade_core::Error(format!("There is no order of sections \"{n}\"")))?.id;
            let (q, beats) = p.with_order(id)?;
            given = Some((0.0, beats));
            Cow::Owned(q)
        }
        None => p,
    };
    if r.order.is_some() && r.run.is_some() { return fail("Choose either an order of sections or a run of scenes") }
    let p = match (&r.run, &r.scene) {
        (Some(n), _) => {
            let run = p.runs.iter().find(|x| x.name.eq_ignore_ascii_case(n)).ok_or_else(|| kanade_core::Error(format!("There is no run of scenes \"{n}\"")))?.id;
            let (q, beats) = p.with_run(run)?;
            given = Some((0.0, beats));
            Cow::Owned(q)
        }
        (None, Some(n)) => {
            let scene = p.scenes.iter().find(|x| x.name.eq_ignore_ascii_case(n)).ok_or_else(|| kanade_core::Error(format!("There is no scene \"{n}\"")))?.id;
            let mut q = (*p).clone();
            q.apply_scene(scene)?;
            Cow::Owned(q)
        }
        _ => p,
    };
    if r.layers && p.layers.is_empty() {
        return fail("This song has no layers yet. Put its tracks into layers first");
    }
    let range = match given { Some(x) => Some(x), None => range(&p, r.part)? };
    let (from, to) = range.unwrap_or((0.0, p.end()));
    let clock = p.clock();
    let samples = |beat: f64| ((clock.seconds(beat) - clock.seconds(from)) * rate as f64).round() as usize;
    let body = samples(to);

    // --- the files, all named before the long work begins
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ending = path.extension().unwrap_or_default().to_string_lossy().into_owned();
    let mut taken = vec![stem.to_lowercase()];
    let mut place = |name: &str| {
        let wish = format!("{stem} - {}", safe(name));
        let name = (1..).map(|i| if i == 1 { wish.clone() } else { format!("{wish} {i}") }).find(|n| !taken.contains(&n.to_lowercase())).unwrap_or(wish.clone());
        taken.push(name.to_lowercase());
        path.with_file_name(format!("{name}.{ending}"))
    };
    let groups: Vec<(String, Vec<Id>, bool, PathBuf)> = if r.layers { layers(&p).into_iter().map(|(n, ids, needed)| { let f = place(&n); (n, ids, needed, f) }).collect() } else { vec![] };
    let single: Vec<(Id, String, PathBuf)> = if r.tracks { p.tracks.iter().filter(|t| t.id != MASTER).map(|t| (t.id, t.name.clone(), place(&t.name))).collect() } else { vec![] };
    let about = path.with_extension("json");
    let all = r.mix.then_some(path).into_iter().chain(groups.iter().map(|g| g.3.as_path())).chain(single.iter().map(|t| t.2.as_path())).chain(r.describe.then_some(about.as_path()));
    if let Some(f) = all.into_iter().find(|f| !overwrite && f.exists()) {
        return fail(format!("{} exists already. Choose another name, or set `overwrite`", f.display()));
    }

    // --- the whole song first: it tells how long everything is, and how loud
    let steps = 1 + groups.len();
    let state = Mutex::new((progress, vec![0f32; steps]));
    let tell = |step: usize, x: f32| {
        let (f, parts) = &mut *lock(&state);
        parts[step] = x;
        let all = parts.iter().sum::<f32>() / steps as f32;
        f(all) && crate::jobs::tell(all)
    };
    // Slow and frozen tracks are played once and kept, so that the next export has only the rest to do.
    let q = s.prepared(&p, rate, range, false, |x| tell(0, x * 0.5))?;
    let ids: Vec<Id> = single.iter().map(|t| t.0).collect();
    let mut whole = s.cores.share(&[()], |_| s.play_out(&q, &Request { rate, range, end: Some(p.end()), stems: ids.clone(), ..Default::default() }, |x| tell(0, 0.5 + x * 0.5))).remove(0)?;
    tell(0, 1.0);
    let mut t = String::new();
    // Sound after the end is laid over the start, cut off, or kept.
    let shape = |x: &mut Stereo, long: usize| -> Option<Stereo> {
        match r.echo {
            Echo::OverStart => { sound::fold(x, body); None }
            Echo::OwnFile => {
                let mut rest = [x[0].split_off(body.min(x[0].len())), x[1].split_off(body.min(x[1].len()))];
                rest.iter_mut().for_each(|c| c.resize(long - body.min(long), 0.0));
                rest[0].iter().chain(&rest[1]).any(|v| v.abs() > 1e-5).then_some(rest)
            }
            Echo::Keep => { x.iter_mut().for_each(|c| c.resize(long, 0.0)); None }
        }
    };
    let long = whole.sound[0].len();
    let echo = shape(&mut whole.sound, long);
    let mut change = 1.0;
    if let Some(db) = level {
        change = 10f64.powf(db / 20.0) as f32;
        whole.sound.iter_mut().flatten().for_each(|v| *v *= change);
    } else if let Some(l) = r.loudness {
        let db = sound::bring_to(&mut whole.sound, rate, l, -1.0)?;
        change = 10f64.powf(db / 20.0) as f32;
        let _ = writeln!(t, "Level changed by {db:+.1} dB");
        if sound::loudness(&whole.sound, rate)?.integrated < l - 0.3 {
            let _ = writeln!(t, "Not as loud as asked: peaks would pass -1 dB. A limiter on Master allows more");
        }
    } else if sound::loudness(&whole.sound, rate)?.true_peak > 0.0 {
        let _ = writeln!(t, "WARNING: the song passes 0 dB and may distort. Lower Master, or put a limiter on it");
    }
    let louder = |x: &mut Stereo| if change != 1.0 { x.iter_mut().flatten().for_each(|v| *v *= change) };

    // --- writing
    let write = |x: &Piece| -> Result<Described> {
        sound::write(&x.path, &x.sound, rate, format, exact && x.holds != Holds::Echo)?;
        let l = sound::loudness(&x.sound, rate)?;
        let one = |v: f64| (v * 10.0).round() / 10.0;
        Ok(Described { file: x.path.file_name().unwrap_or_default().to_string_lossy().into_owned(), holds: x.holds, name: x.name.clone(), of: x.of.clone(), needed: x.needed, samples: x.sound[0].len(), loudness: one(l.integrated), peak: one(l.true_peak) })
    };
    let with_echo = |piece: Piece, echo: Option<Stereo>| -> Vec<Piece> {
        let file = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let rest = echo.map(|sound| Piece { holds: Holds::Echo, name: piece.name.clone(), of: Some(file(&piece.path)), needed: false, path: piece.path.with_file_name(format!("{} (echo).{ending}", piece.path.file_stem().unwrap_or_default().to_string_lossy())), sound });
        std::iter::once(piece).chain(rest).collect()
    };
    let mut files: Vec<Described> = vec![];
    let mut sure = vec![];
    if r.mix {
        let mut echo = echo;
        if let Some(e) = &mut echo { louder(e) }
        sure = with_echo(Piece { holds: Holds::Mix, name: p.name.clone(), of: None, needed: false, path: path.to_owned(), sound: std::mem::take(&mut whole.sound) }, echo);
    }
    let summary = if r.mix { describe(&sure[0].sound, rate)? } else { String::new() };
    for (id, mut x) in std::mem::take(&mut whole.stems) {
        if x.iter().flatten().all(|v| v.abs() < 1e-5) { continue }
        let Some((_, name, path)) = single.iter().find(|t| t.0 == id) else { continue };
        let mut echo = shape(&mut x, long);
        louder(&mut x);
        if let Some(e) = &mut echo { louder(e) }
        sure.extend(with_echo(Piece { holds: Holds::Track, name: name.clone(), of: None, needed: false, path: path.clone(), sound: x }, echo));
    }
    files.extend(s.cores.share(&sure, write).into_iter().collect::<Result<Vec<_>>>()?);
    drop(sure);

    // Each layer is played on its own, so that only its own sound is in the echo and in the effects.
    let mut problems = whole.problems;
    let numbered: Vec<(usize, &(String, Vec<Id>, bool, PathBuf))> = groups.iter().enumerate().collect();
    let done = s.cores.share(&numbered, |(i, (name, rows, needed, path))| -> Result<(Vec<Described>, Vec<String>)> {
        let mut own = s.play_out(&q.only(rows, r.master), &Request { rate, range, end: Some(to), ..Default::default() }, |x| tell(i + 1, x))?;
        let mut echo = shape(&mut own.sound, long);
        louder(&mut own.sound);
        if let Some(e) = &mut echo { louder(e) }
        let list = with_echo(Piece { holds: Holds::Layer, name: name.clone(), of: None, needed: *needed, path: path.clone(), sound: own.sound }, echo);
        Ok((list.iter().map(write).collect::<Result<_>>()?, own.problems))
    });
    for x in done {
        let (list, more) = x?;
        files.extend(list);
        problems.extend(more);
    }
    problems.sort();
    problems.dedup();

    let d = {
        let bar = p.beats_per_bar as f64;
        let inside = |b: f64| b >= from - 1e-6 && b < to - 1e-6;
        let with = |b: f64, key: &str, v: serde_json::Value| {
            let at = (b - from).max(0.0);
            serde_json::json!({ key: v, "bar": round(at / bar) + 1.0, "beat": round(at), "sample": samples(from + at) })
        };
        let tempo_here = p.tempo.iter().rev().find(|t| t.beat <= from).or(p.tempo.first()).map_or(120.0, |t| t.bpm);
        serde_json::json!({
            "format": 1,
            "made_with": MADE_WITH,
            "name": p.name,
            "author": p.author,
            "origins": crate::origins::listed(s, &p),
            "recipe": r.name,
            "scene": r.scene,
            "run": r.run,
            "order": r.order,
            "tempo": tempo_here,
            "tempo_changes": p.tempo.iter().filter(|t| t.beat > from && inside(t.beat)).map(|t| with(t.beat, "tempo", t.bpm.into())).collect::<Vec<_>>(),
            "beats_per_bar": p.beats_per_bar,
            "key": p.key.map(|k| k.name()),
            "bars": round((to - from) / bar),
            "beats": round(to - from),
            "rate": rate,
            "samples": body,
            "seconds": body as f64 / rate as f64,
            "loops": exact,
            "echo": r.echo,
            "sections": p.markers.iter().filter(|m| inside(m.beat)).map(|m| { let mut v = with(m.beat, "name", m.name.clone().into()); if let (Some(x), Some(o)) = (m.role, v.as_object_mut()) { o.insert("role".into(), serde_json::json!(x)); } v }).collect::<Vec<_>>(),
            "exits": p.exits.iter().filter(|x| inside(**x)).map(|x| with(*x, "seconds", round(clock.seconds(*x) - clock.seconds(from)).into())).collect::<Vec<_>>(),
            "orders": orders(&p),
            "files": files,
            "tags": r.tags,
        })
    };
    if r.describe { std::fs::write(&about, words(s, r, &d)?)? }

    // --- what was done, in words
    let seconds = files.first().map_or(0.0, |f| f.samples as f64 / rate as f64);
    let of = |h: Holds| files.iter().filter(|f| f.holds == h).map(|f| f.name.clone()).collect::<Vec<_>>().join(", ");
    if r.mix {
        let _ = writeln!(t, "Wrote {} ({} s, {:.1} MB)\n{summary}", path.display(), num(seconds), std::fs::metadata(path)?.len() as f64 / 1e6);
    } else {
        let _ = writeln!(t, "Wrote {} files beside {} ({} s each)", files.len(), path.display(), num(seconds));
    }
    for (h, word) in [(Holds::Layer, "Layers"), (Holds::Track, "Separate tracks"), (Holds::Echo, "Echoes")] {
        if files.iter().any(|f| f.holds == h) { let _ = writeln!(t, "{word}: {}", of(h)); }
    }
    if r.describe { let _ = writeln!(t, "Description: {}", about.display()); }
    if !problems.is_empty() { let _ = writeln!(t, "PROBLEMS: {}", problems.join("; ")); }
    Ok((t, d))
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

pub fn describe(sound: &Stereo, rate: u32) -> Result<String> {
    let l = sound::loudness(sound, rate)?;
    let b = kanade_export::listen::balance(sound, rate);
    let tone = kanade_export::listen::REGIONS.iter().zip(b).map(|(r, v)| format!("{} {v:.0}", r.0)).collect::<Vec<_>>().join(", ");
    Ok(format!(
        "Loudness {:.1} LUFS (loudest 3 s: {:.1}), range {:.1} LU, true peak {:.1} dB\nTone, dB below the whole: {tone}\nLeft/right sameness {:.2} (1 mono, 0 very wide, negative cancels in mono)",
        l.integrated, l.loudest, l.range, l.true_peak, kanade_export::listen::sameness(sound)
    ))
}
