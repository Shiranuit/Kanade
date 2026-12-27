//! FL Studio as a source of recordings, with a small folder in its place.

mod common;

use common::*;
use kanade_studio::serve;
use serde_json::json;

#[test]
fn its_recordings_are_found_where_they_lie() {
    let place = std::env::temp_dir().join(format!("kanade-fl-{}", std::process::id()));
    let drums = place.join("Data/Patches/Packs/Drums");
    std::fs::create_dir_all(&drums).unwrap();
    // Many of its files are Ogg inside, whatever they are called.
    let tone: Vec<f32> = (0..22050).map(|i| (i as f32 * 0.06).sin() * 0.5).collect();
    let ogg = kanade_export::ogg(&[tone.clone(), tone], 44100, 0.6).unwrap();
    let format = [&0x674fu16.to_le_bytes()[..], &2u16.to_le_bytes(), &44100u32.to_le_bytes(), &176400u32.to_le_bytes(), &4u16.to_le_bytes(), &16u16.to_le_bytes()].concat();
    let part = |name: &[u8], d: &[u8]| [name, &(d.len() as u32).to_le_bytes(), d, &[0][..d.len() % 2]].concat();
    let inside = [b"WAVE".to_vec(), part(b"fmt ", &format), part(b"data", &ogg), part(b"LIST", b"more")].concat();
    std::fs::write(drums.join("Deep kick.wav"), part(b"RIFF", &inside)).unwrap();
    unsafe { std::env::set_var("KANADE_FL", &place) };

    let (channel, dir, studio) = setup("fl");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let packs = studio.fl_recordings().unwrap().to_owned();
    assert!(a.ok("sounds_find", json!({"search": "kick"})).contains("comes with FL Studio"));
    let t = a.ok("sounds_find", json!({"path": packs, "search": "kick"}));
    assert!(t.contains("Deep kick.wav"), "{t}");
    let s = song(&mut a, json!({"name": "Kick", "bpm": 100}));
    let kick = drums.join("Deep kick.wav");
    a.ok("track_add", json!({"song": s, "name": "Tape", "kind": "recordings"}));
    a.ok("clips_place", json!({"song": s, "clips": [{"track": "Tape", "audio": kick, "start": 0}]}));
    let t = a.ok("origins", json!({"song": s}));
    assert!(t.contains("FL Studio") && t.contains("Image-Line"), "{t}");
    // The user can do without.
    let t = a.ok("settings", json!({"fl_samples": false}));
    assert!(t.contains("its recordings left out") && studio.fl_recordings().is_none() && !studio.sound_folders().contains(&packs), "{t}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(place).unwrap();
}
