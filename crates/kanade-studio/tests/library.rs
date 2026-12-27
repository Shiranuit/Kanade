//! Every sound that comes with Kanade: in tune, as loud as the others, and never out of hand.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use kanade_core::Patch;
use kanade_core::patch::PartKind;
use kanade_engine::patch::PatchUnit;
use kanade_engine::scope::Scope;
use kanade_engine::unit::{Context, Event, Unit};
use kanade_studio::Studio;
use kanade_studio::ready::Ready;

const RATE: f32 = 48000.0;
/// How loud the loudest moment of a note is meant to be, in LUFS, and the most a single hard note may reach.
const LOUD: f64 = -20.0;
const PEAK: f32 = 0.9;

type Sides = [Vec<f32>; 2];

fn unit(p: &Patch, effect: bool) -> PatchUnit {
    let u = PatchUnit::new(p, RATE, effect, Scope::none(), |_| kanade_core::fail("no files")).unwrap();
    assert!(u.problems.is_empty(), "{}: {:?}", p.name, u.problems);
    u
}
fn run(u: &mut PatchUnit, seconds: f32, input: impl Fn(usize) -> f32) -> Sides {
    let mut out: Sides = Default::default();
    while out[0].len() < (seconds * RATE) as usize {
        let at = out[0].len();
        let mut l: [f32; 256] = std::array::from_fn(|i| input(at + i));
        let mut r = l;
        u.process(&mut l, &mut r, &Context { rate: RATE, playing: true, bpm: 100.0, beat: at as f64 / RATE as f64 * 100.0 / 60.0, sample: at as i64, beats_per_bar: 4 });
        out[0].extend(l);
        out[1].extend(r);
    }
    out
}
/// `draw` is for what chance does in it: every note of a song has a number of its own.
fn note(p: &Patch, key: u8, velocity: f32, held: f32, after: f32, draw: u32) -> (Sides, usize) {
    let mut u = unit(p, false);
    u.event(0, Event::On { pitch: key, velocity, id: 1 + draw * 7177, bends: false });
    let mut x = run(&mut u, held, |_| 0.0);
    let end = x[0].len();
    u.event(0, Event::Off { pitch: key, id: 1 + draw * 7177 });
    let y = run(&mut u, after, |_| 0.0);
    for (a, b) in x.iter_mut().zip(y) { a.extend(b) }
    (x, end)
}
fn peak(x: &Sides) -> f32 {
    x.iter().flatten().fold(0.0, |m, v| if v.is_finite() { m.max(v.abs()) } else { f32::INFINITY })
}
fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}
/// The loudest 0.4 seconds, as an ear hears them.
fn loudest(x: &Sides) -> f64 {
    let piece = (RATE * 0.4) as usize;
    // Ends on its own, so short sounds count with the silence after them, as they do in music.
    let mut m = ebur128::EbuR128::new(2, RATE as u32, ebur128::Mode::M).unwrap();
    let mut best = f64::NEG_INFINITY;
    let mut l = x[0].clone();
    let mut r = x[1].clone();
    l.resize(l.len().max(piece * 2), 0.0);
    r.resize(l.len(), 0.0);
    for (a, b) in l.chunks(2400).zip(r.chunks(2400)) {
        m.add_frames_planar_f32(&[a, b]).unwrap();
        best = best.max(m.loudness_momentary().unwrap());
    }
    best
}
/// How far the strongest pitch near one of the first partials lies from it, in hundredths of a semitone.
fn off(x: &[f32], hz: f32) -> f32 {
    // Thinned out, with a coarse look first: exact enough, and quick.
    let x: Vec<f32> = x.chunks(4).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
    let rate = RATE as f64 / 4.0;
    let level = |f: f64| {
        let (mut a, mut b) = (0f64, 0f64);
        let step = f / rate * std::f64::consts::TAU;
        for (i, v) in x.iter().enumerate() {
            let shape = 0.5 - 0.5 * (i as f64 / x.len() as f64 * std::f64::consts::TAU).cos();
            let (s, c) = (i as f64 * step).sin_cos();
            (a, b) = (a + *v as f64 * s * shape, b + *v as f64 * c * shape);
        }
        a * a + b * b
    };
    let near = |c: i32, of: f64| level(hz as f64 * of * 2f64.powf(c as f64 / 1200.0));
    let (_, best, of) = [0.5, 1.0, 2.0].into_iter().flat_map(|of| (-90..=90).step_by(15).map(move |c| (c, of))).map(|(c, of)| (near(c, of), c, of)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
    (best - 14..=best + 14).step_by(2).map(|c| (near(c, of), c)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1 as f32
}
/// The same from all its overtones alike. The lowest of trembling strings are blurred, and say little.
fn off_overtones(x: &[f32], hz: f32) -> f32 {
    const N: usize = 1 << 18;
    let mut s: Vec<_> = x.iter().enumerate().map(|(i, v)| rustfft::num_complex::Complex32::from(v * (0.5 - 0.5 * (i as f32 / x.len() as f32 * std::f32::consts::TAU).cos()))).collect();
    s.resize(N, Default::default());
    rustfft::FftPlanner::new().plan_fft_forward(N).process(&mut s);
    // As wide as a vibrato.
    let near = |k: usize, c: i32| (-5..=5).map(|w| s[(hz * k as f32 * 2f32.powf((c + w * 4) as f32 / 1200.0) / RATE * N as f32).round() as usize].norm_sqr()).sum::<f32>();
    let all: Vec<Vec<f32>> = (1..7).filter(|k| hz * *k as f32 <= 9000.0).map(|k| (-45..=45).map(|c| near(k, c * 2)).collect()).collect();
    let level = |i: usize| all.iter().map(|k| (k[i] + k.iter().fold(0f32, |a, b| a.max(*b)) * 1e-3).ln()).sum::<f32>();
    (0..91).max_by(|a, b| level(*a).total_cmp(&level(*b))).unwrap() as f32 * 2.0 - 90.0
}

fn instrument(r: &Ready, wrong: &mut Vec<String>) -> String {
    let p = &r.patch;
    let keys: Vec<u8> = match (r.group.as_str(), p.name.as_str()) { ("Basses", _) => vec![28, 36, 43], (_, "Drum kit") => vec![36, 38, 42, 45, 46, 49, 37], ("Drums", _) => vec![43, 48, 55], ("Bowed strings", "Low strings") => vec![48, 55, 62], (_, "Solo violin") => vec![55, 67, 79], _ => vec![48, 60, 72] };
    // Recorded ones are measured where they were recorded.
    let keys = r.keys().map_or(keys, |(a, b)| [1, 3, 5].map(|i| a + (b - a) / 6 * i).to_vec());
    // Sets of drums: some of the things on their keys.
    let keys = kanade_studio::sources::names(p).map_or(keys, |n| { let all: Vec<u8> = n.keys().copied().collect(); (0..7).map(|i| all[i * (all.len() - 1) / 6]).collect() });
    let pitched = !p.name.ends_with(", falling") && !p.name.ends_with(", buzzing") && !p.tags.iter().any(|t| t == "unpitched");
    let chance = p.parts.iter().any(|q| matches!(q.kind, PartKind::Noise | PartKind::Random { .. } | PartKind::Drift { .. } | PartKind::Stack { .. } | PartKind::Grains { .. } | PartKind::Bow { .. } | PartKind::Pipe { .. }));
    // After a short recorded note there is only the ringing of wood and room, whose pitch is not that of the note.
    let faint = if r.keys().is_some() { 0.2 } else { 0.05 };
    // The pitch of a stroke that is over in a tenth of a second cannot be told more exactly.
    let brief = r.keys().is_some() && { let y = note(p, keys[1], 0.8, 1.0, 0.0, 0).0; let part = |a: f32, b: f32| rms(&y[0][(a * RATE) as usize..(b * RATE) as usize]); part(0.3, 0.5) < part(0.0, 0.15) * 0.15 };
    let (mut loud, mut most, mut tune, mut cost, mut last) = (vec![], 0f32, vec![], 0f32, 0f32);
    for k in &keys {
        let began = Instant::now();
        let (x, end) = note(p, *k, 0.8, 2.2, 9.0, 0);
        cost = cost.max(began.elapsed().as_secs_f32() / 11.2 * 100.0);
        // The same note may come out a little differently each time, so several of them count.
        let all: Vec<f64> = std::iter::once(loudest(&x)).chain((1..if chance { 6 } else { 1 }).map(|d| loudest(&note(p, *k, 0.8, 2.2, 0.2, d).0))).collect();
        loud.push(all.iter().sum::<f64>() / all.len() as f64);
        if pitched {
            // Without vibrato, and early in those that are soon over.
            let mut q = p.clone();
            for v in q.knobs.iter_mut().filter(|v| v.name == "vibrato") { v.value = 0.0 }
            let pitch = |draw| {
                let y = &note(&q, *k, 0.8, 1.7, 0.0, draw).0[0];
                let part = |a: f32, b: f32| &y[(a * RATE) as usize..(b * RATE) as usize];
                let (y, hz) = (if rms(part(0.7, 1.7)) > rms(part(0.03, 0.5)) * faint { part(0.7, 1.7) } else { part(0.03, 0.5) }, 440.0 * 2f32.powf((*k as f32 - 69.0) / 12.0));
                let a = off(y, hz);
                if r.keys().is_none() || a.abs() < 12.0 { return a }
                let b = off_overtones(y, hz);
                if b.abs() < a.abs() { b } else { a }
            };
            // Waves that wander by chance may be a little off for a moment, but not on the whole.
            let mut all = vec![pitch(0)];
            if chance && all[0].abs() > 9.0 { all.extend((1..5).map(pitch)); all.sort_by(f32::total_cmp) }
            tune.push(all[all.len() / 2]);
        }
        last = last.max(rms(&x[0][x[0].len() - 9600..]) / rms(&x[0][..end]).max(1e-9));
        most = most.max(peak(&note(p, *k, 1.0, 0.8, 0.1, 0).0));
    }
    let middle = loud.iter().sum::<f64>() / loud.len() as f64;
    let by = 10f64.powf((LOUD - middle) / 20.0).min((PEAK / most) as f64);
    let name = &p.name;
    let mut no = |t: String| wrong.push(format!("{name}: {t}"));
    if (by.log10() * 20.0).abs() > 1.5 { no(format!("should be {:+.1} dB louder", by.log10() * 20.0)) }
    if most > 1.0 { no(format!("reaches {most:.2}")) }
    // Players waver, and those who were recorded do so in the recording.
    // Many waves side by side beat against each other, so their pitch wanders around the right one.
    // A kettle drum has no exact multiples: its tones agree on a pitch only roughly.
    let kettle = p.name.starts_with("Timpani");
    let wide = p.parts.iter().any(|q| matches!(&q.kind, PartKind::Stack { spread, .. } if spread.number().is_none_or(|s| s > 7.0)));
    if tune.iter().any(|t| t.abs() > if kettle { 60.0 } else if wide || brief { 36.0 } else if r.keys().is_some() { 24.0 } else { 9.0 }) { no(format!("out of tune by {tune:?}")) }
    if last > 0.02 { no(format!("does not end: {last:.3} is left")) }
    if loud.iter().any(|l| *l < middle - 12.0) { no(format!("uneven over the keys: {loud:.0?}")) }
    // Whatever its knobs are turned to, it stays a sound.
    for i in 0..p.knobs.len() {
        for v in [p.knobs[i].low, p.knobs[i].high] {
            let mut q = p.clone();
            q.knobs[i].value = v;
            let x = note(&q, keys[1], 1.0, 1.4, 0.2, 0).0;
            if !(0.003..=2.0).contains(&peak(&x)) { no(format!("with {} at {v} it reaches {}", p.knobs[i].name, peak(&x))) }
        }
    }
    format!("LEVEL\t{name}\t{by:.4}\t{:16} {loud:.0?} LUFS, peak {most:.2}, off {tune:?}, left {last:.4}, {cost:.1} %", r.group)
}

fn effect(r: &Ready, wrong: &mut Vec<String>) -> String {
    let p = &r.patch;
    // Notes of a plucked sound, then nothing.
    let music = |at: usize| {
        let t = at as f32 / RATE;
        if t > 4.0 { return 0.0 }
        let hz = [220.0, 277.2, 329.6, 440.0][(t * 2.0) as usize % 4];
        (1..8).map(|k| (t * hz * k as f32 * std::f32::consts::TAU).sin() / k as f32).sum::<f32>() * (-(t % 0.5) * 6.0).exp() * 0.25
    };
    let dry: Sides = { let x: Vec<f32> = (0..(4.0 * RATE) as usize).map(music).collect(); [x.clone(), x] };
    let began = Instant::now();
    let x = run(&mut unit(p, true), 14.0, music);
    let cost = began.elapsed().as_secs_f32() / 14.0 * 100.0;
    let (a, b) = (loudest(&dry), loudest(&x));
    let name = &p.name;
    let mut no = |t: String| wrong.push(format!("{name}: {t}"));
    if !(-5.5..=3.0).contains(&(b - a)) { no(format!("changes how loud it is by {:+.1} dB", b - a)) }
    let left = rms(&x[0][x[0].len() - 9600..]) / rms(&x[0][..192000]).max(1e-9);
    if left > 0.03 { no(format!("does not end: {left:.3} is left")) }
    if !(0.05..=1.5).contains(&peak(&x)) { no(format!("reaches {}", peak(&x))) }
    for i in 0..p.knobs.len() {
        for v in [p.knobs[i].low, p.knobs[i].high] {
            let mut q = p.clone();
            q.knobs[i].value = v;
            let x = run(&mut unit(&q, true), 6.0, music);
            if !(0.01..=3.0).contains(&peak(&x)) { no(format!("with {} at {v} it reaches {}", p.knobs[i].name, peak(&x))) }
        }
    }
    format!("LEVEL\t{name}\t{:.4}\t{:16} {:+.1} dB, peak {:.2}, left {left:.4}, {cost:.1} %", 10f64.powf((a - b) / 20.0), r.group, b - a, peak(&x))
}

#[test]
fn every_ready_made_sound_is_good_to_use() {
    let home = std::env::temp_dir().join(format!("kanade-library-{}", std::process::id()));
    let all: Arc<Vec<Ready>> = Studio::new(&home).ready();
    let _ = std::fs::remove_dir_all(&home);
    // Their recordings do not come with Kanade, so those that need them are only checked where a folder has them.
    let folder = std::env::var_os("KANADE_INSTRUMENTS");
    if let Some(f) = &folder { kanade_engine::packs::look_in(f.as_ref()) }
    assert!(all.len() > 80, "{} sounds", all.len());
    let mut names: Vec<String> = all.iter().map(|r| r.patch.name.to_lowercase()).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), all.len(), "each has a name of its own");
    let only = std::env::var("ONLY").unwrap_or_default();
    let (next, wrong) = (AtomicUsize::new(0), std::sync::Mutex::new(vec![]));
    std::thread::scope(|s| for _ in 0..3 {
        s.spawn(|| { kanade_engine::fast_floats(); while let Some(r) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
            if !format!("{}: {}", r.group, r.patch.name).contains(&only) { continue }
            if folder.is_none() && !kanade_studio::sources::missing(&r.patch).is_empty() { println!("{}: NOT CHECKED, KANADE_INSTRUMENTS is not set", r.patch.name); continue }
            let mut w = vec![];
            let p = &r.patch;
            if p.about.is_empty() || p.tags.is_empty() { w.push(format!("{}: says nothing about itself", p.name)) }
            let wires = p.wires();
            for b in p.nodes() { if !wires.iter().any(|x| kanade_core::graph::owner(&x.from) == b) { w.push(format!("{}: {b} is not used", p.name)) } }
            if let Err(e) = p.program(r.effect) { w.push(format!("{}: {e}", p.name)) } else { println!("{}", if r.effect { effect(r, &mut w) } else { instrument(r, &mut w) }) }
            wrong.lock().unwrap().extend(w);
        } });
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
