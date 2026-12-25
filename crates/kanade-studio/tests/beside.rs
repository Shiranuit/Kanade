//! A song beside another piece, through the tools.

mod common;
use common::*;
use kanade_studio::serve;
use serde_json::json;

#[test]
fn a_song_is_measured_beside_a_file() {
    let (channel, dir, studio) = setup("beside");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Beside");
    let s = song(&mut a, json!({"name": "Low", "bpm": 120}));
    a.ok("track_add", json!({"song": s, "name": "Bass", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "A", "track": "Bass", "melody": "A2:8"}]}));
    // The song itself, exported: nothing differs.
    let own = dir.join("own.wav");
    a.ok("export", json!({"song": s, "path": own}));
    let t = a.ok("compare", json!({"song": s, "path": own}));
    assert!(t.contains("Loudness: ") && t.contains("bass: ") && !t.contains("<-"), "{t}");
    // Something high and soft, with two quiet seconds in front that can be left out.
    let x: Vec<f32> = (0..240000).map(|i| if i < 96000 { 0.0 } else { (i as f32 * 0.4).sin() * 0.02 }).collect();
    let file = dir.join("high.wav");
    kanade_export::write(&file, &[x.clone(), x], 48000, kanade_export::Format::Wav { bits: 24 }, false).unwrap();
    let t = a.ok("compare", json!({"song": s, "path": file, "path_from": 2, "from": 0, "to": 4}));
    assert!(t.contains("Song 2 s, other piece 3 s") && t.contains("louder than the other") && t.contains("less presence than the other"), "{t}");
    assert!(a.no("compare", json!({"song": s, "path": file, "path_from": 0, "path_to": 1.5})).contains("The other piece: It is silent"));
    assert!(a.no("compare", json!({"song": s, "path": file, "path_from": 9})).contains("5 s long"));
    assert!(a.no("compare", json!({"song": s, "path": dir.join("none.wav")})).contains("Could not read"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}
