//! `same song.kanade before.wav`: does a song still sound as it did when `before.wav` was written?
use kanade_core::{file, Result};
use kanade_engine::*;

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let p = file::load(a[1].as_ref(), &std::env::temp_dir().join("kanade-same"))?;
    let old = Sample::read(a[2].as_ref())?;
    let new = render(&p, Box::new(NoPlugins), &Request { rate: old.rate, ..Default::default() }, |_| true)?;
    for t in &p.tracks { println!("  {} {:?} dB -> {:?}, {} effects", t.name, t.gain_db, t.output, t.effects.len()) }
    let (mut worst, mut at) = (0f32, 0);
    for (x, y) in [(&old.left, &new.sound[0]), (&old.right, &new.sound[1])] {
        for (i, (x, y)) in x.iter().zip(y.iter()).enumerate() { if (x - y).abs() > worst { (worst, at) = ((x - y).abs(), i) } }
    }
    println!("{} and {} samples, largest difference {worst} at {:.2} s; problems {:?}", old.len(), new.sound[0].len(), at as f32 / old.rate as f32, new.problems);
    Ok(())
}
