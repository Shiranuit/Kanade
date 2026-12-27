//! What two versions of a song differ in, one part at a time, and how to take single parts over.

use crate::{Automation, Clip, Content, Effect, Id, Instrument, Note, Pattern, Project, Result, Source, Target, Track, fail};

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
    /// A track that comes or goes.
    Track(Id),
    /// One thing about a track that stays.
    Side(Id, Side),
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
    /// Parts that only make sense together, such as a new track with its notes.
    Several(Vec<Part>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Side {
    /// Name and colour.
    Look,
    Sound,
    Level,
    Pan,
    Mute,
    /// Heard alone, or kept ready.
    Switches,
    /// Where it plays into.
    Sends,
    Layer,
    Effect(Id),
    /// In which order the effects stand.
    Order,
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

fn effects(old: Option<&Effect>, new: Option<&Effect>) -> String {
    match (old, new) {
        (None, Some(e)) => format!("{} added", e.kind.name()),
        (Some(e), None) => format!("{} removed", e.kind.name()),
        (Some(a), Some(b)) if a.enabled != b.enabled => format!("{} switched {}", b.kind.name(), if b.enabled { "on" } else { "off" }),
        (_, Some(e)) => format!("{} set differently", e.kind.name()),
        _ => String::new(),
    }
}

fn db(x: f32) -> String {
    format!("{x:+.1} dB")
}

/// What an instrument is called, for a list of changes.
fn called(i: &Instrument) -> String {
    match i {
        Instrument::Plugin(p) => p.name.clone(),
        Instrument::Patch(p) => p.name.clone(),
        Instrument::Synth(_) => "the synth".into(),
        Instrument::Sampler { .. } => "recordings".into(),
        Instrument::SoundFont { path, .. } => path.file_stem().map_or("a SoundFont".into(), |n| n.to_string_lossy().into_owned()),
    }
}

/// What is different about a track that stays.
fn sides(a: &Track, b: &Track, new: &Project) -> Vec<(Side, String)> {
    let mut l: Vec<(Side, String)> = vec![];
    if (&a.name, a.color) != (&b.name, b.color) { l.push((Side::Look, if a.name != b.name { format!("called {} before", a.name) } else { "another colour".into() })) }
    match (&a.source, &b.source) {
        (Source::Instrument(x), Source::Instrument(y)) if x != y => l.push((Side::Sound, if called(x) == called(y) { "sound changed".into() } else { format!("another sound, {}", called(y)) })),
        (x, y) if x != y => l.push((Side::Sound, "another kind of track".into())),
        _ => {}
    }
    if a.gain_db != b.gain_db { l.push((Side::Level, format!("{:.1} dB {}", (b.gain_db - a.gain_db).abs(), if b.gain_db < a.gain_db { "quieter" } else { "louder" }))) }
    if a.pan != b.pan { l.push((Side::Pan, if b.pan == 0.0 { "in the middle" } else if b.pan < a.pan { "further left" } else { "further right" }.into())) }
    if a.mute != b.mute { l.push((Side::Mute, if b.mute { "muted" } else { "no longer muted" }.into())) }
    if (a.solo, a.frozen) != (b.solo, b.frozen) { l.push((Side::Switches, "switches changed".into())) }
    for (id, x, y) in pairs(&a.effects, &b.effects, |e| e.id) { l.push((Side::Effect(id), effects(x, y))) }
    let ids = |x: &Track, y: &Track| x.effects.iter().map(|e| e.id).filter(|i| y.effects.iter().any(|e| e.id == *i)).collect::<Vec<_>>();
    if ids(a, b) != ids(b, a) { l.push((Side::Order, "effects in another order".into())) }
    if (&a.sends, a.output) != (&b.sends, b.output) {
        let come: Vec<&str> = b.sends.iter().filter(|s| !a.sends.iter().any(|x| x.to == s.to)).filter_map(|s| Some(new.track(s.to).ok()?.name.as_str())).collect();
        l.push((Side::Sends, if come.is_empty() { "sends changed".into() } else { format!("also plays into {}", come.join(", ")) }));
    }
    if a.layer != b.layer { l.push((Side::Layer, b.layer.and_then(|i| new.layer(i).ok()).map_or("in no layer".into(), |l| format!("in layer {}", l.name)))) }
    l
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
        match (a, b) {
            (None, Some(t)) => say(Part::Track(id), format!("New {}track {}", if t.is_bus() { "shared " } else { "" }, t.name), Some(id), None),
            (Some(t), None) => say(Part::Track(id), format!("Track {} removed", t.name), Some(id), None),
            (Some(a), Some(b)) => for (side, text) in sides(a, b, new) { say(Part::Side(id, side), format!("{}: {text}", b.name), Some(id), None) },
            _ => {}
        }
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
        // Said with the track that plays them, as that is what the user hears.
        let text = match place.map(|x| any(x.0)).filter(|t| *t != b.or(a).map_or("", |q| q.name.as_str())) { Some(t) if a.is_some() && b.is_some() => format!("{t}, {text}"), Some(t) => format!("{t}: {}{}", text[..1].to_lowercase(), &text[1..]), None => text };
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
    together(out, old, new)
}

/// Joins what belongs together: a track that comes or goes with all that is on it, notes with their place, and an effect with
/// what moves it.
fn together(list: Vec<Change>, old: &Project, new: &Project) -> Vec<Change> {
    // Patterns that only one of the two songs has, and that only this track plays there.
    let own = |t: Id, q: Id| {
        let p = match (old.pattern(q), new.pattern(q)) { (Err(_), Ok(_)) => new, (Ok(_), Err(_)) => old, _ => return false };
        let mut on = p.clips.iter().filter(|c| c.pattern() == Some(q)).peekable();
        on.peek().is_some() && on.all(|c| c.track == t)
    };
    let moved = |id: Id| old.automation.iter().chain(&new.automation).find(|a| a.id == id).map(|a| a.target);
    let mut rest: Vec<Option<Change>> = list.into_iter().map(Some).collect();
    let mut out = vec![];
    for i in 0..rest.len() {
        let Some(c) = &rest[i] else { continue };
        let head = c.part.clone();
        // What a place on the same track, or its notes, may have come before.
        let track = match (&head, c.track) { (Part::Track(t), _) | (Part::Clips(t), _) => Some(*t), (Part::Pattern(q), Some(t)) if own(t, *q) => Some(t), _ => None };
        let belongs = |p: &Part| match (&head, p) {
            (Part::Track(t), Part::Clips(x)) => t == x,
            (Part::Track(t), Part::Automation(a)) => moved(*a).is_some_and(|x| match x { Target::TrackGain { track } | Target::TrackPan { track } | Target::SendGain { track, .. } => track == *t, Target::EffectMix { effect: o } | Target::PluginParam { owner: o, .. } => [old, new].iter().any(|p| p.track(*t).is_ok_and(|k| k.id == o || k.effects.iter().any(|e| e.id == o))), Target::LayerGain { .. } => false }),
            (Part::Side(_, Side::Effect(e)), Part::Automation(a)) => moved(*a).is_some_and(|x| matches!(x, Target::EffectMix { effect: o } | Target::PluginParam { owner: o, .. } if o == *e)),
            (_, Part::Pattern(q)) => track.is_some_and(|t| own(t, *q)),
            (Part::Pattern(_), Part::Clips(x)) => track == Some(*x),
            _ => false,
        };
        let Some(mut c) = rest[i].take() else { continue };
        let mut with = vec![];
        for x in &mut rest { if x.as_ref().is_some_and(|x| belongs(&x.part)) { with.extend(x.take()) } }
        if !with.is_empty() {
            let notes: usize = with.iter().filter_map(|x| match x.part { Part::Pattern(q) => Some(new.pattern(q).ok()?.notes.len()), _ => None }).sum();
            if let Part::Track(_) = head { if notes > 0 { c.text += &format!(" ({})", many(notes, "note")) } }
            else { for x in &with { if let Part::Pattern(_) = x.part { c.text += &format!("; {}", x.text) } } }
            for x in &with { c.beats = match (c.beats, x.beats) { (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))), (a, b) => a.or(b) } }
            c.part = Part::Several(std::iter::once(c.part).chain(with.into_iter().map(|x| x.part)).collect());
        }
        out.push(c);
    }
    out
}

