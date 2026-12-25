//! Songs in words, short enough for an agent to read often.

use std::fmt::Write;

use kanade_core::theory::note_name;
use kanade_core::{Content, EffectKind, Id, Instrument, Note, Pattern, Project};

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
        k => {
            let mut v = serde_json::to_value(k).unwrap_or_default();
            let name = v.as_object_mut().and_then(|o| o.remove("type")).and_then(|t| t.as_str().map(str::to_owned)).unwrap_or_default();
            round(&mut v);
            format!("{name} {v}")
        }
    }
}

/// Floats stored in 32 bits print with long tails; three decimals are plenty.
fn round(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Number(n) if n.is_f64() => *v = serde_json::json!((n.as_f64().unwrap_or(0.0) * 1000.0).round() / 1000.0),
        serde_json::Value::Array(a) => a.iter_mut().for_each(round),
        serde_json::Value::Object(o) => o.values_mut().for_each(round),
        _ => {}
    }
}

pub fn overview(p: &Project) -> String {
    let mut s = String::new();
    let name = |id: Id| p.mixer_track(id).map_or("?", |t| t.name.as_str());
    let bar = p.beats_per_bar as f64;
    let end = p.end();
    let _ = writeln!(s, "\"{}\", {} beats per bar, key {}, {} beats = {} bars = {} s", p.name, p.beats_per_bar, p.key.map_or("not set".into(), |k| k.name()), num(end), num(end / bar), num(p.clock().seconds(end)));
    let _ = writeln!(s, "Tempo: {}", p.tempo.iter().map(|t| format!("{} bpm from beat {}", num(t.bpm), num(t.beat))).collect::<Vec<_>>().join(", "));
    if !p.markers.is_empty() {
        let _ = writeln!(s, "Markers: {}", p.markers.iter().map(|m| format!("{} at beat {}", m.name, num(m.beat))).collect::<Vec<_>>().join(", "));
    }
    if let Some((a, b)) = p.loop_range {
        let _ = writeln!(s, "Loop: beats {} to {}", num(a), num(b));
    }
    if !p.notes.is_empty() {
        let _ = writeln!(s, "Notes: {}", p.notes);
    }
    s += "\nINSTRUMENTS\n";
    for c in &p.channels {
        let kind = match &*c.instrument {
            Instrument::Synth(_) => "synth".into(),
            Instrument::Sampler { zones, .. } => format!("sampler, {} recordings", zones.len()),
            Instrument::SoundFont { path, bank, program } => format!("soundfont {} {bank}:{program}", path.file_name().unwrap_or_default().to_string_lossy()),
            Instrument::Plugin(r) => format!("plugin {}", r.name),
        };
        let _ = writeln!(s, "  [{}] {} ({kind}) {} -> mixer {}{}", c.id, c.name, level(c.gain_db, c.pan), name(c.output), flags(c.mute, c.solo));
    }
    s += "\nPATTERNS\n";
    for q in &p.patterns {
        let mut parts: Vec<String> = vec![];
        for c in &p.channels {
            let n = q.notes.iter().filter(|n| n.channel == c.id).count();
            if n > 0 {
                parts.push(format!("{} {n}", c.name));
            }
        }
        let used = p.clips.iter().filter(|c| matches!(c.content, Content::Pattern { pattern } if pattern == q.id)).count();
        let _ = writeln!(s, "  [{}] {}: {} beats, notes: {}; placed {used} times", q.id, q.name, num(q.length), if parts.is_empty() { "none".into() } else { parts.join(", ") });
    }
    s += "\nPLAYLIST (positions in beats)\n";
    for t in &p.tracks {
        let _ = writeln!(s, "  [{}] {}{}", t.id, t.name, flags(t.mute, t.solo));
        let mut clips: Vec<_> = p.clips.iter().filter(|c| c.track == t.id).collect();
        clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        for c in clips {
            let what = match &c.content {
                Content::Pattern { pattern } => p.pattern(*pattern).map_or("?".into(), |q| q.name.clone()),
                Content::Audio { path, gain_db, output, .. } => format!("{} {} dB -> mixer {}", path.file_name().unwrap_or_default().to_string_lossy(), num(*gain_db as f64), name(*output)),
            };
            let offset = if c.offset != 0.0 { format!(" skipping {}", num(c.offset)) } else { String::new() };
            let _ = writeln!(s, "      [{}] {} to {}: {what}{offset}{}", c.id, num(c.start), num(c.end()), flags(c.mute, false));
        }
    }
    s += "\nMIXER\n";
    for t in &p.mixer {
        let to = t.output.map_or(String::new(), |o| format!(" -> {}", name(o)));
        let _ = writeln!(s, "  [{}] {} {}{to}{}", t.id, t.name, level(t.gain_db, t.pan), flags(t.mute, t.solo));
        for x in &t.sends {
            let _ = writeln!(s, "      send {} dB -> {}", num(x.gain_db as f64), name(x.to));
        }
        for e in &t.effects {
            let _ = writeln!(s, "      [{}] {}{}{}", e.id, effect(&e.kind), if e.mix != 1.0 { format!(" mix {}", num(e.mix as f64)) } else { String::new() }, if e.enabled { "" } else { " OFF" });
        }
    }
    if !p.automation.is_empty() {
        s += "\nAUTOMATION\n";
        for a in &p.automation {
            let _ = writeln!(s, "  {} {}", serde_json::to_string(&a.target).unwrap_or_default(), a.points.iter().map(|(b, v)| format!("{}:{}", num(*b), num(*v as f64))).collect::<Vec<_>>().join(" "));
        }
    }
    s
}

