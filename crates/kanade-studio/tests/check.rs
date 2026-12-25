//! Songs with a planted fault each: all are found, and a clean song has nothing that must be fixed.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use kanade_studio::serve;
use serde_json::json;

const RATE: u32 = 48000;

fn wav(path: PathBuf, seconds: f64, sound: impl Fn(f64) -> f32) -> PathBuf {
    let one: Vec<f32> = (0..(seconds * RATE as f64).round() as usize).map(|i| sound(i as f64 / RATE as f64)).collect();
    kanade_export::write(&path, &[one.clone(), one], RATE, kanade_export::Format::Wav { bits: 24 }, false).unwrap();
    path
}
fn sine(hz: f64, t: f64) -> f32 {
    (0.2 * (t * hz * std::f64::consts::TAU).sin()) as f32
}

/// Two bars of melody over a bass, with room to breathe.
fn clean(a: &mut Agent, name: &str) -> u64 {
    let s = song(a, json!({"name": name, "bpm": 120, "key": "D minor"}));
    for (n, wave, db, layer) in [("Lead", "triangle", 0, "Melody"), ("Bass", "saw", -2, "Low")] {
        a.ok("track_add", json!({"song": s, "name": n, "kind": "synth", "settings": {"wave": wave, "amp": {"release": 0.2}}, "gain_db": db, "layer": layer}));
    }
    a.ok("layer_change", json!({"song": s, "layer": "Low", "needed": true}));
    a.ok("pattern_write", json!({"song": s, "parts": [
        {"pattern": "L", "track": "Lead", "melody": "D5:1.5 E5:.5 F5:1.5 r:.5 | A5:1 G5:1 F5:1.5 r:.5 | D5:1 F5:1 E5:1.5 r:.5 | C5:1 E5:1 D5:1.5 r:.5"},
        {"pattern": "B", "track": "Bass", "melody": "D3:4 | D3:4 | A2:4 | D3:4"}]}));
    s
}

fn count(t: &str, what: &str) { assert!(t.contains(what), "\"{what}\" is missing in:\n{t}") }

#[test]
fn a_clean_song_has_nothing_to_fix() {
    let (channel, dir, studio) = setup("check-clean");
    serve::start(studio, channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Check");
    let s = clean(&mut a, "Clean");
    let t = a.ok("check", json!({"song": s, "looped": true}));
    assert!(t.starts_with("Nothing stands out"), "{t}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn planted_faults_are_found() {
    let (channel, dir, studio) = setup("check-faults");
    serve::start(studio, channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Check");

    // Too loud, and too loud only when two layers meet.
    let s = clean(&mut a, "Loud");
    a.ok("track_change", json!({"song": s, "track": "Lead", "gain_db": 24}));
    let t = a.ok("check", json!({"song": s}));
    count(&t, "MUST BE FIXED");
    count(&t, "too loud by");
    count(&t, "The layer Melody alone is too loud");

    // A track with something to play that cannot be heard.
    let s = clean(&mut a, "Silent");
    a.ok("clips_place", json!({"song": s, "clips": [{"track": "Rain", "audio": wav(dir.join("still.wav"), 4.0, |_| 0.0), "start": 0}]}));
    count(&a.ok("check", json!({"song": s})), "Rain has something to play but makes no sound");

    // Notes a half step apart, at a known place. And the wrong key.
    let s = clean(&mut a, "Rub");
    a.ok("track_add", json!({"song": s, "name": "Horn", "kind": "synth", "gain_db": -4}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "H", "track": "Horn", "melody": "r:4 | Ab5:1 r:3"}]}));
    count(&a.ok("check", json!({"song": s})), "rub against each other: bar 2 beat 1 (Ab5 against A5)");
    a.ok("song_change", json!({"song": s, "key": "F# major"}));
    count(&a.ok("check", json!({"song": s})), "lie outside F# major");

    // One hides another. One plays without a pause for sixteen bars.
    let s = clean(&mut a, "Hidden");
    a.ok("track_add", json!({"song": s, "name": "Wall", "kind": "synth", "settings": {"wave": "triangle"}, "gain_db": 0}));
    a.ok("track_add", json!({"song": s, "name": "Whisper", "kind": "synth", "settings": {"wave": "triangle"}, "gain_db": -28}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "W", "track": "Wall", "melody": "[D4 F4 A4]:64"}, {"pattern": "X", "track": "Whisper", "melody": "F4:4 D4:4 A4:4"}]}));
    let t = a.ok("check", json!({"song": s}));
    count(&t, "Whisper is hard to hear: Wall covers");
    count(&t, "Wall never rests in 16 bars");

    // Only one layer has a bass, and nobody said so.
    let s = clean(&mut a, "Low");
    a.ok("layer_change", json!({"song": s, "layer": "Low", "needed": false}));
    count(&a.ok("check", json!({"song": s})), "Only the layer Low has deep sounds");

    // A recording with a pulse of its own.
    let s = clean(&mut a, "Pulse");
    let pulse = |bpm: f64| move |t: f64| { let x = t % (60.0 / bpm); (0.5 * (x * 180.0 * std::f64::consts::TAU).sin() * (-x * 30.0).exp()) as f32 };
    a.ok("clips_place", json!({"song": s, "clips": [{"track": "Drums", "audio": wav(dir.join("fast.wav"), 16.0, pulse(97.0)), "start": 0}]}));
    count(&a.ok("check", json!({"song": s})), "Drums seems to go at 97 beats per minute, the song at 120");
    let s = clean(&mut a, "Steady");
    a.ok("clips_place", json!({"song": s, "clips": [{"track": "Drums", "audio": wav(dir.join("right.wav"), 16.0, pulse(120.0)), "start": 0}]}));
    let t = a.ok("check", json!({"song": s}));
    assert!(!t.contains("beats per minute"), "{t}");

    // Files: one that loops, one that clicks, one that jumps in level, one that is too long.
    let f = |n: &str| dir.join(n);
    let good = wav(f("good.wav"), 2.0, |t| sine(220.0, t));
    let click = wav(f("click.wav"), 2.0, |t| sine(220.125, t));
    let jump = wav(f("jump.wav"), 2.0, |t| sine(220.0, t) * (1.0 - 0.48 * t as f32));
    let long = wav(f("long.wav"), 2.01, |t| sine(200.0, t));
    let ask = |a: &mut Agent, files: &[&Path]| a.ok("check", json!({"files": files, "looped": true}));
    let t = ask(&mut a, &[&good]);
    assert!(t.starts_with("Nothing stands out"), "{t}");
    count(&ask(&mut a, &[&click]), "clicks where it starts again");
    count(&ask(&mut a, &[&jump]), "the level jumps by");
    count(&ask(&mut a, &[&good, &long]), "long.wav is 480 samples longer than good.wav");
    count(&a.no("check", json!({})), "Give `song`");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}
