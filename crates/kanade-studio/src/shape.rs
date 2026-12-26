//! How the data of a song is built, told from the data itself, so that it is never out of date.

use std::collections::BTreeMap;
use std::fmt::Write;

use kanade_core::theory::Key;
use kanade_core::*;
use serde_json::Value;

/// What was seen at one place of the data.
#[derive(Default)]
struct Seen {
    /// Single values, as examples.
    plain: Vec<String>,
    /// What tables held, by their `type`, which says what kind of thing they are. Empty for those without.
    kinds: BTreeMap<String, Kind>,
    times: usize,
    each: Option<Box<Seen>>,
}

#[derive(Default)]
struct Kind {
    count: usize,
    fields: BTreeMap<String, Seen>,
}

/// Without digits that only come from storing numbers in a few bytes.
fn rounded(v: &Value) -> Value {
    match v {
        Value::Array(l) => l.iter().map(rounded).collect(),
        Value::Number(n) if n.is_f64() => { let x = (n.as_f64().unwrap_or(0.0) * 1e4).round() / 1e4; if x.fract() == 0.0 && x.abs() < 1e15 { (x as i64).into() } else { x.into() } }
        v => v.clone(),
    }
}

fn short(v: &Value) -> Option<String> {
    let numbers = |l: &Vec<Value>| l.iter().all(|x| x.is_number() || x.as_array().is_some_and(|y| y.iter().all(Value::is_number)));
    match v {
        Value::Object(_) => None,
        Value::Array(l) if numbers(l) => Some(if l.len() > 4 { format!("{},...]", rounded(&l[..3].to_vec().into()).to_string().trim_end_matches(']').to_owned() + if l[0].is_array() { "]" } else { "" }) } else { rounded(v).to_string() }),
        Value::Array(_) => None,
        Value::String(s) if s.chars().count() > 40 => Some(format!("\"{}...\"", s.chars().take(37).collect::<String>())),
        v => Some(rounded(v).to_string()),
    }
}

impl Seen {
    fn look(&mut self, v: &Value) {
        self.times += 1;
        if let Some(s) = short(v) { if self.plain.len() < 3 && !self.plain.contains(&s) { self.plain.push(s) } return }
        match v {
            Value::Object(o) => {
                let kind = o.get("type").and_then(Value::as_str).unwrap_or("");
                let k = self.kinds.entry(kind.into()).or_default();
                k.count += 1;
                for (name, v) in o.iter().filter(|x| x.0 != "type") { k.fields.entry(name.clone()).or_default().look(v) }
            }
            Value::Array(l) => { let e = self.each.get_or_insert_default(); l.iter().for_each(|x| e.look(x)) }
            _ => {}
        }
    }
    fn tell(&self, t: &mut String, depth: usize) {
        let mut open = self.plain.join(" or ");
        if self.each.is_some() { open += if open.is_empty() { "list, each" } else { " or list, each" } }
        *t += &open;
        let of = self.each.as_deref().unwrap_or(self);
        if self.each.is_some() && !of.plain.is_empty() { let _ = write!(t, " {}", of.plain.join(" or ")); }
        let lead = if open.is_empty() { "" } else { " " };
        for (i, (kind, k)) in of.kinds.iter().enumerate() {
            let deep = depth + 1 + !kind.is_empty() as usize;
            if !kind.is_empty() { let _ = write!(t, "\n{}type \"{kind}\"", "  ".repeat(depth + 1)); } else if self.each.is_none() && !self.plain.is_empty() { t.push_str(" or") } else if i > 0 { t.push_str("\n") }
            let name = |n: &str, f: &Seen| format!("{n}{}", if f.times < k.count { "?" } else { "" });
            // Few plain things fit on one line.
            let line: Vec<String> = k.fields.iter().map(|(n, f)| format!("{}: {}", name(n, f), f.plain.join(" or "))).collect();
            if k.fields.values().all(|f| f.kinds.is_empty() && f.each.is_none()) && line.iter().map(String::len).sum::<usize>() < 170 {
                let _ = write!(t, "{}{{ {} }}", if kind.is_empty() { lead } else { " " }, line.join(", "));
                continue;
            }
            for (n, f) in &k.fields {
                let _ = write!(t, "\n{}{}: ", "  ".repeat(deep), name(n, f));
                f.tell(t, deep);
            }
        }
    }
}

/// An outline of any data: names, how they lie in each other, and examples.
pub fn outline(v: &Value) -> String {
    let mut s = Seen::default();
    s.look(v);
    let mut t = String::new();
    s.tell(&mut t, 0);
    t.trim_matches('\n').to_owned()
}

