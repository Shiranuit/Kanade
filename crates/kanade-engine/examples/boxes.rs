//! Time each sound and effect that comes with Kanade needs, and whether it still sounds as before a change:
//! `boxes keep folder` writes all of them down, `boxes same folder` compares with that. Without either it only takes the time.
//! `boxes parts` takes it for each kind of box by itself.
use kanade_core::{Band, EffectKind, Patch, Shape, extension};
use kanade_engine::patch::PatchUnit;
use kanade_engine::scope::Scope;
use kanade_engine::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

const RATE: f32 = 48000.0;
const FILES: [(&str, bool); 13] = [("keys", false), ("plucks", false), ("strings", false), ("winds", false), ("voices", false), ("bells", false), ("pads", false), ("leads", false), ("basses", false), ("drums", false), ("game", false), ("space", true), ("colour", true)];

fn unit(p: &Patch, effect: bool) -> PatchUnit {
    // Two seconds of a tone, for what needs a recording.
    let s: Arc<[f32]> = (0..96000).map(|i| (i as f32 * 0.0342).sin() * 0.5).collect();
    PatchUnit::new(p, RATE, effect, Scope::none(), |_| Ok(Arc::new(Sample { rate: 48000, left: s.clone(), right: s.clone() }))).unwrap()
}
fn on(pitch: u8, velocity: f32, id: u32) -> Event {
    Event::On { pitch, velocity, id, bends: true }
}
/// Goes through `blocks`, telling `at` before each and handing what sounds to `then`.
fn run(u: &mut dyn Unit, blocks: usize, mut at: impl FnMut(&mut dyn Unit, usize), mut then: impl FnMut(&[f32], &[f32])) {
    let mut seed = 1u32;
    for b in 0..blocks {
        at(u, b);
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        for (i, (l, r)) in l.iter_mut().zip(&mut r).enumerate() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let t = (b * BLOCK + i) as f32 / RATE;
            *l = (t * 1400.0).sin() * 0.3 * (1.0 - t * 2.0 % 1.0) + seed as i32 as f32 / i32::MAX as f32 * 0.02;
            *r = *l * 0.7;
        }
        u.process(&mut l, &mut r, &Context { rate: RATE, playing: true, bpm: 100.0, beat: (b * BLOCK) as f64 / RATE as f64 * 100.0 / 60.0, sample: (b * BLOCK) as i64, beats_per_bar: 4 });
        then(&l, &r);
    }
}

/// The plain effects, set so that all of what they can do is heard.
fn plain() -> Vec<(&'static str, EffectKind)> {
    let band = |shape, hz, gain_db, q| Band { shape, hz, gain_db, q };
    vec![
        ("EQ", EffectKind::Eq { bands: vec![band(Shape::LowCut, 60.0, 0.0, 0.7), band(Shape::LowShelf, 150.0, 4.0, 0.7), band(Shape::Bell, 700.0, -5.0, 2.0), band(Shape::Bell, 2500.0, 6.0, 1.0), band(Shape::HighShelf, 7000.0, -4.0, 0.7), band(Shape::HighCut, 15000.0, 0.0, 0.7)] }),
        ("Compressor", EffectKind::Compressor { threshold_db: -30.0, ratio: 4.0, attack_ms: 5.0, release_ms: 80.0, knee_db: 6.0, makeup_db: 6.0 }),
        ("Limiter", EffectKind::Limiter { gain_db: 16.0, ceiling_db: -1.0, release_ms: 60.0 }),
        ("Limiter, at rest", EffectKind::Limiter { gain_db: -12.0, ceiling_db: -1.0, release_ms: 60.0 }),
        ("Reverb", EffectKind::Reverb { size: 2.5, damping: 0.4, predelay_ms: 20.0, low_cut_hz: 150.0, width: 1.2 }),
        ("Delay", EffectKind::Delay { beats: 0.5, feedback: 0.5, ping_pong: true, high_cut_hz: 5000.0 }),
        ("Saturator", EffectKind::Saturator { drive_db: 14.0 }),
        ("Chorus", EffectKind::Chorus { rate_hz: 0.8, depth: 0.6 }),
        ("Stereo", EffectKind::Stereo { width: 1.5, mono_below_hz: 120.0 }),
    ]
}

