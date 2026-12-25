//! Sections: what they are for, other orders, and files of their own.

mod common;
use common::*;
use kanade_studio::serve;
use serde_json::{Value, json};

/// How much of a pitch there is for a tenth of a second.
fn of(x: &[f32], hz: f64, at: f64) -> f64 {
    let (mut a, mut b) = (0.0, 0.0);
    for i in 0..4800 {
        let t = i as f64 / 48000.0;
        let v = x[(at * 48000.0) as usize + i] as f64;
        a += v * (t * hz * std::f64::consts::TAU).sin();
        b += v * (t * hz * std::f64::consts::TAU).cos();
    }
    (a * a + b * b).sqrt() / 2400.0
}

#[test]
fn sections_play_in_any_order() {
    let (channel, dir, studio) = setup("sections");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Sections");
    let s = song(&mut a, json!({"name": "Form", "bpm": 120}));
    a.ok("track_add", json!({"song": s, "name": "Tone", "kind": "synth", "gain_db": -6, "settings": {"wave": "sine", "blend": 0, "voices": 1, "cutoff_hz": 18000, "filter_octaves": 0, "amp": {"attack": 0.0, "decay": 0.01, "sustain": 1.0, "release": 0.01}}}));
    // Four sections of one bar, each with a note of its own. The song slows down for the last.
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "All", "track": "Tone", "melody": "A3:4 A4 A5 A6"}]}));
    a.ok("song_change", json!({"song": s, "tempo": [{"beat": 0, "bpm": 120}, {"beat": 12, "bpm": 60}], "exits": [8, 4],
        "markers": [{"beat": 0, "name": "Intro", "purpose": "once"}, {"beat": 4, "name": "A", "purpose": "repeat"}, {"beat": 8, "name": "B"}, {"beat": 12, "name": "Ending", "purpose": "ending"}]}));
    assert!(a.no("section_order", json!({"song": s, "order": "Long", "sections": ["Intro", "C"]})).contains("There are: Intro, A, B, Ending"));
    let t = a.ok("section_order", json!({"song": s, "order": "Long", "sections": ["Intro", "A", "a", "B", "A", "Ending"]}));
    assert!(t.contains("Intro, A, A, B, A, Ending. 6 bars, about 14 s"), "{t}");
    let t = a.ok("song_read", json!({"song": s}));
    assert!(t.contains("A at beat 4 for 1 bars (repeats)") && t.contains("Long: Intro, A, A, B, A, Ending") && t.contains("May be left at beats 4, 8"), "{t}");

    let file = dir.join("long.wav");
    a.ok("export", json!({"song": s, "path": file, "order": "Long", "bits": 32, "echo": "own_file", "description": true}));
    let x = read(&file);
    assert_eq!(x[0].len(), 14 * 48000);
    for (at, hz) in [(1.0, 220.0), (3.0, 440.0), (5.0, 440.0), (7.0, 880.0), (9.0, 440.0), (12.0, 1760.0)] {
        let l = [220.0, 440.0, 880.0, 1760.0].map(|f| of(&x[0], f, at));
        let most = l.iter().cloned().fold(0.0, f64::max);
        assert!(of(&x[0], hz, at) == most && most > 0.05, "{at}: {l:?}");
    }
    let d: Value = serde_json::from_slice(&std::fs::read(dir.join("long.json")).unwrap()).unwrap();
    let names: Vec<&str> = d["sections"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Intro", "A", "A", "B", "A", "Ending"]);
    assert_eq!((d["sections"][1]["role"].as_str(), d["exits"].as_array().unwrap().len(), d["exits"][1]["beat"].as_f64()), (Some("repeat"), 4, Some(8.0)));

    // Every section on its own, as loud as each other.
    a.ok("export", json!({"song": s, "path": dir.join("parts.wav"), "sections": true, "bits": 32, "echo": "own_file", "loudness": -20, "description": true}));
    let d: Value = serde_json::from_slice(&std::fs::read(dir.join("parts.json")).unwrap()).unwrap();
    assert_eq!((d["parts"].as_array().unwrap().len(), d["parts"][3]["role"].as_str(), d["orders"][0]["name"].as_str()), (4, Some("ending"), Some("Long")));
    let (one, last) = (read(&dir.join("parts - A.wav")), read(&dir.join("parts - Ending.wav")));
    assert_eq!((one[0].len(), last[0].len()), (2 * 48000, 4 * 48000));
    let (x, y) = (of(&one[0], 440.0, 1.0), of(&last[0], 1760.0, 1.0));
    assert!((x / y - 1.0).abs() < 0.05, "{x} {y}");

    // Heard: the play line jumps through the song.
    a.ok("playback", json!({"song": s, "action": "play", "order": "Long"}));
    std::thread::sleep(std::time::Duration::from_millis(400));
    let l = studio.live(s as _).unwrap();
    let st = l.status();
    assert!(st.playing && st.order.is_some_and(|o| o.1 > 0.2 && o.1 < 4.0), "{:?} {}", st.order, st.beat);
    a.ok("playback", json!({"song": s, "action": "stop"}));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(l.status().order.is_none());

    // A new name is used everywhere, and what is gone is noticed.
    studio.edit(s as _, &kanade_core::Author::User, "Rename", |p| { p.rename_marker(4.0, "Verse"); Ok(()) }).unwrap();
    assert!(a.ok("song_read", json!({"song": s})).contains("Long: Intro, Verse, Verse, B, Verse, Ending"));
    a.ok("song_change", json!({"song": s, "markers": [{"beat": 0, "name": "Intro"}]}));
    assert!(a.ok("check", json!({"song": s})).contains("section Verse, which is gone"));
    assert!(a.no("playback", json!({"song": s, "action": "play", "order": "Long"})).contains("no section"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}
