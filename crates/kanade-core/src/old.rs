//! Songs from before version 2, where instruments, rows and mixer strips were three separate things.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;

use crate::theory::Key;
use crate::{Automation, Clip, Color, Content, Effect, EffectKind, FORMAT, Id, Instrument, MASTER, Marker, Note, Pattern, Project, Send, Source, Target, TempoPoint, Track};

#[derive(Deserialize)]
struct OldNote { channel: Id, start: f64, length: f64, pitch: u8, velocity: u8 }
#[derive(Deserialize)]
struct OldPattern { id: Id, name: String, length: f64, notes: Vec<OldNote> }
#[derive(Deserialize)]
struct Channel { id: Id, name: String, color: Color, instrument: Arc<Instrument>, output: Id, gain_db: f32, pan: f32, mute: bool, solo: bool }
#[derive(Deserialize)]
struct Row { id: Id, name: String, color: Color, mute: bool, solo: bool }
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum OldContent {
    Pattern { pattern: Id },
    Audio { path: PathBuf, seconds: f64, gain_db: f32, fade_in: f64, fade_out: f64, output: Id, semitones: f32 },
}
#[derive(Deserialize)]
struct OldClip { id: Id, track: Id, start: f64, length: f64, offset: f64, mute: bool, content: OldContent }
#[derive(Deserialize)]
struct Strip { id: Id, name: String, color: Color, gain_db: f32, pan: f32, mute: bool, solo: bool, effects: Vec<Effect>, sends: Vec<Send>, output: Option<Id> }
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum OldTarget {
    ChannelGain { channel: Id },
    ChannelPan { channel: Id },
    TrackGain { track: Id },
    TrackPan { track: Id },
    SendGain { track: Id, to: Id },
    EffectMix { effect: Id },
    PluginParam { owner: Id, param: u32 },
}
#[derive(Deserialize)]
struct OldAutomation { id: Id, target: OldTarget, points: Vec<(f64, f32)> }

#[derive(Deserialize)]
pub struct Song {
    name: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    notes: String,
    tempo: Vec<TempoPoint>,
    beats_per_bar: u32,
    key: Option<Key>,
    channels: Vec<Channel>,
    patterns: Vec<OldPattern>,
    tracks: Vec<Row>,
    clips: Vec<OldClip>,
    mixer: Vec<Strip>,
    #[serde(default)]
    automation: Vec<OldAutomation>,
    #[serde(default)]
    markers: Vec<Marker>,
    loop_range: Option<(f64, f64)>,
    next_id: Id,
}

