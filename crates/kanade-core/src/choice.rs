//! Several alternatives for a part of a song, of which one is heard, and variations of notes.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::theory::Key;
use crate::{Clip, Content, Error, Id, Note, Pattern, Project, Result, fail};

/// One way a part can be.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alternative {
    pub name: String,
    /// Empty for the one that is heard: its clips are in the song.
    pub clips: Vec<Clip>,
}

/// Some bars of some tracks, with everything that could be there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub id: Id,
    pub name: String,
    pub tracks: Vec<Id>,
    pub from: f64,
    pub to: f64,
    /// Which one is heard.
    pub now: usize,
    pub options: Vec<Alternative>,
}

impl Project {
    pub fn choice(&self, id: Id) -> Result<&Choice> {
        self.choices.iter().find(|c| c.id == id).ok_or_else(|| Error(format!("There are no alternatives {id}")))
    }
    pub fn choice_mut(&mut self, id: Id) -> Result<&mut Choice> {
        self.choices.iter_mut().find(|c| c.id == id).ok_or_else(|| Error(format!("There are no alternatives {id}")))
    }

    /// Takes everything out of some bars of some tracks. What crosses their edges is cut there.
    pub fn clear_area(&mut self, tracks: &[Id], from: f64, to: f64) -> Vec<Clip> {
        for edge in [from, to] {
            let over: Vec<Id> = self.clips.iter().filter(|c| tracks.contains(&c.track) && c.start < edge - 1e-6 && c.end() > edge + 1e-6).map(|c| c.id).collect();
            for id in over { let _ = self.cut_clip(id, edge); }
        }
        let (out, stay) = std::mem::take(&mut self.clips).into_iter().partition(|c| tracks.contains(&c.track) && c.start >= from - 1e-6 && c.end() <= to + 1e-6);
        self.clips = stay;
        out
    }
    /// Clips with numbers and notes of their own, so that a change to one leaves the others alone.
    fn doubled(&mut self, clips: &[Clip], name: &str) -> Vec<Clip> {
        let mut made: Vec<(Id, Id)> = vec![];
        clips.iter().map(|c| {
            let mut c = c.clone();
            c.id = self.new_id();
            for e in c.effects_mut().into_iter().flatten() { e.id = self.next_id; self.next_id += 1; }
            if let Content::Pattern { pattern } = &mut c.content {
                let new = made.iter().find(|m| m.0 == *pattern).map(|m| m.1).unwrap_or_else(|| {
                    let id = self.new_id();
                    if let Ok(q) = self.pattern(*pattern).cloned() {
                        let title = self.free_name(&format!("{} ({name})", q.name));
                        self.patterns.push(Arc::new(Pattern { id, name: title, ..(*q).clone() }));
                    }
                    made.push((*pattern, id));
                    id
                });
                *pattern = new;
            }
            c
        }).collect()
    }