/// Can two changes, made to the same song in two other versions of it, not both be had? Making the same change twice is fine.
pub fn clash(base: &Project, (one, a): (&Project, &Part), (two, b): (&Project, &Part)) -> bool {
    a.each().any(|a| b.each().any(|b| single_clash(base, (one, a), (two, b)) || single_clash(base, (two, b), (one, a))))
}

fn single_clash(base: &Project, (one, a): (&Project, &Part), (two, b): (&Project, &Part)) -> bool {
    /// Is a member of a list different in the two?
    fn differ<T: PartialEq>(x: &[T], y: &[T], is: impl Fn(&T) -> bool) -> bool { x.iter().find(|x| is(x)) != y.iter().find(|x| is(x)) }
    let gone = |t: Id| one.track(t).is_err() && two.track(t).is_ok() && base.track(t).is_ok();
    match (a, b) {
        // Nothing can be done with a track that goes.
        (Part::Track(t), Part::Side(x, _) | Part::Clips(x)) if gone(*t) => t == x,
        (Part::Track(t), Part::Automation(_) | Part::Pattern(_) | Part::Notes { .. }) if gone(*t) => match b {
            Part::Automation(i) => two.automation.iter().any(|x| x.id == *i && matches!(x.target, Target::TrackGain { track } | Target::TrackPan { track } | Target::SendGain { track, .. } if track == *t)),
            Part::Pattern(q) | Part::Notes { pattern: q, .. } => { let mut on = two.clips.iter().filter(|c| c.pattern() == Some(*q)).peekable(); on.peek().is_some() && on.all(|c| c.track == *t) }
            _ => false,
        },
        (Part::Track(x), Part::Track(y)) => x == y && one.track(*x).ok() != two.track(*y).ok(),
        (Part::Side(x, s), Part::Side(y, z)) if (x, s) == (y, z) => {
            let (Ok(p), Ok(q)) = (one.track(*x), two.track(*x)) else { return true };
            match s {
                Side::Look => (&p.name, p.color) != (&q.name, q.color),
                Side::Sound => p.source != q.source,
                Side::Level => p.gain_db != q.gain_db,
                Side::Pan => p.pan != q.pan,
                Side::Mute => p.mute != q.mute,
                Side::Switches => (p.solo, p.frozen) != (q.solo, q.frozen),
                Side::Layer => p.layer != q.layer,
                Side::Effect(e) => differ(&p.effects, &q.effects, |x| x.id == *e),
                Side::Order => p.effects.iter().map(|e| e.id).ne(q.effects.iter().map(|e| e.id)),
                // Two shared tracks may both be played into; the same one only in one way.
                Side::Sends => p.output != q.output && base.track(*x).is_ok_and(|b| b.output != p.output && b.output != q.output) || p.sends.iter().any(|s| q.sends.iter().any(|z| z.to == s.to && z != s && !base.track(*x).is_ok_and(|b| b.sends.contains(s) || b.sends.contains(z)))),
            }
        }
        (Part::Clips(x), Part::Clips(y)) if x == y => {
            let of = |p: &Project| { let other = p.clips.iter().filter(|c| c.track == *x && base.clip(c.id).ok() != Some(*c)); let gone: Vec<Id> = base.clips.iter().filter(|c| c.track == *x && p.clip(c.id).is_err()).map(|c| c.id).collect(); (other.cloned().collect::<Vec<Clip>>(), gone) };
            let ((p, less), (q, fewer)) = (of(one), of(two));
            // What both place at the same time would sound on top of each other.
            p.iter().any(|c| fewer.contains(&c.id) || q.iter().any(|d| c != d && (c.id == d.id || c.start < d.end() - 1e-6 && c.end() > d.start + 1e-6))) || q.iter().any(|d| less.contains(&d.id))
        }
        (Part::Pattern(x), Part::Pattern(y)) => x == y && one.pattern(*x).ok() != two.pattern(*x).ok(),
        (Part::Notes { pattern: x, .. }, Part::Pattern(y)) => x == y,
        (Part::Notes { pattern: x, .. }, Part::Notes { pattern: y, .. }) => x == y && a != b,
        (Part::Automation(x), Part::Automation(y)) => {
            let of = |p: &Project, id: Id| p.automation.iter().find(|a| a.id == id).cloned();
            let (p, q) = (of(one, *x), of(two, *y));
            p != q && (x == y || p.zip(q).is_some_and(|(p, q)| p.target == q.target))
        }
        (Part::Layer(x), Part::Layer(y)) => x == y && differ(&one.layers, &two.layers, |l| l.id == *x),
        (Part::Comment(x), Part::Comment(y)) => x == y && differ(&one.comments, &two.comments, |l| l.id == *x),
        (Part::Choice(x), Part::Choice(y)) => x == y && differ(&one.choices, &two.choices, |l| l.id == *x),
        (Part::Details, Part::Details) => (&one.name, &one.author, &one.notes, &one.style, &one.origins) != (&two.name, &two.author, &two.notes, &two.style, &two.origins),
        (Part::Tempo, Part::Tempo) => (&one.tempo, one.beats_per_bar) != (&two.tempo, two.beats_per_bar),
        (Part::Key, Part::Key) => one.key != two.key,
        (Part::Sections, Part::Sections) => (&one.markers, &one.exits, &one.orders) != (&two.markers, &two.exits, &two.orders),
        (Part::Loop, Part::Loop) => one.loop_range != two.loop_range,
        (Part::Rows, Part::Rows) => one.tracks.iter().map(|t| t.id).ne(two.tracks.iter().map(|t| t.id)),
        (Part::Scenes, Part::Scenes) => (&one.scenes, &one.runs) != (&two.scenes, &two.runs),
        (Part::Recipes, Part::Recipes) => one.recipes != two.recipes,
        _ => false,
    }
}

