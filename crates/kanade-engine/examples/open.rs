//! How long a song takes until it can play, and what it loads: `open song.kanade [rate]`.
use std::time::Instant;
use kanade_engine::*;

fn main() {
    fast_floats();
    let song = std::env::args().nth(1).expect("a song");
    let rate = std::env::args().nth(2).and_then(|r| r.parse().ok()).unwrap_or(48000);
    let home = std::env::temp_dir().join("kanade-open");
    let t = Instant::now();
    let p = kanade_core::file::load(song.as_ref(), &home).unwrap();
    println!("read the song in {:.2} s: {} tracks", t.elapsed().as_secs_f32(), p.tracks.len());
    let mut b = Builder::new(rate, Box::new(NoPlugins), true);
    let t = Instant::now();
    let plan = b.plan(&p);
    println!("ready to play after {:.2} s", t.elapsed().as_secs_f32());
    let l = &b.library.loading;
    println!("{} recordings", l.done.load(std::sync::atomic::Ordering::Relaxed));
    for p in &b.problems { println!("{p}") }
    drop(plan);
    let t = Instant::now();
    b.plan(&p);
    println!("and once more after {:.2} s", t.elapsed().as_secs_f32());
}