    /// Lets some bars of some tracks have alternatives. What is there now is the first.
    pub fn add_choice(&mut self, name: &str, tracks: Vec<Id>, from: f64, to: f64) -> Result<Id> {
        if tracks.is_empty() || !(from >= 0.0 && to > from && to.is_finite()) { return fail("Alternatives need tracks and a stretch of time") }
        for t in &tracks { if self.track(*t)?.is_bus() { return fail(format!("Nothing is placed on {}, so there is nothing to choose", self.track(*t)?.name)) } }
        if let Some(c) = self.choices.iter().find(|c| c.from < to - 1e-6 && c.to > from + 1e-6 && c.tracks.iter().any(|t| tracks.contains(t))) { return fail(format!("This place has alternatives already: {}", c.name)) }
        let id = self.new_id();
        self.choices.push(Choice { id, name: name.into(), tracks, from, to, now: 0, options: vec![Alternative { name: "First".into(), clips: vec![] }] });
        Ok(id)
    }
    /// Another alternative, which is then heard. It begins as a copy of the present one, or empty.
    pub fn add_option(&mut self, choice: Id, name: &str, empty: bool) -> Result<usize> {
        let c = self.choice(choice)?.clone();
        let old = self.clear_area(&c.tracks, c.from, c.to);
        let new = if empty { vec![] } else { self.doubled(&old, name) };
        self.clips.extend(new);
        let c = self.choice_mut(choice)?;
        c.options[c.now].clips = old;
        c.options.push(Alternative { name: name.into(), clips: vec![] });
        c.now = c.options.len() - 1;
        Ok(c.now)
    }
    /// Another alternative made of notes, for one track.
    pub fn add_notes_option(&mut self, choice: Id, name: &str, notes: Vec<Note>) -> Result<usize> {
        let i = self.add_option(choice, name, true)?;
        let c = self.choice(choice)?;
        let (track, from, length, title) = (c.tracks[0], c.from, c.to - c.from, format!("{} ({name})", c.name));
        let q = self.add_pattern(&self.free_name(&title), length);
        self.pattern_mut(q)?.notes = notes;
        self.add_clip(track, from, length, Content::Pattern { pattern: q })?;
        Ok(i)
    }
    /// Variations of the notes of the present alternative, each as one of its own. The present one stays.
    pub fn add_variations(&mut self, choice: Id, count: usize, much: f64, seed: u64) -> Result<()> {
        let base = self.choice(choice)?.now;
        let bar = self.beats_per_bar as f64;
        for i in 0..count {
            self.switch(choice, base)?;
            let names: Vec<String> = self.choice(choice)?.options.iter().map(|o| o.name.clone()).collect();
            let name = (1..).map(|n| format!("Variation {n}")).find(|n| !names.contains(n)).unwrap_or_default();
            self.add_option(choice, &name, false)?;
            let c = self.choice(choice)?.clone();
            let mut inside: Vec<(Id, Id)> = self.clips.iter().filter(|x| c.tracks.contains(&x.track) && x.start >= c.from - 1e-6 && x.end() <= c.to + 1e-6).filter_map(|x| Some((x.pattern()?, x.track))).collect();
            inside.sort_by_key(|x| x.0);
            inside.dedup_by_key(|x| x.0);
            if inside.iter().all(|x| self.pattern(x.0).is_ok_and(|q| q.notes.is_empty())) { self.remove_option(choice, c.now)?; return fail("There are no notes to make variations of") }
            for (q, track) in inside {
                let drums = self.track(track)?.instrument().is_some_and(|i| i.is_drums());
                let key = self.key.or_else(|| crate::theory::guess_keys(&self.pattern(q).map(|q| q.notes.clone()).unwrap_or_default()).first().map(|k| k.0));
                let q = self.pattern_mut(q)?;
                q.notes = vary(&q.notes, q.length, bar, key, drums, much, seed.wrapping_mul(1009).wrapping_add(i as u64 * 31 + track as u64));
            }
        }
        self.switch(choice, base)
    }
    pub fn switch(&mut self, choice: Id, to: usize) -> Result<()> {
        let c = self.choice(choice)?.clone();
        if to >= c.options.len() { return fail(format!("{} has {} alternatives", c.name, c.options.len())) }
        if to == c.now { return Ok(()) }
        let old = self.clear_area(&c.tracks, c.from, c.to);
        let c = self.choice_mut(choice)?;
        c.options[c.now].clips = old;
        let new = std::mem::take(&mut c.options[to].clips);
        c.now = to;
        self.clips.extend(new);
        Ok(())
    }
    pub fn remove_option(&mut self, choice: Id, i: usize) -> Result<()> {
        let c = self.choice(choice)?;
        if i >= c.options.len() { return fail(format!("{} has {} alternatives", c.name, c.options.len())) }
        if c.options.len() == 1 { return self.keep_choice(choice) }
        if c.now == i { self.switch(choice, if i > 0 { i - 1 } else { 1 })? }
        let c = self.choice_mut(choice)?;
        let gone = c.options.remove(i);
        if c.now > i { c.now -= 1 }
        self.forget(&gone.clips);
        Ok(())
    }
    /// Decides for the one that is heard. The others are gone.
    pub fn keep_choice(&mut self, choice: Id) -> Result<()> {
        let c = self.choice(choice)?.clone();
        self.choices.retain(|x| x.id != choice);
        c.options.iter().for_each(|o| self.forget(&o.clips));
        Ok(())
    }
    /// Notes of clips that are gone, unless they are used elsewhere.
    fn forget(&mut self, clips: &[Clip]) {
        for q in clips.iter().filter_map(|c| c.pattern()) { if !self.is_used(q) { self.patterns.retain(|x| x.id != q) } }
        self.tidy();
    }
    /// Is a pattern placed anywhere, heard or as an alternative?
    pub fn is_used(&self, pattern: Id) -> bool {
        self.clips.iter().chain(self.choices.iter().flat_map(|c| &c.options).flat_map(|o| &o.clips)).any(|c| c.pattern() == Some(pattern))
    }
}

