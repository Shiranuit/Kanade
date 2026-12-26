//! Songs in words, short enough for an agent to read often.

use std::fmt::Write;

use kanade_core::theory::note_name;
use kanade_core::{Comment, Content, Effect, EffectKind, Id, Instrument, MASTER, Note, Pattern, Project, Source, Track};

/// 12.5 instead of 12.500, 3 instead of 3.0.
pub fn num(x: f64) -> String {
    let s = format!("{x:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn flags(mute: bool, solo: bool) -> &'static str {
    match (mute, solo) {
        (true, true) => " MUTED SOLO",
        (true, false) => " MUTED",
        (false, true) => " SOLO",
        _ => "",
    }
}

fn level(gain_db: f32, pan: f32) -> String {
    let mut s = format!("{} dB", num(gain_db as f64));
    if pan != 0.0 {
        let _ = write!(s, ", pan {}", num(pan as f64));
    }
    s
}

pub fn effect(kind: &EffectKind) -> String {
    match kind {
        EffectKind::Plugin(p) => format!("plugin {}", p.name),
        EffectKind::Patch(x) => format!("patch {}{}", x.name, knobs(x)),
        k => {
            let mut v = serde_json::to_value(k).unwrap_or_default();
            let name = v.as_object_mut().and_then(|o| o.remove("type")).and_then(|t| t.as_str().map(str::to_owned)).unwrap_or_default();
            round(&mut v);
            format!("{name} {v}")
        }
    }
}

fn knobs(x: &kanade_core::Patch) -> String {
    if x.knobs.is_empty() { return String::new() }
    format!(" ({})", x.knobs.iter().map(|k| format!("{} {}", k.name, num(k.value as f64))).collect::<Vec<_>>().join(", "))
}

/// Floats stored in 32 bits print with long tails; three decimals are plenty.
pub fn round(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Number(n) if n.is_f64() => *v = serde_json::json!((n.as_f64().unwrap_or(0.0) * 1000.0).round() / 1000.0),
        serde_json::Value::Array(a) => a.iter_mut().for_each(round),
        serde_json::Value::Object(o) => o.values_mut().for_each(round),
        _ => {}
    }
}