/// How far `b` is from `a`, in dB below it.
fn apart(a: &[f32], b: &[f32]) -> f64 {
    let sum = |x: &mut dyn Iterator<Item = f32>| x.map(|x| (x * x) as f64).sum::<f64>();
    10.0 * (sum(&mut a.iter().zip(b).map(|(a, b)| a - b)) / sum(&mut a.iter().copied()).max(1e-12)).max(1e-20).log10()
}
/// The same for the moment (5 ms) where they are farthest apart, beside how loud `a` is on the whole: a click would not show in the average.
fn worst(a: &[f32], b: &[f32]) -> f64 {
    let sum = |x: &mut dyn Iterator<Item = f32>| x.map(|x| (x * x) as f64).sum::<f64>();
    let whole = sum(&mut a.iter().copied()) / (a.len() as f64 / (2 * BLOCK) as f64);
    let most = a.chunks(2 * BLOCK).zip(b.chunks(2 * BLOCK)).map(|(a, b)| sum(&mut a.iter().zip(b).map(|(a, b)| a - b))).fold(0.0, f64::max);
    10.0 * (most / whole.max(1e-12)).max(1e-20).log10()
}
/// Writes a sound down, or reads what was written of it before.
fn paper(keep: bool, at: &Path, now: &[f32]) -> Option<Vec<f32>> {
    if keep {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, now.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        return None;
    }
    let old = std::fs::read(at).ok();
    if old.is_none() { println!("{} was not kept", at.display()) }
    Some(old?.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect())
}
/// The best share of a core among many short runs, as others use the processor too.
fn best(mut make: impl FnMut() -> Box<dyn Unit>) -> f64 {
    (0..20).map(|_| {
        let mut u = make();
        let t = Instant::now();
        run(&mut *u, 50, |_, _| {}, |l, r| { std::hint::black_box((l, r)); });
        t.elapsed().as_secs_f64() / (50.0 * BLOCK as f64 / RATE as f64) * 100.0
    }).fold(f64::MAX, f64::min)
}