/// Notes in the same notation that `pattern_write` reads. Overlapping voices get lines of their own.
pub fn melody(q: &Pattern, channel: Id, beats_per_bar: u32, flats: bool) -> Vec<String> {
    let mut notes: Vec<&Note> = q.notes.iter().filter(|n| n.channel == channel).collect();
    notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    // Notes that start and end together form a chord.
    let mut groups: Vec<(f64, f64, u8, Vec<u8>)> = vec![];
    for n in notes {
        match groups.iter_mut().rev().take_while(|g| g.0 == n.start).find(|g| g.1 == n.length && g.2 == n.velocity) {
            Some(g) => g.3.push(n.pitch),
            None => groups.push((n.start, n.length, n.velocity, vec![n.pitch])),
        }
    }
    struct Voice {
        text: String,
        at: f64,
        length: f64,
    }
    let bar = beats_per_bar.max(1) as f64;
    let mut voices: Vec<Voice> = vec![];
    for (start, length, velocity, pitches) in groups {
        let i = voices.iter().position(|v| v.at <= start + 1e-6).unwrap_or_else(|| {
            voices.push(Voice { text: String::new(), at: 0.0, length: 1.0 });
            voices.len() - 1
        });
        let v = &mut voices[i];
        let put = |word: String, length: f64, velocity: Option<u8>, v: &mut Voice| {
            if !v.text.is_empty() {
                v.text.push(' ');
                if (v.at / bar).fract().abs() < 1e-6 {
                    v.text += "| ";
                }
            }
            v.text += &word;
            if (length - v.length).abs() > 1e-6 {
                let _ = write!(v.text, ":{}", num(length));
                v.length = length;
            }
            if let Some(x) = velocity {
                let _ = write!(v.text, "@{x}");
            }
            v.at += length;
        };
        if start > v.at + 1e-6 {
            let rest = start - v.at;
            put("r".into(), rest, None, v);
            v.at = start;
        }
        let names: Vec<String> = pitches.iter().map(|p| note_name(*p, flats)).collect();
        put(if names.len() == 1 { names[0].clone() } else { format!("[{}]", names.join(" ")) }, length, Some(velocity), v);
    }
    voices.into_iter().map(|v| v.text).collect()
}