/// Chance that gives the same results for the same start.
pub struct Dice(u64);

impl Dice {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0xd1b5_4a32_d192_ed03)
    }
    /// From 0 up to 1.
    pub fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn chance(&mut self, of: f64) -> bool {
        self.roll() < of
    }
}

/// Notes like these, but different. `much` goes from 0 to 1. The first and the last stay, and so does what falls on
/// the beginning of a bar unless much is asked for. Drums keep their sounds.
pub fn vary(notes: &[Note], length: f64, bar: f64, key: Option<Key>, drums: bool, much: f64, seed: u64) -> Vec<Note> {
    let mut d = Dice::new(seed);
    let much = much.clamp(0.0, 1.0);
    let mut old = notes.to_vec();
    old.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    let step = |pitch: u8, up: bool| -> u8 {
        let to = |n: i32| (pitch as i32 + if up { n } else { -n }).clamp(0, 127) as u8;
        (1..=4).map(to).find(|p| key.is_none_or(|k| k.contains(*p))).unwrap_or(to(2))
    };
    let mut out: Vec<Note> = vec![];
    let last = old.len().saturating_sub(1);
    for (i, n) in old.iter().enumerate() {
        let mut n = *n;
        n.velocity = (n.velocity as f64 + (d.roll() - 0.5) * 30.0 * much).clamp(1.0, 127.0) as u8;
        let strong = n.start.rem_euclid(bar) < 1e-6;
        let alone = !old.iter().enumerate().any(|(j, x)| j != i && (x.start - n.start).abs() < 1e-6);
        let much = if i == 0 || i == last { 0.0 } else if strong { much * 0.35 } else { much };
        if drums {
            if d.chance(much * 0.3) { continue }
            if n.length >= 0.5 && d.chance(much * 0.3) { out.push(Note { start: n.start + n.length.min(1.0) / 2.0, velocity: (n.velocity as f64 * 0.55) as u8 + 1, ..n }) }
            out.push(n);
            continue;
        }
        if alone && d.chance(much * 0.15) && let Some(before) = out.last_mut() && (before.start + before.length - n.start).abs() < 0.3 {
            // Rests on the note before.
            before.length = n.start + n.length - before.start;
            continue;
        }
        if alone && d.chance(much * 0.45) { n.pitch = step(n.pitch, d.chance(0.5)) }
        if n.length >= 1.0 && d.chance(much * 0.4) {
            let part = if n.length >= 2.0 && d.chance(0.5) { n.length * 0.75 } else { n.length / 2.0 };
            let next = Note { start: n.start + part, length: n.length - part, pitch: step(n.pitch, d.chance(0.5)), velocity: (n.velocity as f64 * 0.85) as u8 + 1 };
            n.length = part;
            out.extend([n, next]);
            continue;
        }
        if alone && !strong && n.start >= 0.5 && d.chance(much * 0.2) && !out.last().is_some_and(|b| b.start > n.start - 0.5 - 1e-6) {
            // A little early, and longer for it.
            if let Some(b) = out.last_mut() && b.start + b.length > n.start - 0.5 { b.length = n.start - 0.5 - b.start }
            (n.start, n.length) = (n.start - 0.5, n.length + 0.5);
        }
        out.push(n);
    }
    out.retain(|n| n.start < length && n.length > 0.02);
    out.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    out
}
