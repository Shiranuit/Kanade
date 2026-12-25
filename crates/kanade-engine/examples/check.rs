//! `check folder font.sf2`: reads sound files, measures speed, and plays two songs at once, silently.
use kanade_core::*;
use kanade_engine::*;
use std::time::{Duration, Instant};

fn song(font: &str, master: f32) -> Project {
    let mut p = Project::default();
    let track = p.add_track("All");
    let q = p.add_pattern("P", 8.0);
    for i in 0..16u8 {
        let sound = if i % 2 == 0 { Instrument::Synth(Synth::default()) } else { Instrument::SoundFont { path: font.into(), bank: 0, program: [77, 106, 107, 48][i as usize / 2 % 4] } };
        let c = p.add_channel(&format!("C{i}"), sound);
        let out = p.channels[i as usize].output;
        p.add_effect(out, EffectKind::preset("eq").unwrap(), None).unwrap();
        p.add_effect(out, EffectKind::preset("compressor").unwrap(), None).unwrap();
        let (notes, _) = notation::melody("D4:1 F4 A4 C5 | [D4 F4 A4]:4", c, 0.0, 90).unwrap();
        p.pattern_mut(q).unwrap().notes.extend(notes);
    }
    p.add_effect(MASTER, EffectKind::preset("reverb").unwrap(), None).unwrap();
    p.add_effect(MASTER, EffectKind::preset("limiter").unwrap(), None).unwrap();
    p.mixer[0].gain_db = master;
    p.add_clip(track, 0.0, 64.0, Content::Pattern { pattern: q }).unwrap();
    p
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let mut seen = std::collections::BTreeMap::<String, (u32, u32, f64, String)>::new();
    let mut open = vec![std::path::PathBuf::from(&a[1])];
    while let Some(d) = open.pop() {
        for e in std::fs::read_dir(d)?.flatten() {
            let p = e.path();
            if p.is_dir() { open.push(p); continue }
            let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            if !["wav", "flac", "mp3", "ogg", "aif", "aiff"].contains(&ext.as_str()) { continue }
            let s = seen.entry(ext).or_default();
            if s.0 + s.1 >= 60 { continue }
            match Sample::read(&p) { Ok(x) => { s.0 += 1; s.2 += x.seconds() } Err(e) => { s.1 += 1; s.3 = e.0 } }
        }
    }
    println!("files (read, failed, seconds, last error): {seen:?}");
    let t = Instant::now();
    Library::new(48000).font(a[2].as_ref())?;
    println!("loading the font takes {:.2} s", t.elapsed().as_secs_f32());
    let t = Instant::now();
    let r = render(&song(&a[2], 0.0), Box::new(NoPlugins), &Request::default(), |_| true)?;
    let made = r.sound[0].len() as f32 / r.rate as f32;
    println!("export: {made:.1} s of sound in {:.2} s ({:.0} times faster than playing), peak {:.3}, problems {:?}", t.elapsed().as_secs_f32(), made / t.elapsed().as_secs_f32(), r.sound[0].iter().fold(0f32, |a, b| a.max(b.abs())), r.problems);
    let mut players = vec![];
    for i in 0..2 {
        let p = song(&a[2], -100.0);
        let mut q = Player::open(Box::new(NoPlugins), &Default::default())?;
        println!("player {i}: {} at {} Hz", q.device, q.rate);
        q.update(&p);
        q.seek(&p, i as f64 * 8.0);
        q.play();
        players.push((p, q));
    }
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(700));
        for (p, q) in &mut players { q.update(p); }
        println!("beats {:?}, load {:?} %", players.iter().map(|(p, q)| (q.beat(p) * 100.0).round() / 100.0).collect::<Vec<_>>(), players.iter().map(|(_, q)| q.shared.load.load(std::sync::atomic::Ordering::Relaxed) as f32 / 10.0).collect::<Vec<_>>());
    }
    Ok(())
}