pub fn overview(p: &Project) -> String {
    let mut s = String::new();
    let name = |id: Id| p.track(id).map_or("?", |t| t.name.as_str());
    let bar = p.beats_per_bar as f64;
    let end = p.end();
    let _ = writeln!(s, "\"{}\", {} beats per bar, key {}, {} beats = {} bars = {} s", p.name, p.beats_per_bar, p.key.map_or("not set".into(), |k| k.name()), num(end), num(end / bar), num(p.clock().seconds(end)));
    let _ = writeln!(s, "Tempo: {}", p.tempo.iter().map(|t| format!("{} bpm from beat {}", num(t.bpm), num(t.beat))).collect::<Vec<_>>().join(", "));
    if !p.markers.is_empty() {
        let _ = writeln!(s, "Sections: {}", p.sections().iter().map(|m| format!("{} at beat {} for {} bars{}", m.name, num(m.from), num((m.to - m.from) / bar), m.role.map_or(String::new(), |r| format!(" ({})", r.name())))).collect::<Vec<_>>().join(", "));
    }
    for o in &p.orders { let _ = writeln!(s, "Order [{}] {}: {}", o.id, o.name, o.sections.join(", ")); }
    for c in &p.choices {
        let _ = writeln!(s, "Alternatives [{}] {}, beats {} to {} on {}: {}", c.id, c.name, num(c.from), num(c.to), c.tracks.iter().map(|t| name(*t)).collect::<Vec<_>>().join(", "), c.options.iter().enumerate().map(|(i, o)| if i == c.now { format!("{} (HEARD)", o.name) } else { o.name.clone() }).collect::<Vec<_>>().join(", "));
    }
    if !p.versions.is_empty() { let _ = writeln!(s, "Versions: {}", p.versions.iter().map(|v| format!("[{}] {}", v.id, v.name)).collect::<Vec<_>>().join(", ")); }
    if p.ask { s += "THE USER WANTS TO BE ASKED: what assistants change here becomes a proposal and waits for an answer. Say with `proposal` when it is ready\n"; }
    if !p.exits.is_empty() {
        let _ = writeln!(s, "May be left at beats {}", p.exits.iter().map(|x| num(*x)).collect::<Vec<_>>().join(", "));
    }
    if let Some((a, b)) = p.loop_range {
        let _ = writeln!(s, "Loop: beats {} to {}", num(a), num(b));
    }
    if !p.notes.is_empty() {
        let _ = writeln!(s, "Notes: {}", p.notes);
    }
    let chain = |s: &mut String, list: &[Effect]| for e in list {
        let _ = writeln!(s, "      effect [{}] {}{}{}", e.id, effect(&e.kind), if e.mix != 1.0 { format!(" mix {}", num(e.mix as f64)) } else { String::new() }, if e.enabled { "" } else { " OFF" });
    };
    let strip = |s: &mut String, t: &Track| {
        let kind = match &t.source {
            Source::Instrument(i) => format!(" ({})", instrument(i)),
            Source::Recordings => " (recordings)".into(),
            Source::Bus => String::new(),
        };
        let to = t.output.map_or(String::new(), |o| format!(" -> {}", name(o)));
        let layer = t.layer.and_then(|l| p.layer(l).ok()).map_or(String::new(), |l| format!(" in layer {}", l.name)) + if t.frozen { " FROZEN" } else { "" };
        let _ = writeln!(s, "  [{}] {}{kind}{layer} {}{to}{}", t.id, t.name, level(t.gain_db, t.pan), flags(t.mute, t.solo));
        for x in &t.sends {
            let _ = writeln!(s, "      send {} dB -> {}", num(x.gain_db as f64), name(x.to));
        }
        chain(s, &t.effects);
    };
    if !p.layers.is_empty() {
        s += "\nLAYERS\n";
        for l in &p.layers {
            let _ = writeln!(s, "  [{}] {} {} dB{}{}: {}", l.id, l.name, num(l.gain_db as f64), flags(l.mute, l.solo), if l.needed { " NEEDED" } else { "" }, p.rows().filter(|t| t.layer == Some(l.id)).map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "));
        }
    }
    let of = |id: kanade_core::Id| p.scene(id).map_or("?", |s| s.name.as_str());
    if !p.scenes.is_empty() {
        s += "\nSCENES (which layers play)\n";
        for x in &p.scenes {
            let list: Vec<String> = x.levels.iter().filter(|l| l.on).filter_map(|l| Some(format!("{}{}", p.layer(l.layer).ok()?.name, if l.gain_db == 0.0 { String::new() } else { format!(" {} dB", num(l.gain_db as f64)) }))).collect();
            let _ = writeln!(s, "  [{}] {}: {}", x.id, x.name, if list.is_empty() { "nothing".into() } else { list.join(", ") });
        }
        for r in &p.runs {
            let _ = writeln!(s, "  run [{}] {}: {}", r.id, r.name, r.passages.iter().map(|x| format!("{} for {} beats{}", of(x.scene), num(x.beats), if x.fade > 0.0 { format!(" (fade {})", num(x.fade)) } else { String::new() })).collect::<Vec<_>>().join(", then "));
        }
    }
    if !p.recipes.is_empty() {
        let _ = writeln!(s, "\nEXPORT RECIPES: {}", p.recipes.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", "));
    }
    s += "\nTRACKS (what is placed on them, in beats)\n";
    for t in p.rows() {
        strip(&mut s, t);
        let mut clips: Vec<_> = p.clips.iter().filter(|c| c.track == t.id).collect();
        clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        for c in clips {
            let what = match &c.content {
                Content::Pattern { pattern } => p.pattern(*pattern).map_or("?".into(), |q| q.name.clone()),
                Content::Audio { path, gain_db, semitones, reverse, .. } => {
                    let mut w = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    if *gain_db != 0.0 { let _ = write!(w, " {} dB", num(*gain_db as f64)); }
                    if *semitones != 0.0 { let _ = write!(w, " {} semitones", num(*semitones as f64)); }
                    if *reverse { w += " backwards" }
                    w
                }
            };
            let offset = if c.offset != 0.0 { format!(" skipping {}", num(c.offset)) } else { String::new() };
            let _ = writeln!(s, "      [{}] {} to {}: {what}{offset}{}", c.id, num(c.start), num(c.end()), flags(c.mute, false));
            chain(&mut s, c.effects());
        }
    }
    s += "\nSHARED TRACKS AND MASTER\n";
    p.tracks.iter().filter(|t| t.is_bus() && t.id != MASTER).chain(p.track(MASTER)).for_each(|t| strip(&mut s, t));
    s += "\nPATTERNS\n";
    for q in &p.patterns {
        let used = p.clips.iter().filter(|c| c.pattern() == Some(q.id)).count();
        let _ = writeln!(s, "  [{}] {}: {} beats, {} notes{}; {}", q.id, q.name, num(q.length), q.notes.len(), if q.swell.is_empty() { String::new() } else { format!(", loudness {}", points(&q.swell)) }, if used == 0 { "NOT PLACED, so not heard".into() } else { format!("placed {used} times") });
    }
    let open: Vec<&Comment> = p.comments.iter().filter(|c| !c.done).collect();
    if !open.is_empty() {
        s += "\nOPEN COMMENTS (answer with comment_write)\n";
        open.iter().for_each(|c| s += &comment(p, c));
    }
    if !p.automation.is_empty() {
        s += "\nAUTOMATION\n";
        for a in &p.automation {
            let what = serde_json::to_string(&a.target).unwrap_or_default();
            // Hundreds of points tell a reader nothing, and bury the rest of the song.
            if a.points.len() > 12 {
                let (low, high) = a.points.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.1), h.max(p.1)));
                let _ = writeln!(s, "  {what} {} points from beat {} to {}, between {} and {}. All of them: a script with kanade.song().automation", a.points.len(), num(a.points[0].0), num(a.points[a.points.len() - 1].0), num(low as f64), num(high as f64));
                continue;
            }
            let _ = writeln!(s, "  {} {}", what, a.points.iter().map(|(b, v)| format!("{}:{}", num(*b), num(*v as f64))).collect::<Vec<_>>().join(" "));
        }
    }
    s
}