const ABOUT: &str = "The data of a song, as kanade.song() gives it and kanade.set(song) takes it. Times are beats from 0, levels dB, pan -1 to 1, pitch 0 to 127 with C4 = 60, velocity 1 to 127, colours red, green, blue. Everything has an `id` of its own; clips name their `track` and `pattern` by it. A new thing takes song.next_id, which then grows by one. Track 1 is the master. What is marked with ? may be missing, `or` stands between examples, and `type` tells kinds apart. In Luau, lists begin at 1, and null is nil.";

/// How songs are built in general, from an example that has one of everything.
pub fn of_any_song() -> Result<String> {
    Ok(format!("{ABOUT}\n\n{}", outline(&data(&example()?)?)))
}

pub fn of_song(p: &Project) -> Result<String> {
    Ok(format!("{ABOUT}\n\n{}", outline(&data(p)?)))
}

fn data(p: &Project) -> Result<Value> {
    serde_json::to_value(p).map_err(|e| Error(e.to_string()))
}

/// A song that has one of everything.
pub fn example() -> Result<Project> {
    let mut p = Project { name: "Example".into(), author: "Somebody".into(), notes: "Words about it".into(), key: Some(Key::parse("D minor")?), ..Default::default() };
    let sampler = Instrument::Sampler { zones: vec![Zone { path: "C:/sounds/Flute C4.wav".into(), low_key: 58, high_key: 62, loop_range: Some((0.5, 1.5)), skip: 0.1, ..Default::default() }], envelope: Envelope::default() };
    let patch: Patch = serde_json::from_value(serde_json::json!({"name": "Bell", "voices": 4, "knobs": [{"name": "bright", "value": 0.5, "low": 0, "high": 1}], "parts": [{"name": "tone", "part": "wave", "shape": "sine", "hz": "hz"}], "out": "tone * gate * bright"})).map_err(|e| Error(e.to_string()))?;
    let lead = p.add_instrument("Flute", sampler);
    p.add_instrument("Synth", Instrument::Synth(Synth::default()));
    p.add_instrument("Harp", Instrument::SoundFont { path: "C:/sounds/harp.sf2".into(), bank: 0, program: 46 });
    p.add_instrument("Bell", Instrument::Patch(patch));
    let hits = p.add_track("Hits", Source::Recordings);
    let hall = p.add_track("Hall", Source::Bus);
    for k in ["eq", "compressor", "limiter", "delay", "saturator", "chorus", "stereo"] { p.add_effect(hits, EffectKind::preset(k).ok_or_else(|| Error(k.into()))?, None)?; }
    let reverb = p.add_effect(hall, EffectKind::preset("reverb").ok_or_else(|| Error("reverb".into()))?, None)?;
    p.track_mut(lead)?.sends.push(Send { to: hall, gain_db: -12.0 });
    let layer = p.add_layer("Melody");
    p.set_layer(lead, Some(layer))?;
    p.add_scene("Calm");
    let q = p.add_pattern("Verse", 4.0);
    let x = p.pattern_mut(q)?;
    x.notes = vec![Note::new(0.0, 1.0, 62, 90), Note { bend: Bend { joined: true, from: -2.0, slide: 0.5, to: -1.0, fall: 0.5, vibrato: 20.0, delay: 0.5, speed: 5.0, swell: 6.0 }, ..Note::new(1.0, 2.0, 65, 100) }];
    x.set_swell(vec![(0.0, -9.0), (4.0, 0.0)])?;
    p.add_pattern("Chorus", 8.0);
    p.pattern_mut(q + 1)?.notes = vec![Note::new(0.0, 4.0, 69, 90)];
    p.add_clip(lead, 0.0, 4.0, Content::Pattern { pattern: q })?;
    p.add_clip(hits, 4.0, 2.0, Content::Audio { path: "C:/sounds/gong.wav".into(), seconds: 3.0, gain_db: 0.0, fade_in: 0.0, fade_out: 0.5, semitones: 0.0, reverse: false, effects: vec![] })?;
    for (target, points) in [(Target::TrackGain { track: lead }, vec![(0.0, -12.0), (4.0, 0.0)]), (Target::TrackPan { track: lead }, vec![(0.0, -0.3)]), (Target::LayerGain { layer }, vec![(0.0, 0.0)]), (Target::SendGain { track: lead, to: hall }, vec![(0.0, -20.0)]), (Target::EffectMix { effect: reverb }, vec![(0.0, 1.0)])] {
        let id = p.new_id();
        p.automation.push(Automation { id, target, points });
    }
    p.markers = vec![Marker { beat: 0.0, name: "Verse".into(), role: None }];
    p.loop_range = Some((0.0, 4.0));
    p.exits = vec![4.0];
    p.add_comment(Spot { tracks: vec![lead], pattern: Some(q), from: 0.0, to: 2.0, keys: Some((60, 67)) })?;
    Ok(p)
}
