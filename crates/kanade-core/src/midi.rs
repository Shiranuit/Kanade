//! Standard MIDI files in and out.

use midly::num::{u4, u7, u15, u24, u28};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

use crate::{Id, Note, Project, Result, TempoPoint, fail};

pub struct MidiPart {
    pub name: String,
    pub midi_channel: u8,
    pub program: u8,
    pub notes: Vec<Note>,
}

pub struct MidiSong {
    pub parts: Vec<MidiPart>,
    pub tempo: Vec<TempoPoint>,
    pub beats_per_bar: u32,
}

pub fn read(data: &[u8]) -> Result<MidiSong> {
    let smf = Smf::parse(data).map_err(|e| crate::Error(format!("This MIDI file cannot be read: {e}")))?;
    let Timing::Metrical(ppq) = smf.header.timing else { return fail("MIDI files counted in film frames are not supported") };
    let ppq = ppq.as_int().max(1) as f64;
    let mut song = MidiSong { parts: vec![], tempo: vec![], beats_per_bar: 4 };
    for track in &smf.tracks {
        let (mut tick, mut name, mut programs) = (0u64, String::new(), [0u8; 16]);
        let mut open: Vec<(u8, u8, f64, u8)> = vec![];
        let mut done: Vec<(u8, Note)> = vec![];
        for event in track {
            tick += event.delta.as_int() as u64;
            let beat = tick as f64 / ppq;
            match event.kind {
                TrackEventKind::Meta(MetaMessage::TrackName(n)) => name = String::from_utf8_lossy(n).trim().to_string(),
                TrackEventKind::Meta(MetaMessage::Tempo(t)) if t.as_int() > 0 => song.tempo.push(TempoPoint { beat, bpm: (60_000_000.0 / t.as_int() as f64 * 1000.0).round() / 1000.0 }),
                TrackEventKind::Meta(MetaMessage::TimeSignature(n, d, ..)) if beat == 0.0 => {
                    let beats = n as f64 * 4.0 / 2f64.powi(d as i32);
                    song.beats_per_bar = beats.round().max(1.0) as u32;
                }
                TrackEventKind::Midi { channel, message } => {
                    let c = channel.as_int();
                    let mut close = |key: u8, open: &mut Vec<(u8, u8, f64, u8)>| {
                        if let Some(i) = open.iter().position(|o| o.0 == c && o.1 == key) {
                            let (_, pitch, start, velocity) = open.remove(i);
                            done.push((c, Note { start, length: (beat - start).max(1.0 / 64.0), pitch, velocity }));
                        }
                    };
                    match message {
                        MidiMessage::ProgramChange { program } => programs[c as usize] = program.as_int(),
                        MidiMessage::NoteOn { key, vel } if vel > 0 => open.push((c, key.as_int(), beat, vel.as_int())),
                        MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => close(key.as_int(), &mut open),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        for c in 0..16 {
            let notes: Vec<Note> = done.iter().filter(|d| d.0 == c).map(|d| d.1).collect();
            if !notes.is_empty() {
                let name = if name.is_empty() { if c == 9 { "Drums".into() } else { format!("Part {}", song.parts.len() + 1) } } else { name.clone() };
                song.parts.push(MidiPart { name, midi_channel: c, program: programs[c as usize], notes });
            }
        }
    }
    song.tempo.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    if song.tempo.first().is_none_or(|t| t.beat > 0.0) {
        song.tempo.insert(0, TempoPoint { beat: 0.0, bpm: 120.0 });
    }
    Ok(song)
}

/// Every note of the song with the track that plays it: clips placed, trimmed and repeated.
/// Notes of muted clips are left out, those of muted tracks are not.
pub fn song_notes(p: &Project) -> Vec<(Id, Note)> {
    let mut out = vec![];
    for clip in p.clips.iter().filter(|c| !c.mute) {
        let Some(Ok(q)) = clip.pattern().map(|q| p.pattern(q)) else { continue };
        let mut here = vec![];
        place(&q.notes, q.length, clip.start, clip.length, clip.offset, &mut here);
        out.extend(here.into_iter().map(|n| (clip.track, n)));
    }
    out.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
    out
}

/// Only the notes that are meant to be heard, without their tracks.
pub fn heard(p: &Project) -> Vec<Note> {
    song_notes(p).into_iter().filter(|n| p.track(n.0).is_ok_and(|t| !p.is_muted(t) && !t.instrument().is_some_and(|i| i.is_drums()))).map(|n| n.1).collect()
}

/// Lays a pattern into a clip. A clip longer than its pattern repeats it.
pub fn place(notes: &[Note], pattern_length: f64, start: f64, length: f64, offset: f64, out: &mut Vec<Note>) {
    if pattern_length <= 0.0 || length <= 0.0 {
        return;
    }
    let first = (offset / pattern_length).floor() as i64;
    let last = ((offset + length) / pattern_length).ceil() as i64;
    for turn in first..last {
        let shift = start - offset + turn as f64 * pattern_length;
        for n in notes {
            let at = n.start + shift;
            if n.start < pattern_length && at >= start - 1e-9 && at < start + length - 1e-9 {
                out.push(Note { start: at, length: n.length.min(start + length - at), ..*n });
            }
        }
    }
}

pub fn write(p: &Project) -> Vec<u8> {
    const PPQ: f64 = 960.0;
    let tick = |beat: f64| (beat.max(0.0) * PPQ).round() as u32;
    let finish = |mut events: Vec<(u32, u8, TrackEventKind<'static>)>| -> Vec<TrackEvent<'static>> {
        events.sort_by_key(|e| (e.0, e.1));
        let mut last = 0;
        let mut out: Vec<TrackEvent> = events
            .into_iter()
            .map(|(t, _, kind)| {
                let delta = u28::new(t - last);
                last = t;
                TrackEvent { delta, kind }
            })
            .collect();
        out.push(TrackEvent { delta: u28::new(0), kind: TrackEventKind::Meta(MetaMessage::EndOfTrack) });
        out
    };
    let names: Vec<Vec<u8>> = p.rows().map(|c| c.name.clone().into_bytes()).collect();
    let mut tracks = vec![];
    let mut head: Vec<(u32, u8, TrackEventKind<'static>)> = vec![(0, 0, TrackEventKind::Meta(MetaMessage::TimeSignature(p.beats_per_bar as u8, 2, 24, 8)))];
    head.extend(p.tempo.iter().map(|t| (tick(t.beat), 1, TrackEventKind::Meta(MetaMessage::Tempo(u24::new((60_000_000.0 / t.bpm).round() as u32))))));
    tracks.push(finish(head));
    let notes = song_notes(p);
    let mut named = vec![];
    for (i, c) in p.rows().enumerate() {
        let channel = u4::new(if i % 15 >= 9 { i % 15 + 1 } else { i % 15 } as u8);
        let mut events = vec![];
        for (_, n) in notes.iter().filter(|n| n.0 == c.id && !c.mute) {
            let (key, vel) = (u7::new(n.pitch), u7::new(n.velocity.clamp(1, 127)));
            events.push((tick(n.start), 2, TrackEventKind::Midi { channel, message: MidiMessage::NoteOn { key, vel } }));
            events.push((tick(n.end()).max(tick(n.start) + 1), 1, TrackEventKind::Midi { channel, message: MidiMessage::NoteOff { key, vel: u7::new(0) } }));
        }
        if !events.is_empty() {
            tracks.push(finish(events));
            named.push((tracks.len() - 1, i));
        }
    }
    let mut smf: Smf<'_> = Smf::new(Header::new(Format::Parallel, Timing::Metrical(u15::new(PPQ as u16))));
    smf.tracks = tracks.into_iter().map(|t| t.into_iter().collect()).collect();
    for (track, i) in named {
        smf.tracks[track].insert(0, TrackEvent { delta: u28::new(0), kind: TrackEventKind::Meta(MetaMessage::TrackName(&names[i])) });
    }
    let mut out = vec![];
    smf.write_std(&mut out).expect("writing to memory cannot fail");
    out
}

/// Adds each part of a MIDI file as a track with a pattern. `instrument` chooses its sound.
pub fn import(p: &mut Project, song: MidiSong, mut instrument: impl FnMut(&MidiPart) -> crate::Instrument) -> Result<Vec<Id>> {
    if song.parts.is_empty() {
        return fail("This MIDI file has no notes");
    }
    if p.clips.is_empty() && p.patterns.is_empty() {
        p.tempo = song.tempo;
        p.beats_per_bar = song.beats_per_bar;
    }
    let bar = p.beats_per_bar as f64;
    song.parts.into_iter().map(|part| {
        let sound = instrument(&part);
        let track = p.add_instrument(&part.name, sound);
        let end = part.notes.iter().map(Note::end).fold(0.0, f64::max);
        let length = (end / bar).ceil().max(1.0) * bar;
        let name = p.free_name(&part.name);
        let pattern = p.add_pattern(&name, length);
        let q = p.pattern_mut(pattern)?;
        q.notes = part.notes;
        q.sort();
        p.add_clip(track, 0.0, length, crate::Content::Pattern { pattern })?;
        Ok(track)
    }).collect()
}