/// The points of a curve, as the tools take them.
pub fn points(l: &[(f64, f32)]) -> String {
    format!("[{}]", l.iter().map(|(b, v)| format!("[{}, {}]", num(*b), num(*v as f64))).collect::<Vec<_>>().join(", "))
}

pub fn instrument(i: &Instrument) -> String {
    match i {
        Instrument::Synth(_) => "synth".into(),
        Instrument::Sampler { zones, .. } => format!("sampler, {} recordings", zones.len()),
        Instrument::SoundFont { path, bank, program } => format!("soundfont {} {bank}:{program}", path.file_name().unwrap_or_default().to_string_lossy()),
        Instrument::Plugin(r) => format!("plugin {}", r.name),
        Instrument::Patch(x) => format!("patch {}{}", x.name, knobs(x)),
    }
}

/// A comment with its answers, and what it is about.
pub fn comment(p: &Project, c: &Comment) -> String {
    let x = &c.spot;
    let mut place: Vec<String> = x.tracks.iter().filter_map(|t| p.track(*t).ok()).map(|t| format!("{} [{}]", t.name, t.id)).collect();
    if let Some(q) = x.pattern.and_then(|q| p.pattern(q).ok()) { place.push(format!("in pattern {} [{}]", q.name, q.id)) }
    if place.is_empty() { place.push("the whole song".into()) }
    let mut s = format!("  [{}] {}, beats {} to {}", c.id, place.join(", "), num(x.from), num(x.to));
    let flats = p.key.is_some_and(|k| k.flats());
    if let Some((a, b)) = x.keys { let _ = write!(s, ", keys {} to {}", note_name(a, flats), note_name(b, flats)); }
    s += if c.done { " (DONE)\n" } else { "\n" };
    for r in &c.thread {
        let _ = writeln!(s, "      {}: {}", r.agent.as_deref().unwrap_or("User"), r.text);
    }
    s
}

/// Timing that a player adds by feel is left out: notes this close follow each other.
const FEEL: f64 = 0.045;

/// Notes in the same notation that `pattern_write` reads. Overlapping voices get lines of their own.
pub fn melody(q: &Pattern, beats_per_bar: u32, flats: bool) -> Vec<String> {
    let mut notes: Vec<&Note> = q.notes.iter().collect();
    notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    // Notes that start and end together form a chord.
    let mut groups: Vec<(f64, f64, u8, Vec<u8>, kanade_core::Bend)> = vec![];
    for n in notes {
        match groups.iter_mut().rev().take_while(|g| g.0 == n.start).find(|g| g.1 == n.length && g.2 == n.velocity && g.4 == n.bend) {
            Some(g) => g.3.push(n.pitch),
            None => groups.push((n.start, n.length, n.velocity, vec![n.pitch], n.bend)),
        }
    }
    struct Voice {
        text: String,
        at: f64,
        length: f64,
    }
    let bar = beats_per_bar.max(1) as f64;
    let mut voices: Vec<Voice> = vec![];
    for (start, length, velocity, pitches, bend) in groups {
        let i = voices.iter().position(|v| v.at <= start + FEEL).unwrap_or_else(|| {
            voices.push(Voice { text: String::new(), at: 0.0, length: 1.0 });
            voices.len() - 1
        });
        let v = &mut voices[i];
        let put = |word: String, length: f64, velocity: Option<u8>, bend: &str, v: &mut Voice| {
            if !v.text.is_empty() {
                v.text.push(' ');
                if (v.at / bar).fract().abs() < 1e-6 {
                    v.text += "| ";
                }
            }
            v.text += &word;
            // Lengths that are nearly even are written so.
            let even = (length * 4.0).round() / 4.0;
            let length = if even > 0.0 && (length - even).abs() < FEEL { even } else { length };
            if (length - v.length).abs() > 1e-6 {
                let _ = write!(v.text, ":{}", num(length));
                v.length = length;
            }
            if let Some(x) = velocity {
                let _ = write!(v.text, "@{x}");
            }
            v.text += bend;
            v.at += length;
        };
        // `at` is where a reader of the text would be, so that small differences never add up.
        if start > v.at + FEEL { let rest = start - v.at; put("r".into(), rest, None, "", v) }
        let names: Vec<String> = pitches.iter().map(|p| note_name(*p, flats)).collect();
        let tie = if bend.joined { "~" } else { "" };
        put(if names.len() == 1 { format!("{tie}{}", names[0]) } else { format!("{tie}[{}]", names.join(" ")) }, length, Some(velocity), &bend.text(), v);
    }
    voices.into_iter().map(|v| v.text).collect()
}
