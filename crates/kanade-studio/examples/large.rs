//! How a large song plays live before and after its tracks rest: `large 128` builds one with so many tracks, each with
//! notes all the time, two effects and a send to one reverb. Muted when KANADE_SILENT is set.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kanade_core::*;
use kanade_studio::Studio;
use kanade_studio::settings::When;

fn main() -> Result<()> {
    let tracks: usize = std::env::args().nth(1).and_then(|x| x.parse().ok()).unwrap_or(128);
    let home = std::env::temp_dir().join(format!("kanade-large-{}", std::process::id()));
    let studio = Studio::new(&home);
    let sounds: Vec<Patch> = studio.ready().iter().filter(|r| !r.effect).map(|r| r.patch.clone()).collect();
    let mut p = Project::default();
    let hall = p.add_track("Hall", Source::Bus);
    p.add_effect(hall, EffectKind::preset("reverb").expect("there is one"), None)?;
    p.add_effect(MASTER, EffectKind::preset("limiter").expect("there is one"), None)?;
    let mut ids = vec![];
    for i in 0..tracks {
        let t = p.add_instrument(&format!("{i}"), Instrument::Patch(sounds[i * 37 % sounds.len()].clone()));
        for e in ["eq", "compressor"] { p.add_effect(t, EffectKind::preset(e).expect("there is one"), None)?; }
        let track = p.track_mut(t)?;
        (track.gain_db, track.sends) = (-20.0, vec![Send { to: hall, gain_db: -12.0 }]);
        let q = p.add_pattern(&format!("{i}"), 64.0);
        Arc::make_mut(p.patterns.iter_mut().find(|x| x.id == q).expect("just added")).notes = (0..64).map(|k| Note::new((k / 4 * 4) as f64, 4.0, 45 + ((i * 5 + k * 7) % 36) as u8, 100)).collect();
        p.add_clip(t, 0.0, 64.0, Content::Pattern { pattern: q })?;
        ids.push(t);
    }
    p.loop_range = Some((0.0, 64.0));
    let song = studio.workspace.create(p);
    studio.settings.change(|s| (s.cache, s.kept) = (When::Never, Some(20)));
    let live = studio.live(song.id)?;
    println!("{} problems", live.ready().len());
    live.play(Some(0.0));
    // How it plays when nothing is kept, to compare with.
    let mut alone = vec![];
    for _ in 0..24 { std::thread::sleep(Duration::from_millis(500)); alone.push(live.status().load * 100.0) }
    println!("without kept sounds: load {:.1} % on average, {:.1} at most; {} cores for the work, {:.1} of {} GB of memory", alone[4..].iter().sum::<f32>() / 20.0, alone[4..].iter().fold(0f32, |a, b| a.max(*b)), studio.cores.limit(), kanade_studio::cores::memory_used(), studio.settings.get().memory_gb());
    studio.settings.change(|s| s.cache = When::Large);
    let start = Instant::now();
    let say = |what: &str| { let s = live.status(); println!("{:5.1} s {what}: load {:5.1} %, {} of {tracks} tracks rest, {:.2} GB kept", start.elapsed().as_secs_f32(), s.load * 100.0, s.resting.len(), studio.kept.size() as f64 / 1e9) };
    let mut next = 1.0;
    while live.status().resting.len() < tracks && start.elapsed() < Duration::from_secs(45) {
        std::thread::sleep(Duration::from_millis(100));
        if start.elapsed().as_secs_f32() > next { say("playing"); next += 6.0 }
    }
    std::thread::sleep(Duration::from_secs(3));
    say("all at rest");
    // One note of one track changes while everything plays.
    let t = Instant::now();
    let q = song.project().clips.iter().find(|c| c.track == ids[5]).and_then(|c| c.pattern()).expect("it has one");
    song.lock().edit(Author::User, "Change", |p| { Arc::make_mut(p.patterns.iter_mut().find(|x| x.id == q).expect("it is there")).notes[20].pitch += 1; Ok(()) })?;
    while live.status().resting.len() == tracks && t.elapsed() < Duration::from_secs(5) { std::thread::sleep(Duration::from_millis(5)) }
    println!("a changed track plays itself after {:.2} s", t.elapsed().as_secs_f32());
    say("one awake");
    while live.status().resting.len() < tracks && t.elapsed() < Duration::from_secs(12) { std::thread::sleep(Duration::from_millis(20)) }
    println!("and rests again after {:.1} s; {:.1} s of it were played again", t.elapsed().as_secs_f32(), studio.kept.played.lock().map_or(0.0, |p| p.0));
    live.stop();
    drop((live, song, studio));
    std::thread::sleep(Duration::from_millis(500));
    std::fs::remove_dir_all(home)?;
    Ok(())
}
