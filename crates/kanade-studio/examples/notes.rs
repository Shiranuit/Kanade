//! Writes single notes of ready-made sounds as raw numbers, to be measured beside recordings.
//!
//! `cargo run -p kanade-studio --example notes -- folder "Solo cello:48:2.5" "Harp:60:0.4@30" ...`: name, key, seconds held,
//! and how strongly it is played, 1 to 127 (95 unless given).
//! A name such as `font 106` is that sound of the SoundFont in `KANADE_FONT`.
//! With `KANADE_LIBRARY` it reads the patches from that folder instead of those built in.

use kanade_core::Patch;
use kanade_engine::patch::PatchUnit;
use kanade_engine::scope::Scope;
use kanade_engine::unit::{Context, Event, Unit};

const RATE: f32 = 48000.0;

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().expect("a folder"));
    let list: Vec<Patch> = match std::env::var_os("KANADE_LIBRARY") {
        Some(d) => std::fs::read_dir(d).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "json"))
            .flat_map(|f| serde_json::from_slice::<Vec<Patch>>(&std::fs::read(f.path()).unwrap()).unwrap()).collect(),
        None => { let home = std::env::temp_dir().join("kanade-notes"); kanade_studio::Studio::new(&home).ready().iter().map(|r| r.patch.clone()).collect() }
    };
    kanade_engine::fast_floats();
    let font = std::env::var_os("KANADE_FONT").map(|f| std::sync::Arc::new(kanade_engine::instruments::load_font(std::fs::File::open(f).unwrap()).unwrap()));
    for a in args {
        let (a, strength) = a.split_once('@').map_or((a.as_str(), 95.0), |(a, s)| (a, s.parse::<f32>().unwrap()));
        let mut p = a.rsplitn(3, ':');
        let (held, key, name) = (p.next().unwrap().parse::<f32>().unwrap(), p.next().unwrap().parse::<u8>().unwrap(), p.next().unwrap());
        let mut u: Box<dyn Unit> = if let Some(n) = name.strip_prefix("font ") {
            Box::new(kanade_engine::instruments::FontUnit::new(font.as_ref().expect("KANADE_FONT"), 0, n.parse().unwrap(), RATE as u32).unwrap())
        } else {
            let patch = list.iter().find(|x| x.name == name).unwrap_or_else(|| panic!("no {name}"));
            Box::new(PatchUnit::new(patch, RATE, false, Scope::none(), |_| kanade_core::fail("no files")).unwrap())
        };
        u.event(0, Event::On { pitch: key, velocity: strength / 127.0, id: 1, bends: false });
        let (mut out, mut off) = (vec![], false);
        while (out.len() as f32) < (held + 1.5) * RATE {
            if !off && out.len() as f32 >= held * RATE { u.event(0, Event::Off { pitch: key, id: 1 }); off = true }
            let (mut l, mut r) = ([0f32; 256], [0f32; 256]);
            u.process(&mut l, &mut r, &Context { rate: RATE, playing: true, bpm: 100.0, beat: 0.0, sample: out.len() as i64, beats_per_bar: 4 });
            out.extend(l.iter().zip(r).map(|(a, b)| (a + b) * 0.5));
        }
        let bytes: Vec<u8> = out.iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(folder.join(format!("{name}_{key}_{strength}.f32")), bytes).unwrap();
    }
}
