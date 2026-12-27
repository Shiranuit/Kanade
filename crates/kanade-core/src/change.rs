//! What two versions of a song differ in, one part at a time, and how to take single parts over.

use crate::{Automation, Clip, Content, Effect, Id, Note, Pattern, Project, Result, Source, Target, fail};

/// Something that can be taken over by itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// Name, author, notes, style sheet.
    Details,
    Tempo,
    Key,
    /// Markers, places to leave, orders.
    Sections,
    Loop,
    Track(Id),
    /// In which order the tracks stand.
    Rows,
    Layer(Id),
    Pattern(Id),
    /// Some notes of a pattern: these go, and those come.
    Notes { pattern: Id, gone: Vec<Note>, new: Vec<Note> },
    /// What is placed on a track.
    Clips(Id),
    Automation(Id),
    Comment(Id),
    /// Scenes and runs of them.
    Scenes,
    Choice(Id),
    Recipes,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub part: Part,
    pub text: String,
    /// For showing it: the track it is about, and the beats.
    pub track: Option<Id>,
    pub beats: Option<(f64, f64)>,
}

/// Goes through what either list holds, by number.
fn pairs<'a, T: PartialEq>(old: &'a [T], new: &'a [T], id: impl Fn(&T) -> Id) -> Vec<(Id, Option<&'a T>, Option<&'a T>)> {
    let mut list: Vec<_> = new.iter().map(|n| (id(n), old.iter().find(|o| id(o) == id(n)), Some(n))).collect();
    list.extend(old.iter().filter(|o| !new.iter().any(|n| id(n) == id(o))).map(|o| (id(o), Some(o), None)));
    list.retain(|x| x.1 != x.2);
    list
}

/// Makes one member of a list what it is in another version.
fn take<T: Clone>(mine: &mut Vec<T>, new: &[T], is: impl Fn(&T) -> bool) {
    match (new.iter().find(|x| is(x)), mine.iter().position(&is)) {
        (Some(n), Some(i)) => mine[i] = n.clone(),
        (Some(n), None) => {
            let at = new.iter().position(&is).unwrap_or(mine.len()).min(mine.len());
            mine.insert(at, n.clone());
        }
        (None, Some(i)) => drop(mine.remove(i)),
        (None, None) => {}
    }
}