/// One track for each instrument, sounding as before.
pub fn upgrade(mut o: Song) -> Project {
    let mut next = o.next_id;
    let mut new_id = || { next += 1; next - 1 };

    // Patterns fall apart into one for each instrument.
    let mut parts: HashMap<Id, Vec<(Id, Id)>> = HashMap::new();
    let mut patterns = vec![];
    for q in &o.patterns {
        let mut own: Vec<Id> = o.channels.iter().map(|c| c.id).filter(|c| q.notes.iter().any(|n| n.channel == *c)).collect();
        let many = own.len() > 1;
        if own.is_empty() {
            // Its row tells who it was meant for. Kept, because it may be what makes the song long enough.
            let row = o.clips.iter().find(|c| matches!(c.content, OldContent::Pattern { pattern } if pattern == q.id)).map(|c| c.track);
            let name = o.tracks.iter().find(|t| Some(t.id) == row).map(|t| &t.name);
            own.extend(o.channels.iter().find(|c| Some(&c.name) == name).or(o.channels.first()).map(|c| c.id));
        }
        for (i, c) in own.iter().enumerate() {
            let id = if i == 0 { q.id } else { new_id() };
            let voice = o.channels.iter().find(|x| x.id == *c).map_or("", |c| c.name.as_str());
            let notes = q.notes.iter().filter(|n| n.channel == *c).map(|n| Note { start: n.start, length: n.length, pitch: n.pitch, velocity: n.velocity }).collect();
            patterns.push(Arc::new(Pattern { id, name: if many { format!("{} {voice}", q.name) } else { q.name.clone() }, length: q.length, notes, theme: None }));
            parts.entry(q.id).or_default().push((*c, id));
        }
    }

    // Who uses which strip decides where a track can take its place.
    let feeds = |id: Id| o.mixer.iter().any(|t| t.output == Some(id) || t.sends.iter().any(|s| s.to == id));
    let rows_into = |id: Id| { let mut l: Vec<Id> = o.clips.iter().filter(|c| matches!(c.content, OldContent::Audio { output, .. } if output == id)).map(|c| c.track).collect(); l.sort(); l.dedup(); l };
    let played_by = |id: Id| o.channels.iter().filter(|c| c.output == id).count();
    let moves = |id: Id, whole: bool| o.automation.iter().any(|a| match a.target {
        OldTarget::ChannelGain { channel } | OldTarget::ChannelPan { channel } => channel == id,
        OldTarget::TrackGain { track } | OldTarget::TrackPan { track } => whole && track == id,
        _ => false,
    });
    let mut merged: HashMap<Id, Id> = HashMap::new();
    let mut tracks: HashMap<Id, Track> = HashMap::new();
    for c in &o.channels {
        let strip = o.mixer.iter().find(|m| m.id == c.output);
        let quiet = c.gain_db == 0.0 && c.pan == 0.0;
        let own = strip.filter(|m| {
            m.id != MASTER && !feeds(m.id) && played_by(m.id) == 1 && rows_into(m.id).is_empty() && !moves(c.id, false)
                // Two levels can become one unless something in between reacts to how loud it is.
                && (quiet || (!moves(m.id, true) && (c.pan == 0.0 || m.pan == 0.0 && m.effects.is_empty()) && m.effects.iter().all(|e| matches!(*e.kind, EffectKind::Eq { .. } | EffectKind::Reverb { .. } | EffectKind::Delay { .. } | EffectKind::Chorus { .. } | EffectKind::Stereo { .. }))))
        });
        let mut t = Track { id: c.id, name: c.name.clone(), color: c.color, source: Source::Instrument(c.instrument.clone()), gain_db: c.gain_db, pan: c.pan, mute: c.mute, solo: c.solo, effects: vec![], sends: vec![], output: Some(strip.map_or(MASTER, |m| m.id)), layer: None, frozen: false };
        if let Some(m) = own {
            merged.insert(m.id, c.id);
            (t.gain_db, t.pan, t.mute, t.solo) = (t.gain_db + m.gain_db, t.pan + m.pan, t.mute || m.mute, t.solo || m.solo);
            (t.effects, t.sends, t.output) = (m.effects.clone(), m.sends.clone(), m.output);
        }
        tracks.insert(c.id, t);
    }

    // Rows keep their order. Each gives way to the instruments and recordings on it.
    let alone = o.tracks.iter().any(|t| t.solo);
    let silent = |row: Id| o.tracks.iter().find(|t| t.id == row).is_some_and(|t| t.mute || (alone && !t.solo));
    let mut order: Vec<Id> = vec![];
    let mut clips = vec![];
    for row in &o.tracks {
        let mut sounds: HashMap<Id, Id> = HashMap::new();
        let mut here: Vec<Id> = vec![];
        for c in o.clips.iter().filter(|c| c.track == row.id) {
            let clip = |id, track, content| Clip { id, track, start: c.start, length: c.length, offset: c.offset, mute: c.mute || silent(row.id), content };
            match &c.content {
                OldContent::Pattern { pattern } => {
                    for (i, (channel, q)) in parts.get(pattern).into_iter().flatten().enumerate() {
                        clips.push(clip(if i == 0 { c.id } else { new_id() }, *channel, Content::Pattern { pattern: *q }));
                        here.push(*channel);
                    }
                }
                OldContent::Audio { path, seconds, gain_db, fade_in, fade_out, output, semitones } => {
                    let track = *sounds.entry(*output).or_insert_with(|| {
                        let free = *output != MASTER && !feeds(*output) && played_by(*output) == 0 && rows_into(*output).len() == 1;
                        let mut t = Track { id: *output, name: row.name.clone(), color: row.color, source: Source::Recordings, gain_db: 0.0, pan: 0.0, mute: false, solo: false, effects: vec![], sends: vec![], output: Some(*output), layer: None, frozen: false };
                        match o.mixer.iter().find(|m| free && m.id == *output) {
                            Some(m) => {
                                merged.insert(m.id, m.id);
                                (t.gain_db, t.pan, t.mute, t.solo) = (m.gain_db, m.pan, m.mute, m.solo);
                                (t.effects, t.sends, t.output) = (m.effects.clone(), m.sends.clone(), m.output);
                            }
                            None => t.id = new_id(),
                        }
                        let id = t.id;
                        tracks.insert(id, t);
                        id
                    });
                    clips.push(clip(c.id, track, Content::Audio { path: path.clone(), seconds: *seconds, gain_db: *gain_db, fade_in: *fade_in, fade_out: *fade_out, semitones: *semitones, reverse: false, effects: vec![] }));
                    here.push(track);
                }
            }
        }
        here.sort_by_key(|t| (o.channels.iter().position(|c| c.id == *t).unwrap_or(usize::MAX), *t));
        here.dedup();
        if let [one] = here[..] && !order.contains(&one) && let Some(t) = tracks.get_mut(&one) { t.color = row.color }
        for t in here { if !order.contains(&t) { order.push(t) } }
    }
    order.extend(o.channels.iter().map(|c| c.id).filter(|c| !order.contains(c)).collect::<Vec<_>>());

    let goes = |id: Id| merged.get(&id).copied().unwrap_or(id);
    let automation = o.automation.drain(..).map(|a| Automation {
        id: a.id,
        target: match a.target {
            OldTarget::ChannelGain { channel } => Target::TrackGain { track: channel },
            OldTarget::ChannelPan { channel } => Target::TrackPan { track: channel },
            OldTarget::TrackGain { track } => Target::TrackGain { track: goes(track) },
            OldTarget::TrackPan { track } => Target::TrackPan { track: goes(track) },
            OldTarget::SendGain { track, to } => Target::SendGain { track: goes(track), to },
            OldTarget::EffectMix { effect } => Target::EffectMix { effect },
            OldTarget::PluginParam { owner, param } => Target::PluginParam { owner, param },
        },
        points: a.points,
    }).collect();
    let bus = |m: Strip| Track { id: m.id, name: m.name, color: m.color, source: Source::Bus, gain_db: m.gain_db, pan: m.pan, mute: m.mute, solo: m.solo, effects: m.effects, sends: m.sends, output: m.output, layer: None, frozen: false };
    let (master, buses): (Vec<Track>, Vec<Track>) = o.mixer.into_iter().filter(|m| !merged.contains_key(&m.id)).map(bus).partition(|t| t.id == MASTER);
    let mut all: Vec<Track> = master.into_iter().chain(order.iter().filter_map(|t| tracks.remove(t))).chain(buses).collect();
    // Names tell tracks apart, and a strip often had the name of its instrument.
    let names: Vec<String> = all.iter().filter(|t| t.source != Source::Bus).map(|t| t.name.clone()).collect();
    all.iter_mut().filter(|t| t.source == Source::Bus && names.contains(&t.name)).for_each(|t| t.name += " (shared)");
    let mut p = Project { format: FORMAT, name: o.name, author: o.author, notes: o.notes, tempo: o.tempo, beats_per_bar: o.beats_per_bar, key: o.key, tracks: all, layers: vec![], recipes: vec![], origins: vec![], style: None, scenes: vec![], runs: vec![], patterns, clips, comments: vec![], automation, markers: o.markers, exits: vec![], orders: vec![], ask: false, choices: vec![], versions: vec![], loop_range: o.loop_range, next_id: next };
    p.tidy();
    p
}
