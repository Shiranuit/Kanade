//! The parts of patches: in tune, alive, and steady while they are changed.

use std::sync::Arc;
use std::time::Instant;

use kanade_core::{Instrument, Patch, extension};
use kanade_engine::patch::{PatchUnit, look};
use kanade_engine::sample::Sample;
use kanade_engine::scope::Scope;
use kanade_engine::unit::{Context, Event, Spec, Unit};
use serde_json::{Value, json};

const RATE: f32 = 48000.0;

fn patch(v: Value) -> Patch {
    serde_json::from_value(v).unwrap()
}
fn recording() -> Arc<Sample> {
    // Two seconds of C4 with a few overtones.
    let x: Arc<[f32]> = (0..96000).map(|i| { let p = i as f32 * 261.626 / RATE * std::f32::consts::TAU; (p.sin() + 0.5 * (2.0 * p).sin() + 0.2 * (3.0 * p).sin()) * 0.4 }).collect();
    Arc::new(Sample { rate: RATE as u32, left: x.clone(), right: x })
}
fn unit(p: &Patch) -> PatchUnit {
    PatchUnit::new(p, RATE, false, Scope::none(), |_| Ok(recording())).unwrap()
}
fn run(u: &mut dyn Unit, seconds: f32) -> Vec<f32> {
    let context = Context { rate: RATE, playing: false, bpm: 120.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
    let mut out = vec![];
    while out.len() < (seconds * RATE) as usize {
        let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
        u.process(&mut l, &mut r, &context);
        out.extend(l.iter().zip(&r).map(|(a, b)| (a + b) * 0.5));
    }
    out
}
fn on(u: &mut dyn Unit, key: u8) {
    u.event(0, Event::On { pitch: key, velocity: 0.8, id: key as u32, bends: false });
}
fn loud(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}
/// How far the strongest pitch near `hz` lies from it, in hundredths of a semitone.
fn off(x: &[f32], hz: f32) -> f32 {
    let level = |f: f32| {
        let (mut a, mut b) = (0f64, 0f64);
        for (i, v) in x.iter().enumerate() {
            let w = (i as f64 * f as f64 / RATE as f64 * std::f64::consts::TAU).sin_cos();
            let shape = 0.5 - 0.5 * (i as f64 / x.len() as f64 * std::f64::consts::TAU).cos();
            (a, b) = (a + *v as f64 * w.0 * shape, b + *v as f64 * w.1 * shape);
        }
        a * a + b * b
    };
    let best = (-80..=80).step_by(8).map(|c| (level(hz * 2f32.powf(c as f32 / 1200.0)), c)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
    (best - 8..=best + 8).map(|c| (level(hz * 2f32.powf(c as f32 / 1200.0)), c)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1 as f32
}

fn pluck(part: Value) -> Patch {
    patch(json!({"voices": 1, "parts": [{"name": "hit", "part": "envelope", "attack": 0.001, "decay": 0.012, "sustain": 0, "release": 0.01}, {"name": "hiss", "part": "noise"}, part], "out": "it"}))
}

#[test]
fn everything_that_sounds_is_in_tune() {
    let all = [
        ("stack", patch(json!({"parts": [{"name": "it", "part": "stack", "shape": "saw", "hz": "hz", "voices": 5, "spread": 4}], "out": "it.left", "right": "it.right"}))),
        ("table", patch(json!({"parts": [{"name": "it", "part": "table", "table": "voice", "hz": "hz", "place": 0.4}], "out": "it"}))),
        ("own table", patch(json!({"parts": [{"name": "it", "part": "table", "table": [[1, 0.5], [0, 1, 1]], "hz": "hz", "place": 0.1}], "out": "it"}))),
        ("recording", patch(json!({"parts": [{"name": "it", "part": "recording", "file": "x.wav", "speed": "hz / note(60)", "again": true}], "out": "it"}))),
        ("grains", patch(json!({"parts": [{"name": "it", "part": "grains", "file": "x.wav", "place": 0.4, "speed": "hz / note(60)", "size": 0.4, "scatter": 0.3}], "out": "it"}))),
        ("string", pluck(json!({"name": "it", "part": "string", "input": "hiss * hit", "hz": "hz", "ring": 4}))),
        ("dull string", pluck(json!({"name": "it", "part": "string", "input": "hiss * hit", "hz": "hz", "ring": 4, "bright": 0.1}))),
        ("stiff string", pluck(json!({"name": "it", "part": "string", "input": "hiss * hit", "hz": "hz", "ring": 6, "stiff": 0.6}))),
        ("bow", patch(json!({"parts": [{"name": "it", "part": "bow", "hz": "hz", "speed": 0.6}], "out": "it"}))),
        ("violin", patch(json!({"parts": [{"name": "bow", "part": "bow", "hz": "hz", "speed": 0.6}, {"name": "it", "part": "body", "input": "bow"}], "out": "it"}))),
        ("skin", patch(json!({"parts": [{"name": "bow", "part": "bow", "hz": "hz", "speed": 0.6}, {"name": "it", "part": "body", "shape": "skin", "input": "bow", "size": 1.4}], "out": "it"}))),
        ("flute", patch(json!({"parts": [{"name": "it", "part": "pipe", "hz": "hz", "breath": 0.7}], "out": "it"}))),
        ("soft flute", patch(json!({"parts": [{"name": "it", "part": "pipe", "hz": "hz", "breath": 0.3, "bright": 0.2}], "out": "it"}))),
        ("clarinet", patch(json!({"parts": [{"name": "it", "part": "pipe", "shape": "closed", "hz": "hz", "breath": 0.7}], "out": "it"}))),
        ("bar", pluck(json!({"name": "it", "part": "metal", "shape": "bar", "input": "hiss * hit", "hz": "hz"}))),
        ("bell", pluck(json!({"name": "it", "part": "metal", "shape": "bell", "input": "hiss * hit", "hz": "hz"}))),
    ];
    let mut wrong = vec![];
    std::thread::scope(|s| {
        let all: Vec<_> = all.iter().map(|(name, p)| s.spawn(move || [40u8, 52, 64, 76, 88].map(|key| {
            let mut u = unit(p);
            on(&mut u, key);
            let began = Instant::now();
            let x = run(&mut u, 1.6);
            let cost = began.elapsed().as_secs_f32() / 1.6 * 100.0;
            let hz = 440.0 * 2f32.powf((key as f32 - 69.0) / 12.0);
            let part = &x[(0.6 * RATE) as usize..(1.5 * RATE) as usize];
            (*name, key, off(part, hz), loud(part), x.iter().fold(0f32, |m, v| m.max(v.abs())), cost)
        }))).collect();
        for h in all { for (name, key, off, loud, peak, cost) in h.join().unwrap() {
            println!("{name:13} {key}: {off:+4.0} cents, level {loud:.3}, peak {peak:.2}, {cost:.2} %");
            // Pieces of a recording begin anywhere in its wave, which blurs the pitch.
            if off.abs() > if name == "grains" { 25.0 } else { 7.0 } || loud < 0.0004 || peak > 1.0 { wrong.push(format!("{name} {key}: {off} cents, level {loud}, peak {peak}")) }
        } }
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Nothing jumps: the largest step between two samples stays close to that of the sound itself.
fn jump(x: &[f32]) -> f32 {
    x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
}

#[test]
fn a_note_sounds_on_while_its_patch_is_changed() {
    let made = |hz: f32, extra: Value| {
        let mut parts = vec![json!({"name": "tone", "part": "wave", "shape": "sine", "hz": "hz"}), json!({"name": "env", "part": "envelope", "attack": 0.01, "decay": 0.1, "sustain": 0.8, "release": 0.1}), json!({"name": "cut", "part": "filter", "input": "tone", "hz": hz})];
        parts.extend(extra.as_array().unwrap().clone());
        patch(json!({"parts": parts, "out": if extra[0].is_null() { "cut * env" } else { "(cut + more * 0.1) * env" }}))
    };
    let first = made(2000.0, json!([]));
    let mut u: Box<dyn Unit> = Box::new(unit(&first));
    on(&mut *u, 60);
    let before = run(&mut *u, 0.5);
    let plain = jump(&before[12000..]);
    // Another number: it glides there.
    u.configure(&mut Spec::Rebuilt(Box::new(unit(&made(150.0, json!([]))))));
    let after = run(&mut *u, 0.5);
    assert!(jump(&[&before[20000..], &after[..]].concat()) < plain * 1.2);
    assert!(loud(&after[12000..]) < loud(&before[12000..]) * 0.6 && loud(&after[12000..]) > 0.001, "the filter closed");
    // Another node: the rest goes on where it was.
    u.configure(&mut Spec::Rebuilt(Box::new(unit(&made(150.0, json!([{"name": "more", "part": "wave", "shape": "sine", "hz": "hz * 2"}]))))));
    let more = run(&mut *u, 0.5);
    assert!(jump(&[&after[20000..], &more[..]].concat()) < plain * 1.5);
    assert!(loud(&more[12000..]) > 0.001);
    // It still knows its key.
    u.event(0, Event::Off { pitch: 60, id: 60 });
    let end = run(&mut *u, 1.0);
    assert!(loud(&end[40000..]) < 1e-5);
    // Only knobs: the same way as before.
    let mut p = first.clone();
    p.knobs.push(kanade_core::Knob { name: "k".into(), value: 0.2, low: 0.0, high: 1.0 });
    assert!(!p.same_build(&first));
    u.configure(&mut Spec::Patch(Arc::new(Instrument::Patch(first))));
}

#[test]
fn nodes_can_be_looked_at() {
    let p = pluck(json!({"name": "it", "part": "string", "input": "hiss * hit", "hz": "hz"}));
    let s = look(&p, false, 60, 1.0, |_| Ok(recording())).unwrap();
    let (hit, it) = (s.read(0), s.read(2));
    assert!(hit.slow() && !it.slow());
    assert!((hit.range().1 - 1.0).abs() < 0.05 && it.range().1 > 0.05, "{:?} {:?}", hit.range(), it.range());
    assert_eq!((it.close.len(), it.far.len()), (2048, 94));
    // An effect gets something to work on.
    let e = patch(json!({"parts": [{"name": "cut", "part": "filter", "input": "input", "hz": 500}], "out": "cut"}));
    assert!(look(&e, true, 57, 0.5, |_| Ok(recording())).unwrap().read(1).range().1 > 0.02);
}

#[test]
fn a_room_a_tone_and_a_hand_that_wanders() {
    let env = json!({"name": "env", "part": "envelope", "attack": 0.002, "decay": 0.1, "sustain": 1, "release": 0.03});
    let tone = json!({"name": "tone", "part": "wave", "shape": "sine", "hz": "hz"});
    let made = |room: Value| patch(json!({"parts": [env, tone], "out": "tone * env", "room": room}));
    // How loud it still is a third of a second after the key was let go.
    let after = |p: &Patch| {
        let mut u = unit(p);
        on(&mut u, 69);
        run(&mut u, 0.5);
        u.event(0, Event::Off { pitch: 69, id: 69 });
        run(&mut u, 0.3);
        (loud(&run(&mut u, 0.2)), loud(&{ run(&mut u, 6.0); run(&mut u, 0.2) }))
    };
    let (dry, wet) = (after(&made(Value::Null)), after(&made(json!({"amount": 0.4, "seconds": 1.5, "soft": 0.4}))));
    assert!(dry.0 < 1e-5 && wet.0 > 1e-3 && wet.1 < 1e-5, "{dry:?} {wet:?}");
    assert!(!made(Value::Null).same_build(&made(json!({"amount": 0.4}))));

    let at = |what: &str, db: f32, key: u8| { let mut t = json!({"name": "it", "part": "tone", "input": "tone"}); t[what] = json!(db); let mut u = unit(&patch(json!({"parts": [tone, t], "out": "it"}))); on(&mut u, key); run(&mut u, 0.3); 20.0 * loud(&run(&mut u, 0.5)).log10() };
    // A5 is 880 Hz, A2 110 Hz.
    assert!((at("middle", 12.0, 81) - at("middle", 0.0, 81) - 11.0).abs() < 2.0 && (at("middle", 12.0, 45) - at("middle", 0.0, 45)).abs() < 1.5);
    assert!((at("deep", -12.0, 45) - at("deep", 0.0, 45) + 10.0).abs() < 2.5);

    let mut u = unit(&patch(json!({"parts": [{"name": "it", "part": "drift", "hz": 5}], "out": "it"})));
    on(&mut u, 60);
    let x = run(&mut u, 3.0);
    let (low, high) = x.iter().fold((9f32, -9f32), |(a, b), v| (a.min(*v), b.max(*v)));
    assert!(jump(&x) < 0.001 && high - low > 0.2, "{low} {high} {}", jump(&x));
}

#[test]
fn the_warm_filter_cuts_and_whistles() {
    let through = |hz: f32, resonance: f32, tone: &str| {
        let p = patch(json!({ "parts": [{ "name": "tone", "part": "wave", "shape": "sine", "hz": hz }, { "name": "warm", "part": "ladder", "input": tone, "cut": 800, "resonance": resonance }], "out": "warm" }));
        let mut u = unit(&p);
        on(&mut u, 60);
        run(&mut u, 0.5)
    };
    let (low, high) = (loud(&through(100.0, 0.0, "tone * 0.2")), loud(&through(6400.0, 0.0, "tone * 0.2")));
    // Three octaves above the cut, four steps of 6 dB each.
    assert!(high < low / 500.0, "{low} {high}");
    // Turned up, a click is enough to make it sing by itself.
    let own = through(100.0, 1.2, "(time < 0.002) * 0.5");
    let (early, late) = (loud(&own[own.len() / 4..own.len() / 2]), loud(&own[own.len() * 3 / 4..]));
    assert!(early > 0.01 && (late / early - 1.0).abs() < 0.05, "{early} {late}");
    let dies = through(100.0, 0.8, "(time < 0.002) * 0.5");
    assert!(loud(&dies[dies.len() * 3 / 4..]) < 1e-4);
}

#[test]
fn a_string_is_plucked_somewhere() {
    // Plucked in the middle, the second overtone has nowhere to move; at a third, the third.
    let level = |at: f32, times: f32| {
        let mut u = unit(&pluck(json!({"name": "it", "part": "string", "input": "hiss * hit", "hz": "hz", "ring": 4, "bright": 0.8, "at": at})));
        on(&mut u, 45);
        run(&mut u, 0.1);
        let x = run(&mut u, 0.8);
        let (mut a, mut b) = (0f32, 0f32);
        for (i, v) in x.iter().enumerate() { let (s, c) = (std::f32::consts::TAU * 110.0 * times * i as f32 / RATE as f32).sin_cos(); a += v * c; b += v * s }
        10.0 * (a * a + b * b).log10()
    };
    assert!(level(0.5, 2.0) < level(0.0, 2.0) - 12.0 && level(0.5, 1.0) > level(0.5, 2.0) + 12.0, "{} {} {}", level(0.0, 2.0), level(0.5, 2.0), level(0.5, 1.0));
    assert!(level(1.0 / 3.0, 3.0) < level(0.0, 3.0) - 9.0, "{} {}", level(1.0 / 3.0, 3.0), level(0.0, 3.0));
}

#[test]
fn an_envelope_can_depend_on_the_note() {
    let p = patch(json!({"parts": [{"name": "env", "part": "envelope", "attack": "0.4 - velocity * 0.38", "decay": 0.1, "sustain": 1, "release": 0.1}, {"name": "tone", "part": "wave", "shape": "sine", "hz": "hz"}], "out": "tone * env"}));
    let begins = |velocity: f32| { let mut u = unit(&p); u.event(0, Event::On { pitch: 69, velocity, id: 1, bends: false }); loud(&run(&mut u, 0.05)) };
    assert!(begins(1.0) > begins(0.2) * 4.0, "{} {}", begins(1.0), begins(0.2));
    // Plain numbers are read and written as before.
    let t = serde_json::to_string(&p).unwrap();
    assert!(t.contains("\"decay\":0.1") && serde_json::from_str::<Patch>(&t).unwrap() == p, "{t}");
}

/// A program that multiplies its two inputs, and can be told to misbehave.
fn program(name: &str, run: &str, more: &str) -> String {
    format!(r#"(module {more} (memory (export "memory") 1)
        (data (i32.const 0) "{{\"name\":\"{name}\",\"inputs\":[{{\"name\":\"input\",\"low\":-1}},{{\"name\":\"by\",\"value\":0.5}}]}}\00")
        (func (export "about") (result i32) i32.const 0)
        (func (export "inputs") (result i32) i32.const 1024)
        (func (export "outputs") (result i32) i32.const 4096)
        (func (export "run") (param $voice i32) (param $n i32) (local $i i32) {run}))"#)
}
const TIMES: &str = "(loop $l
    (f32.store (i32.add (i32.const 4096) (local.get $i)) (f32.mul (f32.load (i32.add (i32.const 1024) (local.get $i))) (f32.load (i32.add (i32.const 1152) (local.get $i)))))
    (local.set $i (i32.add (local.get $i) (i32.const 4)))
    (br_if $l (i32.lt_s (local.get $i) (i32.mul (local.get $n) (i32.const 4)))))";

#[test]
fn extensions_work_and_are_closed_in() {
    kanade_engine::extension::prepare();
    let no = |text: String| extension::read(text.as_bytes()).unwrap_err().0;
    let e = extension::put(program("times", TIMES, "").as_bytes(), None).unwrap();
    assert_eq!((e.about.name.as_str(), e.about.inputs.len(), e.about.inputs[1].value), ("times", 2, 0.5));
    let mut p = Patch::default();
    let tone = p.add("wave", None).unwrap();
    let t = p.add("times", None).unwrap();
    p.connect(&tone, &t, "input", Default::default()).unwrap();
    p.connect(&t, kanade_core::graph::OUT, "left", Default::default()).unwrap();
    let level = |p: &Patch| { let mut u = unit(p); on(&mut u, 69); loud(&run(&mut u, 0.5)) };
    let half = level(&p);
    p.set(&t, "by", &json!(1)).unwrap();
    assert!((level(&p) / half - 2.0).abs() < 0.01, "{half}");
    // It survives a file, and one that is not installed only stays silent.
    let again: Patch = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(again, p);
    let lost: Patch = serde_json::from_str(&serde_json::to_string(&p).unwrap().replace("\"times\"", "\"nowhere\"")).unwrap();
    let mut u = PatchUnit::new(&lost, RATE, false, Scope::none(), |_| Ok(recording())).unwrap();
    assert!(u.problems[0].contains("nowhere"), "{:?}", u.problems);
    on(&mut u, 60);
    assert_eq!(loud(&run(&mut u, 0.2)), 0.0);

    assert!(no(program("endless", "(loop $l (br $l))", "")).contains("too long"));
    assert!(no(program("outside", "(f32.store (i32.const 99999999) (f32.const 1))", "")).contains("fault"));
    assert!(no(program("asks", TIMES, r#"(import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))"#)).contains("from outside"));
    assert!(no(program("Bad Name", TIMES, "")).contains("small letters"));
    assert!(no(program("greedy", TIMES, "").replace("\"memory\") 1", "\"memory\") 5000")).contains("cannot start"));
    assert!(no("(module)".into()).contains("memory"));
    assert!(no("no program".into()).contains("WebAssembly"));
}

/// Whoever plays, softly or hard: what is blown or bowed finds its pitch.
#[test]
fn bows_and_pipes_stay_in_tune_however_they_are_played() {
    let mut all = vec![];
    for a in [0.3, 0.6, 0.95] { for b in [0.2, 0.5, 0.9] { for c in [0.3, 0.7] {
        all.push((format!("bow speed {a} force {b} bright {c}"), json!({"name": "it", "part": "bow", "hz": "hz", "speed": a, "force": b, "bright": c})));
    } } }
    for a in [0.35, 0.65, 1.0] { for c in [0.1, 0.5, 0.9] { for shape in ["open", "closed"] {
        all.push((format!("{shape} pipe breath {a} bright {c}"), json!({"name": "it", "part": "pipe", "shape": shape, "hz": "hz", "breath": a, "bright": c})));
    } } }
    let wrong = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| for piece in all.chunks(all.len().div_ceil(4)) {
        let wrong = &wrong;
        s.spawn(move || for (name, part) in piece { for key in [43u8, 55, 62, 69, 79] {
            let p = patch(json!({"parts": [part], "out": "it"}));
            let mut u = unit(&p);
            on(&mut u, key);
            let x = run(&mut u, 1.4);
            let part = &x[(0.6 * RATE) as usize..(1.3 * RATE) as usize];
            let off = off(part, 440.0 * 2f32.powf((key as f32 - 69.0) / 12.0));
            // A bow that is moved fast and hardly pressed sounds rough, as in nature.
            if off.abs() > if name.starts_with("bow") { 20.0 } else { 9.0 } || loud(part) < 0.01 { wrong.lock().unwrap().push(format!("{name}, key {key}: {off} cents, level {:.3}", loud(part))) }
        } });
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
}

/// A strike is so short a noise that chance alone once made one ring out ten times as strongly as the next.
#[test]
fn equal_strikes_are_alike_but_no_copies() {
    let p = patch(json!({"parts": [
        {"name": "hiss", "part": "noise"}, {"name": "mallet", "part": "envelope", "attack": 0.0005, "decay": 0.0015, "sustain": 0, "release": 0.02},
        {"name": "bar", "part": "metal", "shape": "tuned", "input": "hiss * mallet", "hz": "hz", "ring": 2, "bright": 0.3}
    ], "out": "bar"}));
    let all: Vec<Vec<f32>> = (0..24).map(|i| {
        let mut u = unit(&p);
        u.event(0, Event::On { pitch: 60, velocity: 0.8, id: 1 + i * 7177, bends: false });
        run(&mut u, 0.4)
    }).collect();
    let db: Vec<f32> = all.iter().map(|x| 20.0 * loud(x).log10()).collect();
    let apart = db.iter().fold(f32::MIN, |a, b| a.max(*b)) - db.iter().fold(f32::MAX, |a, b| a.min(*b));
    assert!((0.05..4.0).contains(&apart), "{apart} dB from the softest to the loudest: {db:.1?}");
    assert!(all.windows(2).all(|w| w[0] != w[1]));
}

/// Every instrument made of recordings can be read, says who made it, and holds a note far longer than it was recorded.
/// None comes with Kanade, so this needs a folder that has them all, in KANADE_INSTRUMENTS.
#[test]
fn recorded_instruments_hold_their_notes() {
    use kanade_engine::packs;
    // One that is missing says so and stays silent.
    let play = |set: &str| patch(json!({"voices": 2, "parts": [{"name": "it", "part": "played", "set": set}], "out": "it.left", "right": "it.right"}));
    let mut u = unit(&play("lost"));
    assert!(u.problems[0].contains("lost"), "{:?}", u.problems);
    on(&mut u, 72);
    assert_eq!(loud(&run(&mut u, 0.3)), 0.0);
    assert!(packs::find("../violin").is_none());
    let Some(folder) = std::env::var_os("KANADE_INSTRUMENTS") else { return eprintln!("NOT CHECKED: no recorded instruments. Give their folder in KANADE_INSTRUMENTS") };
    packs::look_in(folder.as_ref());
    let all = packs::all();
    assert!(all.len() > 30, "{all:?}");
    for name in &all {
        let a = packs::about(name).unwrap();
        assert!(a.licence.starts_with("CC0") && !a.maker.is_empty() && a.link.starts_with("https://"), "{name}");
        assert!(a.keys().0 < a.keys().1, "{name}");
    }
    for set in ["violin", "flute", "strings", "ocarina"] {
        let mut u = unit(&play(set));
        assert!(u.problems.is_empty(), "{set}");
        on(&mut u, 72);
        let x = run(&mut u, 20.0);
        let each: Vec<f32> = x[RATE as usize..].chunks(RATE as usize / 2).map(loud).collect();
        let (low, high) = each.iter().fold((f32::MAX, 0f32), |m, l| (m.0.min(*l), m.1.max(*l)));
        assert!(low > high * 0.3, "{set} goes from {high} to {low}");
        // No step where it goes round: nothing jumps more than it does while it is played for the first time.
        let jump = |x: &[f32]| x.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).fold(0f32, f32::max);
        let first = jump(&x[4800..RATE as usize * 3]);
        assert!(jump(&x[RATE as usize * 3..]) < first * 2.5, "{set} clicks: {} after {first}", jump(&x[RATE as usize * 3..]));
    }
}
