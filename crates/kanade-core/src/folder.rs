//! A song as a folder of readable text: a file for each track and each pattern, so that git can show what changed and
//! bring the work of two people together. The folder is named like a song file, `My song.kanade`.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::file::{plugins, set_plugin_state, valid};
use crate::theory::{note_name, parse_note};
use crate::{Automation, Bend, Clip, Error, FORMAT, Id, Note, Pattern, PluginBlob, Project, Result, Target, Track, fail};

pub const SONG: &str = "song.json";

/// Everything but tracks, patterns and what lies on tracks.
#[derive(Serialize)]
struct Head<'a> {
    #[serde(flatten)]
    song: &'a Project,
    track_order: Vec<Id>,
}

#[derive(Deserialize)]
struct Known {
    format: u32,
    #[serde(default)]
    track_order: Vec<Id>,
}

#[derive(Deserialize)]
struct OnTrack {
    track: Track,
    #[serde(default)]
    clips: Vec<Clip>,
    #[serde(default)]
    automation: Vec<Automation>,
}

fn problem(path: &Path, e: impl std::fmt::Display) -> Error {
    Error(format!("{}: {e}", path.display()))
}

/// The track a curve belongs with, or none when it is about something else.
fn owner(p: &Project, t: &Target) -> Option<Id> {
    match *t {
        Target::TrackGain { track } | Target::TrackPan { track } | Target::SendGain { track, .. } => Some(track),
        Target::EffectMix { effect: id } | Target::PluginParam { owner: id, .. } => p.tracks.iter().find(|t| t.id == id || t.effects.iter().any(|e| e.id == id)).map(|t| t.id),
        Target::LayerGain { .. } => None,
    }
}

/// `0017 Theme.txt`
fn file_name(id: Id, name: &str, ending: &str) -> String {
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(50).collect();
    format!("{id:04} {}.{ending}", safe.trim()).replace(" .", ".")
}

/// Writes a file only when it says something new, and remembers that it belongs here.
fn put(root: &Path, name: String, data: &[u8], mine: &mut BTreeSet<PathBuf>) -> Result<()> {
    let path = root.join(&name);
    if std::fs::read(&path).ok().as_deref() != Some(data) {
        if let Some(d) = path.parent() { std::fs::create_dir_all(d)? }
        let temp = path.with_extension("saving");
        std::fs::write(&temp, data)?;
        std::fs::rename(&temp, &path)?;
    }
    mine.insert(path);
    Ok(())
}

fn line<T: Serialize>(x: &T) -> Result<String> {
    serde_json::to_string(x).map_err(|e| Error(e.to_string()))
}

/// Writes one song, without its versions, into a folder. The paths in it are written as they are.
pub(crate) fn write(root: &Path, p: &Project) -> Result<()> {
    let mut mine = BTreeSet::new();
    let text = |x: String| x.replace("\r\n", "\n") + "\n";
    let mut rest = p.clone();
    (rest.tracks, rest.patterns, rest.clips) = (vec![], vec![], vec![]);
    rest.automation.retain(|a| owner(p, &a.target).is_none());
    let head = Head { song: &rest, track_order: p.tracks.iter().map(|t| t.id).collect() };
    put(root, SONG.into(), text(serde_json::to_string_pretty(&head).map_err(|e| Error(e.to_string()))?).as_bytes(), &mut mine)?;
    for t in &p.tracks {
        let mut clips: Vec<&Clip> = p.clips.iter().filter(|c| c.track == t.id).collect();
        clips.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.id.cmp(&b.id)));
        // One line for each thing that lies on the track.
        let rows = |l: Vec<String>| if l.is_empty() { "[]".into() } else { format!("[\n    {}\n  ]", l.join(",\n    ")) };
        let track = serde_json::to_string_pretty(t).map_err(|e| Error(e.to_string()))?.replace('\n', "\n  ");
        let clips = rows(clips.into_iter().map(line).collect::<Result<_>>()?);
        let curves = rows(p.automation.iter().filter(|a| owner(p, &a.target) == Some(t.id)).map(line).collect::<Result<_>>()?);
        put(root, format!("tracks/{}", file_name(t.id, &t.name, "json")), text(format!("{{\n  \"track\": {track},\n  \"clips\": {clips},\n  \"automation\": {curves}\n}}")).as_bytes(), &mut mine)?;
    }
    for q in &p.patterns {
        let mut s = line(&Pattern { notes: vec![], ..(**q).clone() })? + "\n# begins, length, note, strength, how it bends\n";
        let mut q = (**q).clone();
        q.sort();
        for n in &q.notes { let _ = writeln!(s, "{}", format!("{} {} {} {} {}", n.start, n.length, note_name(n.pitch, false), n.velocity, n.bend.word()).trim_end()); }
        put(root, format!("patterns/{}", file_name(q.id, &q.name, "txt")), s.as_bytes(), &mut mine)?;
    }
    for (id, r) in plugins(p) {
        for (kind, data) in [("component", &r.state.component), ("controller", &r.state.controller)] {
            if !data.is_empty() { put(root, format!("plugins/{id}.{kind}"), data, &mut mine)? }
        }
    }
    // Files of tracks and patterns that are gone, or have another name now. Only what looks like Kanade's own.
    for (folder, endings) in [("tracks", &["json"][..]), ("patterns", &["txt"]), ("plugins", &["component", "controller"])] {
        for e in std::fs::read_dir(root.join(folder)).into_iter().flatten().flatten() {
            let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            let ours = name.starts_with(|c: char| c.is_ascii_digit()) && path.extension().is_some_and(|x| endings.iter().any(|y| x == *y));
            if ours && !mine.contains(&path) { std::fs::remove_file(path)? }
        }
    }
    Ok(())
}