impl Part {
    /// The same the other way round, for taking it back.
    pub fn back(&self) -> Self {
        match self {
            Self::Notes { pattern, gone, new } => Self::Notes { pattern: *pattern, gone: new.clone(), new: gone.clone() },
            Self::Several(l) => Self::Several(l.iter().map(Self::back).collect()),
            x => x.clone(),
        }
    }
    /// The parts it consists of, one by one.
    pub fn each(&self) -> impl Iterator<Item = &Part> {
        match self { Self::Several(l) => &l[..], x => std::slice::from_ref(x) }.iter()
    }
    /// Is this about the same thing, whatever becomes of it? Some notes of a pattern are about that pattern.
    pub fn same_place(&self, other: &Part) -> bool {
        let of = |p: &Part| p.each().next().map(|x| match x { Self::Notes { pattern, .. } => Self::Pattern(*pattern), x => x.clone() });
        of(self) == of(other)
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
            Part::Several(l) => l.iter().try_for_each(|x| self.take_over(old, new, x))?,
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
                _ => {}
            },
            // Of a track that is gone here, nothing can be changed any more.
            Part::Side(id, side) => if let (Ok(a), Ok(b), true) = (old.track(*id), new.track(*id), self.track(*id).is_ok()) {
                if *side == Side::Sends { for x in b.sends.iter().map(|s| s.to).chain(b.output) { self.bring(new, x) } }
                if let (Side::Layer, Some(l)) = (side, b.layer) && self.layer(l).is_err() { take(&mut self.layers, &new.layers, |x| x.id == l) }
                let t = self.track_mut(*id)?;
                match side {
                    Side::Look => fields!(t, a, b; name color),
                    Side::Sound => fields!(t, a, b; source),
                    Side::Level => fields!(t, a, b; gain_db),
                    Side::Pan => fields!(t, a, b; pan),
                    Side::Mute => fields!(t, a, b; mute),
                    Side::Switches => fields!(t, a, b; solo frozen),
                    Side::Layer => fields!(t, a, b; layer),
                    Side::Effect(e) => take(&mut t.effects, &b.effects, |x| x.id == *e),
                    Side::Order => t.effects.sort_by_key(|e| b.effects.iter().position(|x| x.id == e.id).unwrap_or(usize::MAX)),
                    Side::Sends => {
                        fields!(t, a, b; output);
                        for s in a.sends.iter().chain(&b.sends) { if a.sends.iter().find(|x| x.to == s.to) != b.sends.iter().find(|x| x.to == s.to) { take(&mut t.sends, &b.sends, |x| x.to == s.to) } }
                    }
                }
            },
        }
        self.tidy();
        if let Some(t) = self.tracks.iter().find(|t| t.output.is_some_and(|o| self.would_loop(t.id, o)) || t.sends.iter().any(|s| self.would_loop(t.id, s.to))) {
            return fail(format!("The sound of {} would run in a circle", t.name));
        }
        Ok(())
    }

    /// This song with whatever has changed in another one between two states of it.
    pub fn followed(&self, old: &Project, new: &Project) -> Self {
        let mut p = self.clone();
        for c in differences(old, new) { let _ = p.take_over(old, new, &c.part); }
        p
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
