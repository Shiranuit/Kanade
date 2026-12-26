//! Kept sounds in place of tracks: nobody hears which of the two plays.

use std::path::PathBuf;
use std::sync::Arc;

use kanade_core::*;
use kanade_engine::reel::Writer;
use kanade_engine::*;

const RATE: u32 = 48000;

/// The echoes of a reverb wander, so with one it also shows whether an effect that wakes moves on from the right place.
fn song(room: bool) -> (Project, Id) {
    let mut p = Project { tempo: vec![TempoPoint { beat: 0.0, bpm: 100.0 }], ..Default::default() };
    let sound: Patch = serde_json::from_str(r#"{ "parts": [
        { "name": "wave", "part": "stack", "shape": "saw", "hz": "hz" }, { "name": "breath", "part": "noise" }, { "name": "move", "part": "drift", "hz": 3 },
        { "name": "swell", "part": "envelope", "attack": 0.02, "decay": 0.3, "sustain": 0.6, "release": 0.4 }
    ], "out": "(wave + breath * 0.1) * swell * (0.8 + move * 0.2)", "voices": 8 }"#).unwrap();
    let t = p.add_instrument("Pad", Instrument::Patch(sound));
    p.add_effect(t, EffectKind::preset("delay").unwrap(), None).unwrap();
    if room { p.add_effect(t, EffectKind::preset("reverb").unwrap(), None).unwrap(); }
    let q = p.add_pattern("Notes", 32.0);
    Arc::make_mut(&mut p.patterns[0]).notes = (0..32).map(|i| Note::new(i as f64, if i % 4 == 0 { 3.5 } else { 0.7 }, 50 + (i * 5 % 17) as u8, 90)).collect();
    p.add_clip(t, 0.0, 32.0, Content::Pattern { pattern: q }).unwrap();
    (p, t)
}

/// The sound of the whole song, or of a part of it with what rings after it.
fn keep(p: &Project, range: Option<(f64, f64)>) -> PathBuf {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!("kanade-rest-{}-{}.sound", std::process::id(), COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let r = render(p, Box::new(NoPlugins), &Request { range, tail: 30.0, floor: 3e-6, ..Default::default() }, |_| true).unwrap();
    let mut w = Writer::new(&path, RATE).unwrap();
    w.push([&r.sound[0], &r.sound[1]]).unwrap();
    w.finish().unwrap();
    path
}

/// Plays for some seconds. At the given seconds, the track is told how to play from then on.
fn play(p: &Project, seconds: f64, turns: &[(f64, Stands)]) -> Vec<f32> {
    let mut b = Builder::new(RATE, Box::new(NoPlugins), true);
    let mut m = Mixer::new(RATE);
    m.swap(b.plan(p));
    m.play();
    let (mut out, mut turns) = (vec![], turns.iter().peekable());
    while out.len() < (seconds * RATE as f64) as usize {
        if let Some((_, s)) = turns.next_if(|t| out.len() as f64 >= t.0 * RATE as f64) {
            let plan = b.plan_with(p, s);
            plan.load_all();
            m.swap(plan);
        }
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        m.process(&mut l, &mut r);
        out.extend_from_slice(&l);
    }
    out
}
fn apart(a: &[f32], b: &[f32], from: f64, to: f64) -> f32 {
    let at = |s: f64| (s * RATE as f64) as usize;
    a[at(from)..at(to)].iter().zip(&b[at(from)..at(to)]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

/// The largest difference in loudness between seconds, in dB.
fn louder(a: &[f32], b: &[f32], from: f64) -> f32 {
    let rms = |x: &[f32]| (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt().max(1e-3);
    let at = (from * RATE as f64) as usize;
    a[at..].chunks(RATE as usize).zip(b[at..].chunks(RATE as usize)).map(|(a, b)| (20.0 * (rms(a) / rms(b)).log10()).abs()).fold(0.0, f32::max)
}

#[test]
fn a_kept_sound_takes_over_unheard() {
    for room in [false, true] {
        let (p, t) = song(room);
        let whole = keep(&p, None);
        let how = |own: bool, heard: bool| Stands::from([(t, Stand { whole: Some(whole.clone()), own, heard, ..Default::default() })]);
        let plain = play(&p, 19.0, &[]);
        assert!(plain.iter().any(|x| x.abs() > 0.05));
        // Goes over at 3 s, rests from 3.2 s on, is warmed up from 9 s on and plays itself again from 14 s on.
        let kept = play(&p, 19.0, &[(3.0, how(true, true)), (3.2, how(false, true)), (9.0, how(true, true)), (14.0, how(true, false)), (14.2, Stands::new())]);
        let (rest, after, loud) = (apart(&plain, &kept, 0.0, 14.0), apart(&plain, &kept, 14.0, 19.0), louder(&plain, &kept, 14.0));
        println!("room {room}: {rest} apart at rest, {after} and {loud} dB once it plays again");
        assert!(rest < 1e-5 && loud < 0.01 && after < 0.01);
        std::fs::remove_file(whole).unwrap();
    }
}

#[test]
fn a_loop_rings_on_while_its_tracks_rest() {
    for room in [false, true] {
        let (mut p, t) = song(room);
        let (from, to) = (5.0, 12.0);
        let (whole, round) = (keep(&p, None), keep(&p, Some((from, to))));
        p.loop_range = Some((from, to));
        let plain = play(&p, 20.0, &[]);
        let rests = |round: Option<PathBuf>| vec![(0.0, Stands::from([(t, Stand { whole: Some(whole.clone()), round, heard: true, ..Default::default() })]))];
        // The loop begins again at 7.2 s, 11.4 s and 15.6 s.
        let kept = play(&p, 20.0, &rests(Some(round.clone())));
        let (d, loud) = (apart(&plain, &kept, 0.0, 20.0), louder(&plain, &kept, 0.0));
        let cut = louder(&plain, &play(&p, 20.0, &rests(None)), 7.2);
        println!("room {room}: {d} and {loud} dB apart with the loop's own sound, {cut} dB without");
        assert!(loud < 1.5 && (room || d < 0.05));
        for f in [whole, round] { std::fs::remove_file(f).unwrap() }
    }
}

/// Played again from the middle, a song gives the same as from its start, once what came before no longer rings.
#[test]
fn the_middle_can_be_played_again() {
    let (p, _) = song(true);
    let whole = |from: i64| {
        let (mut first, mut out) = (None, vec![]);
        let (problems, over) = again(&p, Box::new(NoPlugins), RATE, from, |at, s| { first.get_or_insert(at); out.extend_from_slice(s[0]); true });
        assert!(problems.is_empty() && over);
        (first.unwrap() as usize, out)
    };
    let r = render(&p, Box::new(NoPlugins), &Request { tail: 30.0, floor: 3e-6, ..Default::default() }, |_| true).unwrap();
    let (zero, all) = whole(0);
    assert!(zero == 0 && all[..r.sound[0].len().min(all.len())] == r.sound[0][..r.sound[0].len().min(all.len())]);
    let (first, part) = whole(4 * RATE as i64);
    assert!(first.abs_diff(4 * RATE as usize) <= BLOCK);
    let d = |s: usize| (s * RATE as usize..(s + 1) * RATE as usize).map(|i| (all[i] - part[i - first]).abs()).fold(0f32, f32::max);
    println!("apart after 4, 8, 12 and 16 s: {:?}", [4, 8, 12, 16].map(d));
    assert!(d(16) < 2e-5, "{}", d(16));
}
