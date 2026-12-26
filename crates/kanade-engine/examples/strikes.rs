//! How much the loudness of equal notes differs by chance alone, for each instrument: `strikes [draws]`.
use kanade_core::Patch;
use kanade_engine::patch::PatchUnit;
use kanade_engine::scope::Scope;
use kanade_engine::*;

const RATE: f32 = 48000.0;

/// The loudest 0.2 seconds of one note, in dB.
fn loud(p: &Patch, id: u32) -> f32 {
    let mut u = PatchUnit::new(p, RATE, false, Scope::none(), |_| kanade_core::fail("no files")).unwrap();
    u.event(0, Event::On { pitch: 60, velocity: 0.8, id, bends: false });
    let mut sums = vec![];
    for b in 0..188 {
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        u.process(&mut l, &mut r, &Context { rate: RATE, playing: true, bpm: 100.0, beat: b as f64 * 0.00889, sample: (b * BLOCK) as i64, beats_per_bar: 4 });
        sums.push(l.iter().chain(&r).map(|x| x * x).sum::<f32>());
    }
    10.0 * sums.windows(38).map(|w| w.iter().sum::<f32>()).fold(1e-9, f32::max).log10()
}

fn main() {
    fast_floats();
    let draws: u32 = std::env::args().nth(1).and_then(|x| x.parse().ok()).unwrap_or(24);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../library");
    let mut all = vec![];
    for file in ["keys", "plucks", "strings", "winds", "voices", "bells", "pads", "leads", "basses", "drums"] {
        for p in serde_json::from_str::<Vec<Patch>>(&std::fs::read_to_string(root.join(format!("{file}.json"))).unwrap()).unwrap() {
            let l: Vec<f32> = (0..draws).map(|i| loud(&p, 1 + i * 7177)).collect();
            let middle = l.iter().sum::<f32>() / l.len() as f32;
            let spread = (l.iter().map(|x| (x - middle).powi(2)).sum::<f32>() / l.len() as f32).sqrt();
            all.push((spread, l.iter().fold(f32::MIN, |a, b| a.max(*b)) - l.iter().fold(f32::MAX, |a, b| a.min(*b)), middle, p.name));
        }
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("spread, from the softest to the loudest, middle, in dB");
    for (s, w, m, n) in all.iter().take(30) { println!("{s:5.2} {w:6.1} {m:7.1}  {n}"); }
    println!("{} of {} differ by more than 3 dB between the softest and the loudest", all.iter().filter(|x| x.1 > 3.0).count(), all.len());
}
