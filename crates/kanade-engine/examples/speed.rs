//! How much Kanade can play live, as a share of one core at 48 kHz: ever more tracks at once, or with
//! `speed song.kanade` a song from beginning to end. `boxes` tells it for each sound by itself.
use kanade_core::{*, extension};
use kanade_engine::patch::PatchUnit;
use kanade_engine::scope::Scope;
use kanade_engine::*;
use std::sync::Arc;
use std::time::Instant;

const RATE: u32 = 48000;

/// Shares of the time there is for each block: in the middle, for one in a hundred, and at worst.
fn say(name: &str, mut all: Vec<f64>) {
    let mean = all.iter().sum::<f64>() / all.len() as f64;
    all.sort_by(f64::total_cmp);
    println!("{name:<44} {mean:6.1} % on average, one block in a hundred above {:.1} %, at worst {:.1} %", all[all.len() * 99 / 100], all[all.len() - 1]);
}
fn time(blocks: usize, mut block: impl FnMut(usize)) -> Vec<f64> {
    (0..blocks).map(|b| { let t = Instant::now(); block(b); t.elapsed().as_secs_f64() * RATE as f64 / BLOCK as f64 * 100.0 }).collect()
}

fn main() -> Result<()> {
    fast_floats();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    kanade_engine::extension::prepare();
    for e in std::fs::read_dir(root.join("extensions/ready"))?.flatten() { extension::put(&std::fs::read(e.path())?, None)?; }
    if let Some(song) = std::env::args().nth(1) {
        let p = file::load(song.as_ref(), &std::env::temp_dir().join("kanade-speed"))?;
        let mut mixer = Mixer::new(RATE);
        let plan = Builder::new(RATE, Box::new(NoPlugins), false).plan(&p);
        mixer.swap(plan);
        mixer.play();
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        let blocks = (p.clock().seconds(p.end()) * RATE as f64) as usize / BLOCK;
        let all = time(blocks, |_| mixer.process(&mut l, &mut r));
        // Ten seconds each, to find the fullest.
        let ten = 10 * RATE as usize / BLOCK;
        let (at, most) = all.chunks(ten).map(|c| c.iter().sum::<f64>() / c.len() as f64).enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or_default();
        say(&format!("{} tracks, {} effects", p.tracks.len(), p.effects().count()), all);
        println!("The fullest ten seconds begin at {} s and need {most:.1} %", at * 10);
        return Ok(());
    }
    let mut sounds: Vec<Patch> = vec![];
    for f in ["keys", "plucks", "strings", "winds", "voices", "bells", "pads", "leads", "basses", "drums"] { sounds.extend(serde_json::from_str::<Vec<Patch>>(&std::fs::read_to_string(root.join(format!("library/{f}.json")))?).map_err(|e| Error(e.to_string()))?) }
    // In a mixed order, so that every group is a fair one.
    let many = sounds.len();
    let sounds: Vec<Patch> = (0..many).map(|i| sounds[i * 37 % many].clone()).collect();
    for tracks in [8, 16, 32, 48, 64, 96, 128] {
        let make = |k: &str| effects::build(&Arc::new(EffectKind::preset(k).expect("there is one")), RATE as f32).expect("built in");
        let mut all: Vec<_> = (0..tracks).map(|i| {
            let mut u = PatchUnit::new(&sounds[i % many], RATE as f32, false, Scope::none(), |_| fail("no recordings here")).expect("a good patch");
            for k in 0..4 { u.event(0, Event::On { pitch: 45 + (i as u8 * 5 + k * 7) % 36, velocity: 0.8, id: k as u32, bends: false }) }
            (u, make("eq"), make("compressor"))
        }).collect();
        let (mut hall, mut last) = (make("reverb"), make("limiter"));
        let c = Context { rate: RATE as f32, playing: true, bpm: 120.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
        let shares = time(190, |_| {
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            for (u, eq, comp) in &mut all {
                let (mut a, mut b) = ([0.0; BLOCK], [0.0; BLOCK]);
                u.process(&mut a, &mut b, &c);
                eq.process(&mut a, &mut b, &c);
                comp.process(&mut a, &mut b, &c);
                for i in 0..BLOCK { l[i] += a[i] * 0.1; r[i] += b[i] * 0.1 }
            }
            let (mut a, mut b) = (l, r);
            hall.process(&mut a, &mut b, &c);
            for i in 0..BLOCK { l[i] += a[i] * 0.2; r[i] += b[i] * 0.2 }
            last.process(&mut l, &mut r, &c);
            std::hint::black_box((&l, &r));
        });
        say(&format!("{tracks} tracks, {} notes, {} effects", tracks * 4, tracks * 2 + 2), shares);
    }
    Ok(())
}