fn many(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

/// What notes were added and removed.
pub fn notes(old: &[Note], new: &[Note]) -> (Vec<Note>, Vec<Note>) {
    let without = |a: &[Note], b: &[Note]| {
        let mut b = b.to_vec();
        a.iter().filter(|n| match b.iter().position(|x| x == *n) { Some(i) => { b.swap_remove(i); false } None => true }).copied().collect::<Vec<_>>()
    };
    (without(new, old), without(old, new))
}

fn effects(old: &[Effect], new: &[Effect]) -> Vec<String> {
    pairs(old, new, |e| e.id).into_iter().map(|(_, a, b)| match (a, b) {
        (None, Some(e)) => format!("{} added", e.kind.name()),
        (Some(e), None) => format!("{} removed", e.kind.name()),
        (Some(a), Some(b)) if a.enabled != b.enabled => format!("{} switched {}", b.kind.name(), if b.enabled { "on" } else { "off" }),
        (_, Some(e)) => format!("{} set differently", e.kind.name()),
        _ => String::new(),
    }).collect()
}

fn db(x: f32) -> String {
    format!("{x:+.1} dB")
}

pub fn differences(old: &Project, new: &Project) -> Vec<Change> {
    let mut out = vec![];
    let mut say = |part, text: String, track, beats| out.push(Change { part, text, track, beats });
    let any = |id: Id| new.track(id).or(old.track(id)).map_or("?".into(), |t| t.name.clone());
    if (&old.name, &old.author, &old.notes, &old.style, &old.origins) != (&new.name, &new.author, &new.notes, &new.style, &new.origins) {
        say(Part::Details, if old.name != new.name { format!("The song is called {}", new.name) } else if old.style != new.style { format!("Style sheet: {}", new.style.as_deref().unwrap_or("none")) } else if old.origins != new.origins { "Where sounds come from".into() } else { "Author or notes".into() }, None, None);
    }
    if (&old.tempo, old.beats_per_bar) != (&new.tempo, new.beats_per_bar) {
        let of = |p: &Project| if p.tempo.len() == 1 { format!("{:.0} bpm", p.bpm()) } else { format!("{} tempos from {:.0} bpm", p.tempo.len(), p.bpm()) } + &(if old.beats_per_bar != new.beats_per_bar { format!(", {} beats per bar", p.beats_per_bar) } else { String::new() });
        say(Part::Tempo, format!("Tempo: {} instead of {}", of(new), of(old)), None, None);
    }
    if old.key != new.key {
        let of = |p: &Project| p.key.map_or("none".into(), |k| k.name());
        say(Part::Key, format!("Key: {} instead of {}", of(new), of(old)), None, None);
    }
    if (&old.markers, &old.exits, &old.orders) != (&new.markers, &new.exits, &new.orders) {
        say(Part::Sections, format!("Sections: {}", if new.markers.is_empty() { "none".into() } else { new.markers.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ") }), None, None);
    }
    if old.loop_range != new.loop_range { say(Part::Loop, if new.loop_range.is_some() { "Another part is looped".into() } else { "Nothing is looped".into() }, None, new.loop_range) }
    for (id, a, b) in pairs(&old.layers, &new.layers, |l| l.id) {
        let text = match (a, b) {
            (None, Some(l)) => format!("New layer {}", l.name),
            (Some(l), None) => format!("Layer {} removed", l.name),
            (Some(a), Some(b)) if a.gain_db != b.gain_db => format!("Layer {} {}", b.name, db(b.gain_db - a.gain_db)),
            (_, l) => format!("Layer {} changed", l.map_or("", |l| l.name.as_str())),
        };
        say(Part::Layer(id), text, None, None);
    }
    for (id, a, b) in pairs(&old.tracks, &new.tracks, |t| t.id) {
        let text = match (a, b) {
            (None, Some(t)) => format!("New {}track {}", if t.is_bus() { "shared " } else { "" }, t.name),
            (Some(t), None) => format!("Track {} removed", t.name),
            (Some(a), Some(b)) => {
                let mut l: Vec<String> = vec![];
                if a.name != b.name { l.push(format!("called {} before", a.name)) }
                match (&a.source, &b.source) { (Source::Instrument(x), Source::Instrument(y)) if x != y => l.push(if x.kind() == y.kind() { "sound changed".into() } else { "another instrument".into() }), (x, y) if x != y => l.push("another kind".into()), _ => {} }
                if a.gain_db != b.gain_db { l.push(db(b.gain_db - a.gain_db)) }
                if a.pan != b.pan { l.push("moved left or right".into()) }
                if a.mute != b.mute { l.push(if b.mute { "muted".into() } else { "no longer muted".into() }) }
                l.extend(effects(&a.effects, &b.effects));
                if a.sends != b.sends || a.output != b.output { l.push("sends changed".into()) }
                if a.layer != b.layer { l.push(b.layer.and_then(|i| new.layer(i).ok()).map_or("in no layer".into(), |l| format!("in layer {}", l.name))) }
                if l.is_empty() { l.push("switches changed".into()) }
                format!("{}: {}", b.name, l.join(", "))
            }
            _ => continue,
        };
        say(Part::Track(id), text, Some(id), None);
    }
    let order = |a: &Project, b: &Project| a.tracks.iter().map(|t| t.id).filter(|t| b.track(*t).is_ok()).collect::<Vec<_>>();
    if order(old, new) != order(new, old) { say(Part::Rows, "The tracks stand in another order".into(), None, None) }
    let (a, b): (Vec<Pattern>, Vec<Pattern>) = (old.patterns.iter().filter(|q| !new.patterns.iter().any(|x| x == *q)).map(|q| (**q).clone()).collect(), new.patterns.iter().filter(|q| !old.patterns.iter().any(|x| x == *q)).map(|q| (**q).clone()).collect());
    for (id, a, b) in pairs(&a, &b, |q| q.id) {
        let on = |p: &Project| p.clips.iter().find(|c| c.pattern() == Some(id)).map(|c| (c.track, c.start, c.end()));
        let place = on(new).or(on(old));
        let text = match (a, b) {
            (None, Some(q)) => format!("New notes {} ({})", q.name, many(q.notes.len(), "note")),
            (Some(q), None) => format!("Notes {} removed", q.name),
            (Some(a), Some(b)) => {
                let (plus, minus) = notes(&a.notes, &b.notes);
                let l: Vec<String> = [(plus.len(), "new note"), (minus.len(), "note gone")].into_iter().filter(|x| x.0 > 0).map(|(n, w)| if w == "note gone" { format!("{} gone", many(n, "note")) } else { many(n, w) }).chain((a.length != b.length).then(|| "another length".into())).chain((a.name != b.name).then(|| format!("called {} before", a.name))).chain((a.swell != b.swell).then(|| if b.swell.is_empty() { "no swell any more" } else { "another swell" }.into())).collect();
                format!("{}: {}", b.name, if l.is_empty() { "changed".into() } else { l.join(", ") })
            }
            _ => continue,
        };
        say(Part::Pattern(id), text, place.map(|x| x.0), place.map(|x| (x.1, x.2)));
    }
    let mut tracks: Vec<Id> = old.clips.iter().chain(&new.clips).map(|c| c.track).collect();
    tracks.sort();
    tracks.dedup();
    for t in tracks {
        let of = |p: &Project| p.clips.iter().filter(|c| c.track == t).cloned().collect::<Vec<Clip>>();
        let (a, b) = (of(old), of(new));
        let list = pairs(&a, &b, |c| c.id);
        if list.is_empty() { continue }
        let n = |f: &dyn Fn(&(Id, Option<&Clip>, Option<&Clip>)) -> bool| list.iter().filter(|x| f(x)).count();
        let words = [(n(&|x| x.1.is_none()), "placed"), (n(&|x| x.2.is_none()), "taken away"), (n(&|x| x.1.is_some() && x.2.is_some()), "changed")];
        let l: Vec<String> = words.into_iter().filter(|x| x.0 > 0).map(|(n, w)| format!("{} {w}", many(n, "block"))).collect();
        let ends = list.iter().flat_map(|x| x.1.into_iter().chain(x.2)).fold((f64::MAX, 0f64), |r, c| (r.0.min(c.start), r.1.max(c.end())));
        say(Part::Clips(t), format!("{}: {}", any(t), l.join(", ")), Some(t), Some(ends));
    }
    for (id, a, b) in pairs(&old.automation, &new.automation, |x| x.id) {
        let of = |x: &Automation| match x.target {
            Target::TrackGain { track } => (format!("Level of {}", any(track)), Some(track)),
            Target::TrackPan { track } => (format!("Left and right of {}", any(track)), Some(track)),
            Target::LayerGain { layer } => (format!("Level of layer {}", new.layer(layer).or(old.layer(layer)).map_or("?", |l| l.name.as_str())), None),
            Target::SendGain { track, .. } => (format!("Send of {}", any(track)), Some(track)),
            Target::EffectMix { .. } => ("An effect".into(), None),
            Target::PluginParam { .. } => ("A plugin setting".into(), None),
        };
        let Some((what, track)) = b.or(a).map(of) else { continue };
        say(Part::Automation(id), format!("{what} {}", if b.is_none() { "no longer changes over time" } else { "changes over time" }), track, b.or(a).and_then(|x| Some((x.points.first()?.0, x.points.last()?.0))));
    }
    for (id, a, b) in pairs(&old.comments, &new.comments, |c| c.id) {
        let c = b.or(a);
        say(Part::Comment(id), format!("Comment: {}", c.and_then(|c| c.thread.last()).map_or(String::new(), |r| r.text.chars().take(60).collect())), c.and_then(|c| c.spot.tracks.first().copied()), c.map(|c| (c.spot.from, c.spot.to)));
    }
    if (&old.scenes, &old.runs) != (&new.scenes, &new.runs) { say(Part::Scenes, format!("Scenes: {}", new.scenes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")), None, None) }
    for (id, a, b) in pairs(&old.choices, &new.choices, |c| c.id) {
        if let Some(c) = b.or(a) { say(Part::Choice(id), format!("Alternatives for {}{}", c.name, if b.is_none() { " removed" } else { "" }), c.tracks.first().copied(), Some((c.from, c.to))) }
    }
    if old.recipes != new.recipes { say(Part::Recipes, "Export recipes".into(), None, None) }
    out
}

impl Part {
    /// The same the other way round, for taking it back.
    pub fn back(&self) -> Self {
        match self {
            Self::Notes { pattern, gone, new } => Self::Notes { pattern: *pattern, gone: new.clone(), new: gone.clone() },
            x => x.clone(),
        }
    }
}

/// Those notes that a new one takes the place of: one at the same time, of the same or the nearest height.
pub fn replaced(new: &Note, gone: &[Note]) -> Option<Note> {
    let near = |n: &&Note| (n.pitch as i32 - new.pitch as i32).abs();
    gone.iter().filter(|n| n.pitch == new.pitch && n.start < new.end() - 1e-6 && n.end() > new.start + 1e-6).min_by(|a, b| (a.start - new.start).abs().total_cmp(&(b.start - new.start).abs()))
        .or_else(|| gone.iter().filter(|n| (n.start - new.start).abs() < 1e-6).min_by_key(near)).copied()
}

impl Project {
    /// Makes one part what it is in `new`, where it differs from `old`. Whatever else has changed here since stays.
    /// Parts it cannot do without come along, such as the track of new notes.
    pub fn take_over(&mut self, old: &Project, new: &Project, part: &Part) -> Result<()> {
        self.next_id = self.next_id.max(new.next_id);
        macro_rules! fields { ($a:expr, $b:expr, $c:expr; $($f:ident)*) => {{ $(if $b.$f != $c.$f { $a.$f = $c.$f.clone() })* }} }
        match part {
            Part::Details => fields!(self, old, new; name author notes style origins),
            Part::Tempo => fields!(self, old, new; tempo beats_per_bar),
            Part::Key => fields!(self, old, new; key),
            Part::Sections => fields!(self, old, new; markers exits orders),
            Part::Loop => fields!(self, old, new; loop_range),
            Part::Recipes => fields!(self, old, new; recipes),
            Part::Scenes => {
                fields!(self, old, new; scenes runs);
                for l in new.scenes.iter().flat_map(|s| &s.levels) { if self.layer(l.layer).is_err() { take(&mut self.layers, &new.layers, |x| x.id == l.layer) } }
            }
            Part::Rows => {
                let place = |id: Id| new.tracks.iter().position(|t| t.id == id);
                // Tracks the other version does not know keep to the one above them.
                let mut last = 0;
                let keys: Vec<(Id, usize)> = self.tracks.iter().map(|t| { if let Some(i) = place(t.id) { last = i } (t.id, last) }).collect();
                self.tracks.sort_by_key(|t| keys.iter().find(|k| k.0 == t.id).map(|k| (t.is_bus() && t.id != crate::MASTER, k.1)));
            }
            Part::Layer(id) => take(&mut self.layers, &new.layers, |x| x.id == *id),
            Part::Automation(id) => take(&mut self.automation, &new.automation, |x| x.id == *id),
            Part::Comment(id) => take(&mut self.comments, &new.comments, |x| x.id == *id),
            Part::Choice(id) => {
                if let Some(c) = new.choices.iter().find(|c| c.id == *id) {
                    for t in &c.tracks { self.bring(new, *t) }
                    for q in c.options.iter().flat_map(|o| &o.clips).filter_map(|c| c.pattern()) { if self.pattern(q).is_err() { take(&mut self.patterns, &new.patterns, |x| x.id == q) } }
                }
                take(&mut self.choices, &new.choices, |x| x.id == *id);
            }
            Part::Pattern(id) => match (old.pattern(*id), new.pattern(*id), self.pattern(*id).is_ok()) {
                (_, Err(_), true) => self.remove_pattern(*id)?,
                (Ok(a), Ok(b), true) => {
                    let (plus, minus) = notes(&a.notes, &b.notes);
                    let q = self.pattern_mut(*id)?;
                    fields!(q, a, b; name length theme swell);
                    for n in minus { if let Some(i) = q.notes.iter().position(|x| *x == n) { q.notes.remove(i); } }
                    // Some may be here already, when parts of this were taken before.
                    for n in plus { if !q.notes.contains(&n) { q.notes.push(n) } }
                    q.sort();
                }
                (_, Ok(_), false) => {
                    take(&mut self.patterns, &new.patterns, |x| x.id == *id);
                    // Without a place they would not be heard.
                    for c in new.clips.iter().filter(|c| c.pattern() == Some(*id)) {
                        if self.clip(c.id).is_err() { self.bring(new, c.track); self.clips.push(c.clone()) }
                    }
                }
                _ => {}
            },
            Part::Notes { pattern, gone, new } => {
                let q = self.pattern_mut(*pattern)?;
                for n in gone { if let Some(i) = q.notes.iter().position(|x| x == n) { q.notes.remove(i); } }
                for n in new { if !q.notes.contains(n) { q.notes.push(*n) } }
                q.sort();
            }
            Part::Clips(track) => {
                let ids: Vec<Id> = old.clips.iter().chain(&new.clips).filter(|c| c.track == *track).map(|c| c.id).collect();
                let same = |id: Id| old.clips.iter().find(|c| c.id == id) == new.clips.iter().find(|c| c.id == id);
                for id in ids.into_iter().filter(|i| !same(*i)) {
                    if let Some(c) = new.clips.iter().find(|c| c.id == id) {
                        self.bring(new, c.track);
                        if let Content::Pattern { pattern } = c.content && self.pattern(pattern).is_err() { take(&mut self.patterns, &new.patterns, |x| x.id == pattern) }
                        take(&mut self.clips, &new.clips, |x| x.id == id);
                    } else {
                        self.remove_clips(&[id]);
                    }
                }
            }
            Part::Track(id) => match (old.track(*id), new.track(*id), self.track(*id).is_ok()) {
                (_, Err(_), true) => self.remove_track(*id)?,
                (_, Ok(_), false) => self.bring(new, *id),
                (Ok(a), Ok(b), true) => {
                    for x in b.sends.iter().map(|s| s.to).chain(b.output) { self.bring(new, x) }
                    if let Some(l) = b.layer && self.layer(l).is_err() { take(&mut self.layers, &new.layers, |x| x.id == l) }
                    let t = self.track_mut(*id)?;
                    fields!(t, a, b; name color source gain_db pan mute solo output layer frozen);
                    for e in pairs(&a.effects, &b.effects, |e| e.id) { take(&mut t.effects, &b.effects, |x| x.id == e.0) }
                    let ids = |l: &[Effect]| l.iter().map(|e| e.id).collect::<Vec<_>>();
                    if ids(&a.effects) != ids(&b.effects) { t.effects.sort_by_key(|e| b.effects.iter().position(|x| x.id == e.id).unwrap_or(usize::MAX)) }
                    for s in a.sends.iter().chain(&b.sends) { if a.sends.iter().find(|x| x.to == s.to) != b.sends.iter().find(|x| x.to == s.to) { take(&mut t.sends, &b.sends, |x| x.to == s.to) } }
                }
                _ => {}
            },
        }
        self.tidy();
        if let Some(t) = self.tracks.iter().find(|t| t.output.is_some_and(|o| self.would_loop(t.id, o)) || t.sends.iter().any(|s| self.would_loop(t.id, s.to))) {
            return fail(format!("The sound of {} would run in a circle", t.name));
        }
        Ok(())
    }

    /// Brings a track that is missing here, with what it plays into.
    fn bring(&mut self, new: &Project, id: Id) {
        if self.track(id).is_ok() { return }
        let Ok(t) = new.track(id) else { return };
        for x in t.sends.iter().map(|s| s.to).chain(t.output) { self.bring(new, x) }
        if let Some(l) = t.layer && self.layer(l).is_err() { take(&mut self.layers, &new.layers, |x| x.id == l) }
        take(&mut self.tracks, &new.tracks, |x| x.id == id);
    }
}
