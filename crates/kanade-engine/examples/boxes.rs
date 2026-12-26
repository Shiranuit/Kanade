//! Time each sound that comes with Kanade needs, and whether it still sounds as before a change:
//! `boxes keep folder` writes all of them down, `boxes same folder` compares with that. Without either it only takes the time.
use kanade_core::{Patch, extension};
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
fn run(u: &mut PatchUnit, blocks: usize, mut at: impl FnMut(&mut PatchUnit, usize), mut then: impl FnMut(&[f32], &[f32])) {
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

fn main() {
    fast_floats();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    kanade_engine::extension::prepare();
    for e in std::fs::read_dir(root.join("extensions/ready")).unwrap().flatten() { extension::put(&std::fs::read(e.path()).unwrap(), None).unwrap(); }
    let a: Vec<String> = std::env::args().collect();
    let folder = a.get(2).map(PathBuf::from);
    let (mut costs, mut far) = (vec![], vec![]);
    for (file, effect) in FILES {
        let list: Vec<Patch> = serde_json::from_str(&std::fs::read_to_string(root.join(format!("library/{file}.json"))).unwrap()).unwrap();
        for p in list {
            // `hair` is by how much the first note is struck harder.
            let sound = |hair: f32| {
                // Two notes, a slide, a softer moment, a third note, and all of them let go.
                let mut now: Vec<f32> = vec![];
                run(&mut unit(&p, effect), 400, |u, b| match b {
                    0 => u.event(0, on(60, 0.8 + hair, 1)),
                    40 => u.event(17, on(67, 0.4, 2)),
                    90 => u.event(0, Event::Bend { id: 1, by: 2.0, gain: 0.5 }),
                    140 => u.event(100, on(43, 1.0, 3)),
                    260 => u.event(5, Event::AllOff),
                    _ => {}
                }, |l, r| { now.extend(l); now.extend(r) });
                now
            };
            if let Some(f) = &folder {
                let now = sound(0.0);
                let at = f.join(format!("{file} {}.raw", p.name));
                if a[1] == "keep" { std::fs::create_dir_all(f).unwrap(); std::fs::write(at, now.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>()).unwrap(); }
                else {
                    let old: Vec<f32> = std::fs::read(&at).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
                    let sum = |x: &mut dyn Iterator<Item = f32>| x.map(|x| (x * x) as f64).sum::<f64>();
                    let apart = |a: &[f32], b: &[f32]| 10.0 * (sum(&mut a.iter().zip(b).map(|(a, b)| a - b)) / sum(&mut a.iter().copied()).max(1e-12)).max(1e-20).log10();
                    let db = apart(&old, &now);
                    // Some are so touchy that any small thing changes them. Then a hair's difference in strength does the same.
                    let hair = if db > -90.0 { format!(". A note struck a ten-millionth harder moves it by {:.1} dB", apart(&now, &sound(1.2e-7))) } else { String::new() };
                    far.push((db, format!("{} is from before{hair}", p.name)));
                }
            }
            // The best of many short runs, as others use the processor too.
            let best = (0..20).map(|_| {
                let mut u = unit(&p, effect);
                if !effect { u.event(0, on(57, 0.8, 1)) }
                let t = Instant::now();
                run(&mut u, 50, |_, _| {}, |l, r| { std::hint::black_box((l, r)); });
                t.elapsed().as_secs_f64() / (50.0 * BLOCK as f64 / RATE as f64) * 100.0
            }).fold(f64::MAX, f64::min);
            costs.push((best, p.name, effect));
        }
    }
    costs.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (x, name, effect) in &costs { println!("{x:6.2} %  {name}{}", if *effect { " (effect)" } else { "" }) }
    let notes: Vec<f64> = costs.iter().filter(|c| !c.2).map(|c| c.0).collect();
    println!("One note of an instrument, with its room: {:.2} % of a core in the middle, all {} together {:.1} %", notes[notes.len() / 2], notes.len(), notes.iter().sum::<f64>());
    far.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (db, name) in &far { println!("{db:7.1} dB  is how far {name}") }
}
