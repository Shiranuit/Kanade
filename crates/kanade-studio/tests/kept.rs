//! Work in the background, and tracks whose sound is kept.

mod common;

use std::time::{Duration, Instant};

use common::*;
use kanade_studio::serve;
use serde_json::json;

fn read(path: &std::path::Path) -> [Vec<f32>; 2] {
    let s = kanade_engine::Sample::read(path).unwrap();
    [s.left.to_vec(), s.right.to_vec()]
}
fn apart(a: &[Vec<f32>; 2], b: &[Vec<f32>; 2]) -> f32 {
    assert!(a[0].len().abs_diff(b[0].len()) < 2000, "{} and {}", a[0].len(), b[0].len());
    (0..2).flat_map(|s| a[s].iter().zip(&b[s]).map(|(x, y)| (x - y).abs())).fold(0.0, f32::max)
}

#[test]
fn a_frozen_track_sounds_the_same_and_follows_changes() {
    let (channel, dir, studio) = setup("frozen");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Frost");
    let s = song(&mut a, json!({"name": "Ice", "bpm": 93}));
    for n in ["Lead", "Low"] { a.ok("track_add", json!({"song": s, "name": n, "kind": "synth", "settings": {"amp": {"release": 0.8}}, "gain_db": -6})); }
    a.ok("track_add", json!({"song": s, "name": "Hall", "kind": "shared"}));
    a.ok("effect_add", json!({"song": s, "track": "Hall", "effect": "reverb", "settings": {"size": 1.0}}));
    a.ok("effect_add", json!({"song": s, "track": "Lead", "effect": "delay"}));
    a.ok("track_change", json!({"song": s, "track": "Lead", "pan": 0.3, "sends": [{"to": "Hall", "gain_db": -6}]}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "L", "track": "Lead", "melody": "r:.5 D5:1.5 E5:2 | A5 G5:1 D5 | F5:4"}, {"pattern": "B", "track": "Low", "melody": "D3:4 | C3:4 | D3:4"}]}));
    let write = |a: &mut Agent, name: &str, more: serde_json::Value| {
        let path = dir.join(name);
        let mut x = json!({"song": s, "path": path, "bits": 32, "overwrite": true});
        for (k, v) in more.as_object().unwrap() { x[k] = v.clone() }
        a.ok("export", x);
        read(&path)
    };
    let plain = write(&mut a, "plain.wav", json!({}));
    let part = write(&mut a, "part.wav", json!({"from": 2, "to": 6, "echo": "over_start"}));
    assert_eq!(studio.kept.size(), 0, "nothing is kept without need");

    a.ok("track_change", json!({"song": s, "track": "Lead", "freeze": true}));
    assert!(a.no("track_change", json!({"song": s, "track": "Hall", "freeze": true})).contains("Shared"));
    assert!(a.ok("song_read", json!({"song": s})).contains("FROZEN"));
    let cold = write(&mut a, "cold.wav", json!({}));
    let size = studio.kept.size();
    assert!(size > 100_000 && apart(&plain, &cold) < 2e-5, "{size}, {}", apart(&plain, &cold));
    let again = write(&mut a, "again.wav", json!({}));
    assert_eq!((apart(&cold, &again), studio.kept.size()), (0.0, size), "the same to the sample, from the same file");
    // A part rings on over its own start, without what follows it.
    let far = apart(&part, &write(&mut a, "part 2.wav", json!({"from": 2, "to": 6, "echo": "over_start"})));
    assert!(far < 2e-5, "{far}");
    // Level and place still work on a frozen track; notes make a new sound.
    let size = studio.kept.size();
    a.ok("track_change", json!({"song": s, "track": "Lead", "gain_db": -20}));
    let soft = write(&mut a, "soft.wav", json!({}));
    assert!((0..200_000).any(|i| (cold[0][i] - soft[0][i]).abs() > 0.01));
    assert_eq!(studio.kept.size(), size);
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "L", "melody": "A4:8"}]}));
    write(&mut a, "new.wav", json!({}));
    assert!(studio.kept.size() > size);

    // Live, it rests as soon as its sound is ready, and wakes up when it is played by hand.
    let live = studio.live(s as _).unwrap();
    live.ready();
    let lead = studio.song(s as _).unwrap().project().tracks.iter().find(|t| t.name == "Lead").unwrap().id;
    let until = |what: &str, f: &dyn Fn() -> bool| { let t = Instant::now(); while !f() { assert!(t.elapsed() < Duration::from_secs(20), "{what}"); std::thread::sleep(Duration::from_millis(30)) } };
    until("it rests", &|| live.status().resting == [lead]);
    live.key(lead, 60, Some(0.5));
    until("it wakes up", &|| live.status().resting.is_empty());
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn long_work_goes_on_in_the_background() {
    let (channel, dir, studio) = setup("jobs");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Busy");
    let s = song(&mut a, json!({"name": "Long", "bpm": 60}));
    a.ok("track_add", json!({"song": s, "name": "Lead", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "L", "track": "Lead", "melody": "[D5 F5 A5 C6 E6]:300"}]}));
    let file = dir.join("long.wav");
    let begin = |a: &mut Agent| { let t = a.ok("export", json!({"song": s, "path": file, "background": true})); t.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() };
    // Stopped: nothing is written.
    let job = begin(&mut a);
    a.ok("songs_list", json!({}));
    assert!(a.ok("jobs", json!({"job": job, "stop": true})).contains("Stopped"));
    assert!(!file.exists());
    // Left alone: the result waits to be read.
    let job = begin(&mut a);
    let t = Instant::now();
    while !a.ok("jobs", json!({"job": job, "wait": 45})).contains("Wrote") { assert!(t.elapsed() < Duration::from_secs(100)) }
    let list = a.ok("jobs", json!({}));
    assert!(file.exists() && list.contains(&format!("Job {job}: export of \"Long\" for Busy")) && list.contains("done"), "{list}");
    assert!(a.no("jobs", json!({"job": 999})).contains("no job"));
    assert!(a.ok("settings", json!({"memory_gb": 3, "kept_gb": 2})).contains("at most 3 of"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Tracks rest by themselves when nobody changes them, play themselves while somebody does, and rest again.
#[test]
fn unchanged_tracks_rest_by_themselves() {
    let (channel, dir, studio) = setup("cache");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Rest");
    let place = dir.join("quick disk");
    std::fs::create_dir_all(&place).unwrap();
    assert!(a.ok("settings", json!({})).contains("for large songs"));
    assert!(a.ok("settings", json!({"cache": "always", "cache_folder": place, "kept_gb": 3})).contains("always"));
    assert!(a.no("settings", json!({"cache_folder": dir.join("nowhere")})).contains("not a folder"));
    let s = song(&mut a, json!({"name": "Rest", "bpm": 120}));
    for n in ["One", "Two", "Three"] {
        a.ok("track_add", json!({"song": s, "name": n, "kind": "synth"}));
        a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": n, "track": n, "melody": "D4:1 F4 A4 D5 | C5 A4 F4 D4 | D4:4"}]}));
    }
    let live = studio.live(s as _).unwrap();
    live.ready();
    let id = |n: &str| studio.song(s as _).unwrap().project().tracks.iter().find(|t| t.name == n).unwrap().id;
    let (one, two, three) = (id("One"), id("Two"), id("Three"));
    let until = |what: &str, f: &dyn Fn() -> bool| { let t = Instant::now(); while !f() { assert!(t.elapsed() < Duration::from_secs(20), "{what}: {:?}", live.status()); std::thread::sleep(Duration::from_millis(20)) } };
    let rests = |list: &[kanade_core::Id]| { let mut r = live.status().resting; r.sort(); let mut l = list.to_vec(); l.sort(); r == l };
    until("all rest", &|| rests(&[one, two, three]));
    assert!(studio.kept.size() > 0 && studio.kept.folder().starts_with(&place));
    // Changed while the song plays: heard at once, and kept again a little later.
    live.play(Some(0.0));
    until("it plays", &|| live.status().playing);
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Two", "melody": "D4:1 F4 A4 E5 | C5 A4 F4 D4 | D4:4"}]}));
    until("it wakes", &|| rests(&[one, three]));
    until("it rests again", &|| rests(&[one, two, three]));
    assert!(studio.kept.played.lock().unwrap().0 > 0.0, "only a part was played again");
    // Level and place are no reason to wake up. Being looked at is.
    a.ok("track_change", json!({"song": s, "track": "Two", "gain_db": -9, "pan": 0.4}));
    live.look(one);
    until("one is looked at", &|| rests(&[two, three]));
    // A loop gets a sound of its own.
    let files = || std::fs::read_dir(studio.kept.folder()).unwrap().count();
    let before = files();
    a.ok("song_change", json!({"song": s, "loop_beats": [4, 8]}));
    until("the loop is kept", &|| files() >= before + 2);
    live.stop();
    // Undone, everything is as it was, and already there.
    a.ok("settings", json!({"cache": "never"}));
    until("none rests", &|| rests(&[]));
    a.ok("settings", json!({"clear_cache": true}));
    assert_eq!(studio.kept.size(), 0);
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}