/// Every kind of box, with values that move where they do in most instruments.
const PARTS: [(&str, &str); 22] = [
    ("nothing", r#""part": "value", "value": "hz""#),
    ("sine", r#""part": "wave", "shape": "sine", "hz": "hz""#),
    ("saw", r#""part": "wave", "shape": "saw", "hz": "hz""#),
    ("table", r#""part": "table", "hz": "hz", "place": "0.4""#),
    ("stack", r#""part": "stack", "shape": "saw", "hz": "hz", "voices": 7"#),
    ("noise", r#""part": "noise""#),
    ("drift", r#""part": "drift", "hz": "3""#),
    ("envelope", r#""part": "envelope", "attack": 0.1, "decay": 0.4, "sustain": 0.5, "release": 0.2"#),
    ("slow", r#""part": "slow", "input": "pitch", "seconds": "0.1""#),
    ("filter", r#""part": "filter", "input": "pitch", "hz": "hz * 3", "resonance": "0.3""#),
    ("filter, moving", r#""part": "filter", "input": "pitch", "hz": "hz * (2 + time)", "resonance": "0.3""#),
    ("ladder", r#""part": "ladder", "input": "pitch / 60", "cut": "hz * 3""#),
    ("delay", r#""part": "delay", "input": "pitch", "seconds": "0.01", "feedback": "0.4", "damping": "0.2""#),
    ("tone", r#""part": "tone", "input": "pitch", "deep": "3", "clear": "-4""#),
    ("vowel", r#""part": "vowel", "input": "pitch", "place": "1.5""#),
    ("string", r#""part": "string", "input": "time < 0.01", "hz": "hz", "stiff": "0.3", "at": "0.2""#),
    ("string, plain", r#""part": "string", "input": "time < 0.01", "hz": "hz""#),
    ("bow", r#""part": "bow", "hz": "hz", "speed": "0.6""#),
    ("pipe", r#""part": "pipe", "hz": "hz", "breath": "0.7""#),
    ("metal", r#""part": "metal", "shape": "drum", "input": "time < 0.01", "hz": "hz""#),
    ("gong", r#""part": "metal", "shape": "gong", "input": "time < 0.01", "hz": "hz""#),
    ("body", r#""part": "body", "shape": "violin", "input": "pitch""#),
];

/// Share of a core for each note of a chord.
fn chord(p: &Patch, notes: u8) -> f64 {
    best(|| { let mut u = unit(p, false); for i in 0..notes { u.event(0, on(45 + i * 7, 0.8, i as u32)) } Box::new(u) }) / notes as f64
}

fn main() {
    fast_floats();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    kanade_engine::extension::prepare();
    for e in std::fs::read_dir(root.join("extensions/ready")).unwrap().flatten() { extension::put(&std::fs::read(e.path()).unwrap(), None).unwrap(); }
    let a: Vec<String> = std::env::args().collect();
    if a.get(1).is_some_and(|x| x == "parts") {
        println!("Thousandths of a core for each note:   alone   of 4   of 8");
        for (name, part) in PARTS {
            let p: Patch = serde_json::from_str(&format!(r#"{{ "parts": [{{ "name": "x", {part} }}], "out": "x * 0.1", "voices": 8 }}"#)).unwrap();
            println!("{name:<36} {:7.2} {:7.2} {:7.2}", chord(&p, 1) * 10.0, chord(&p, 4) * 10.0, chord(&p, 8) * 10.0);
        }
        return;
    }
    let folder = a.get(2).map(PathBuf::from);
    let (mut costs, mut far, mut chords) = (vec![], vec![], 0.0);
    for (file, effect) in FILES {
        let list: Vec<Patch> = serde_json::from_str(&std::fs::read_to_string(root.join(format!("library/{file}.json"))).unwrap()).unwrap();
        for p in list {
            // `hair` is by how much the first note is struck harder.
            let sound = |hair: f32| {
                // Two notes, a slide, a softer moment, a third note, two very high ones, and all of them let go.
                let mut now: Vec<f32> = vec![];
                run(&mut unit(&p, effect), 400, |u, b| match b {
                    0 => u.event(0, on(60, 0.8 + hair, 1)),
                    40 => u.event(17, on(67, 0.4, 2)),
                    90 => u.event(0, Event::Bend { id: 1, by: 2.0, gain: 0.5 }),
                    140 => u.event(100, on(43, 1.0, 3)),
                    180 => u.event(9, on(86, 0.8, 4)),
                    200 => u.event(0, on(101, 0.6, 5)),
                    260 => u.event(5, Event::AllOff),
                    _ => {}
                }, |l, r| { now.extend(l); now.extend(r) });
                now
            };
            if let Some(f) = &folder {
                let now = sound(0.0);
                if let Some(old) = paper(a[1] == "keep", &f.join(format!("{file} {}.raw", p.name)), &now) {
                    let db = apart(&old, &now);
                    // Some are so touchy that any small thing changes them. Then a hair's difference in strength does the same.
                    let hair = if db > -90.0 { format!(". A note struck a ten-millionth harder moves it by {:.1} dB", apart(&now, &sound(1.2e-7))) } else { String::new() };
                    far.push((db, worst(&old, &now), format!("{}{hair}", p.name)));
                }
            }
            let best = best(|| { let mut u = unit(&p, effect); if !effect { u.event(0, on(57, 0.8, 1)) } Box::new(u) });
            if !effect { chords += chord(&p, 4.min(p.voices)) }
            costs.push((best, p.name, effect));
        }
    }
    for (name, kind) in plain() {
        let kind = Arc::new(kind);
        let make = || effects::build(&kind, RATE).unwrap();
        if let Some(f) = &folder {
            let mut now: Vec<f32> = vec![];
            run(&mut *make(), 400, |_, _| {}, |l, r| { now.extend(l); now.extend(r) });
            if let Some(old) = paper(a[1] == "keep", &f.join(format!("plain {name}.raw")), &now) { far.push((apart(&old, &now), worst(&old, &now), format!("{name}, built in"))) }
        }
        costs.push((best(make), format!("{name}, built in"), true));
    }
    costs.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (x, name, effect) in &costs { println!("{x:6.2} %  {name}{}", if *effect { " (effect)" } else { "" }) }
    let notes: Vec<f64> = costs.iter().filter(|c| !c.2).map(|c| c.0).collect();
    println!("One note of an instrument, with its room: {:.2} % of a core in the middle, all {} together {:.1} %", notes[notes.len() / 2], notes.len(), notes.iter().sum::<f64>());
    println!("Each note of a chord of four: {chords:.1} % for all of them together");
    far.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (db, most, name) in &far { println!("{db:7.1} dB on the whole, {most:7.1} dB at the worst moment: how far from before is {name}") }
}