fn files(folder: &Path, ending: &str) -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == ending)).collect();
    l.sort();
    l
}

/// Reads one song from a folder, and says which file is wrong when one is.
pub(crate) fn read(root: &Path) -> Result<Project> {
    let path = root.join(SONG);
    let text = std::fs::read(&path).map_err(|e| problem(&path, e))?;
    let head: Known = serde_json::from_slice(&text).map_err(|e| problem(&path, e))?;
    if head.format != FORMAT { return fail("This song was made with another version of Kanade") }
    let mut p: Project = serde_json::from_slice(&text).map_err(|e| problem(&path, e))?;
    for f in files(&root.join("tracks"), "json") {
        let x: OnTrack = serde_json::from_slice(&std::fs::read(&f)?).map_err(|e| problem(&f, e))?;
        if let Some(c) = x.clips.iter().find(|c| c.track != x.track.id) { return Err(problem(&f, format!("the clip {} belongs to another track", c.id))) }
        p.tracks.push(x.track);
        p.clips.extend(x.clips);
        p.automation.extend(x.automation);
    }
    // Tracks that two people added at the same time may be missing from the list; they come last.
    p.tracks.sort_by_key(|t| (head.track_order.iter().position(|i| *i == t.id).unwrap_or(usize::MAX), t.id));
    for f in files(&root.join("patterns"), "txt") {
        let text = std::fs::read_to_string(&f)?;
        let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#'));
        let mut q: Pattern = serde_json::from_str(lines.next().ok_or_else(|| problem(&f, "is empty"))?.1).map_err(|e| problem(&f, e))?;
        for (i, l) in lines {
            let wrong = |e: &str| problem(&f, format!("line {}: {e}", i + 1));
            let words: Vec<&str> = l.split_whitespace().collect();
            let ([start, length, pitch, velocity], bend) = match words[..] { [a, b, c, d] => ([a, b, c, d], ""), [a, b, c, d, e] => ([a, b, c, d], e), _ => ([""; 4], "") };
            if start.is_empty() { return Err(wrong("write where the note begins, its length, the note and its strength, such as `0 1.5 D5 90`")) }
            let of = |t: &str| t.parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(|| wrong(&format!("\"{t}\" is no number")));
            let mut n = Note::new(of(start)?, of(length)?, parse_note(pitch).map_err(|e| wrong(&e.0))?, velocity.parse().map_err(|_| wrong(&format!("\"{velocity}\" is no strength from 1 to 127")))?);
            n.bend = Bend::from_word(bend).map_err(|e| wrong(&e.0))?;
            q.notes.push(n);
        }
        q.sort();
        p.patterns.push(Arc::new(q));
    }
    let owners: Vec<Id> = plugins(&p).iter().map(|x| x.0).collect();
    for id in owners {
        let state = |kind: &str| std::fs::read(root.join(format!("plugins/{id}.{kind}"))).unwrap_or_default();
        set_plugin_state(&mut p, id, Arc::new(PluginBlob { component: state("component"), controller: state("controller") }));
    }
    let most = p.tracks.iter().map(|t| t.id).chain(p.effects().map(|e| e.id)).chain(p.clips.iter().map(|c| c.id)).chain(p.patterns.iter().map(|q| q.id)).max().unwrap_or(0);
    p.next_id = p.next_id.max(most + 1);
    valid(&p).map_err(|e| problem(root, e))?;
    Ok(p)
}
