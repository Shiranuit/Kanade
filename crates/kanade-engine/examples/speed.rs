//! How much Kanade can play live, at 48 kHz: ever more tracks on ever more cores, asked for a piece of sound every 10 ms
//! as a sound card does. With `speed song.kanade 1 4` a song instead, from beginning to end and as fast as it can.
//! `speed 32 1 4` plays
//! 32 tracks on one core, and then on 4; with `live` at the end through the sound card (muted when KANADE_SILENT is set). `boxes` tells it for each sound by itself.
use kanade_core::{*, extension};
use kanade_engine::*;
use std::time::{Duration, Instant};

const RATE: u32 = 48000;
const PIECE: usize = 480;

/// Shares of the time there is for each piece of sound.
fn say(name: &str, mut all: Vec<f64>) {
    let mean = all.iter().sum::<f64>() / all.len() as f64;
    let (worst, _) = all.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap_or((0, &0.0));
    let late = all.iter().filter(|x| **x > 100.0).count();
    all.sort_by(f64::total_cmp);
    println!("{name:<46} {mean:6.1} % on average, one in a hundred above {:.1} %, at worst {:.1} % (number {worst}), {late} of {} too late", all[all.len() * 99 / 100], all[all.len() - 1], all.len());
}

fn play(p: &Project, cores: usize, seconds: f64, paced: bool) -> Vec<f64> {
    let mut mixer = Mixer::new(RATE);
    mixer.set_cores(cores, true);
    let plan = Builder::new(RATE, Box::new(NoPlugins), false).plan(p);
    mixer.swap(plan);
    mixer.play();
    let (mut l, mut r) = ([0.0; PIECE], [0.0; PIECE]);
    let (start, long) = (Instant::now(), PIECE as f64 / RATE as f64);
    (0..(seconds / long) as usize).map(|i| {
        if paced { while let Some(early) = (start + Duration::from_secs_f64(i as f64 * long)).checked_duration_since(Instant::now()) { std::thread::sleep(early) } }
        let t = Instant::now();
        mixer.process(&mut l, &mut r);
        std::hint::black_box((&l, &r));
        t.elapsed().as_secs_f64() / long * 100.0
    }).collect()
}

/// Every track holds four notes, and has an EQ, a compressor and a send to one reverb. A limiter ends it all.
fn many(sounds: &[Patch], tracks: usize) -> Result<Project> {
    let kind = |k: &str| EffectKind::preset(k).expect("there is one");
    let mut p = Project::default();
    let hall = p.add_track("Hall", Source::Bus);
    p.add_effect(hall, kind("reverb"), None)?;
    p.add_effect(MASTER, kind("limiter"), None)?;
    for i in 0..tracks {
        // In a mixed order, so that every number of tracks is a fair one.
        let t = p.add_instrument(&format!("{i}"), Instrument::Patch(sounds[i * 37 % sounds.len()].clone().into()));
        p.add_effect(t, kind("eq"), None)?;
        p.add_effect(t, kind("compressor"), None)?;
        let track = p.tracks.iter_mut().find(|x| x.id == t).expect("just added");
        track.gain_db = -20.0;
        track.sends.push(Send { to: hall, gain_db: -12.0 });
        let q = p.add_pattern(&format!("{i}"), 8.0);
        let notes = (0..4).map(|k| Note { start: 0.0, length: 8.0, pitch: 45 + (i as u8 % 36 * 5 + k * 7) % 36, velocity: 100, bend: Default::default() }).collect();
        std::sync::Arc::make_mut(p.patterns.iter_mut().find(|x| x.id == q).expect("just added")).notes = notes;
        p.add_clip(t, 0.0, 8.0, Content::Pattern { pattern: q })?;
    }
    Ok(p)
}

fn main() -> Result<()> {
    fast_floats();
    be_urgent();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    kanade_engine::extension::prepare();
    for e in std::fs::read_dir(root.join("extensions/ready"))?.flatten() { extension::put(&std::fs::read(e.path())?, None)?; }
    let cores: Vec<usize> = std::env::args().skip(2).filter_map(|c| c.parse().ok()).collect();
    let what = std::env::args().nth(1);
    let tracks: Option<usize> = what.as_ref().and_then(|w| w.parse().ok());
    if let (Some(song), None) = (what, tracks) {
        let p = file::load(song.as_ref(), &std::env::temp_dir().join("kanade-speed"))?;
        for cores in cores { say(&format!("{} tracks, {} effects, {cores} cores", p.tracks.len(), p.effects().count()), play(&p, cores, p.clock().seconds(p.end()), false)) }
        return Ok(());
    }
    let mut sounds: Vec<Patch> = vec![];
    for f in ["keys", "plucks", "strings", "winds", "voices", "bells", "pads", "leads", "basses", "drums"] { sounds.extend(serde_json::from_str::<Vec<Patch>>(&std::fs::read_to_string(root.join(format!("library/{f}.json")))?).map_err(|e| Error(e.to_string()))?) }
    if let Some(tracks) = tracks {
        let p = many(&sounds, tracks)?;
        if std::env::args().any(|a| a == "live") {
            for cores in cores { for rate in [None, Some(48000)] {
                let mut q = Player::open(Box::new(NoPlugins), &Wanted { cores, rate, ..Default::default() })?;
                q.update(&p, None);
                q.play();
                std::thread::sleep(Duration::from_secs(1));
                let (t, from) = (Instant::now(), q.beat(&p));
                let load: Vec<f32> = (0..15).map(|_| { std::thread::sleep(Duration::from_millis(200)); q.shared.load.load(std::sync::atomic::Ordering::Relaxed) as f32 / 10.0 }).collect();
                let pace = (p.clock().seconds(q.beat(&p)) - p.clock().seconds(from)) / t.elapsed().as_secs_f64();
                println!("{tracks} tracks at {} Hz on {cores} cores: load {:.1} % on average, {pace:.3} s of the song in a second", q.rate, load.iter().sum::<f32>() / load.len() as f32);
            } }
            return Ok(());
        }
        for cores in cores { say(&format!("{tracks} tracks, {} notes, {cores} cores", tracks * 4), play(&p, cores, 2.0, true)) }
        return Ok(());
    }
    for tracks in [16, 32, 64, 128, 192] {
        let p = many(&sounds, tracks)?;
        for cores in [1, 4, 6, 8] {
            if cores == 1 && tracks > 64 || cores == 4 && tracks > 128 { continue }
            say(&format!("{tracks} tracks, {} notes, {cores} cores", tracks * 4), play(&p, cores, 2.0, true));
        }
    }
    Ok(())
}
