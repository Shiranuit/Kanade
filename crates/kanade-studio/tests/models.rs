//! Models: what is refused, and, when one lies there already, that it hears a tune.

mod common;

use common::*;
use kanade_core::SongId;
use kanade_studio::serve;
use serde_json::json;

#[test]
fn only_the_user_lets_instruments_be_fetched() {
    let (channel, dir, studio) = setup("instruments");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let t = a.ok("instruments", json!({}));
    assert!(t.contains("vsco-2-ce (NOT HERE)") && t.contains("CC0") && t.contains("A download of 2.3 GB") && t.contains("Trumpet, muted"), "{t}");
    // Drums tell no key, whether recorded or calculated.
    let q = kanade_core::Instrument::Patch(studio.ready_named("Orchestral percussion", false).unwrap().patch);
    let taiko = kanade_core::Instrument::Patch(studio.ready_named("Great taiko", false).unwrap().patch);
    assert!(q.is_drums() && taiko.is_drums() && kanade_studio::sources::is_kit(&q) && !kanade_studio::sources::is_kit(&taiko));
    assert!(a.ok("instruments", json!({"look": "percussion"})).contains("C2 (36) bass drum, "));
    assert!(a.no("instruments", json!({"look": "nothing"})).contains("no instrument"));
    assert!(a.ok("sounds_find", json!({"search": "violin"})).contains("Solo violin (NOT HERE"));
    // A track can have it already, and says why nothing is heard.
    let s = song(&mut a, json!({"name": "Strings"}));
    assert!(a.ok("track_add", json!({"song": s, "name": "V", "kind": "ready", "ready": "Solo violin"})).contains("SILENT"));
    assert!(!a.ok("track_add", json!({"song": s, "name": "K", "kind": "ready", "ready": "Nylon guitar"})).contains("SILENT"));
    // An assistant can ask, and that is all.
    assert!(studio.wished.lock().unwrap().is_none());
    assert!(a.ok("instruments", json!({"fetch": "vsco-2-ce"})).contains("asks the user"));
    assert_eq!(studio.wished.lock().unwrap().take().as_deref(), Some("vsco-2-ce"));
    assert!(!studio.is_fetching() && !studio.instruments.exists());
    assert!(a.no("instruments", json!({"fetch": "other"})).contains("vcsl"));
    let no = dir.join("no.zip");
    std::fs::write(&no, b"nothing of the kind").unwrap();
    assert!(a.no("instruments", json!({"fetch": "vsco-2-ce", "file": no})).contains("cannot be read"));
    assert!(a.no("instruments", json!({"remove": "vsco-2-ce"})).contains("No instrument"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn models_are_looked_after() {
    let (channel, dir, studio) = setup("models");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let t = a.ok("models", json!({}));
    assert!(t.contains("basic-pitch (not installed, 0.2 MB, by Spotify, Apache-2.0)") && t.contains("one = false"), "{t}");
    assert!(a.no("models", json!({"run": "basic-pitch", "path": "x.wav"})).contains("x.wav"));
    assert!(a.no("models", json!({"install": "nothing"})).contains("There is no model"));
    let file = |name: &str, url: &str| json!([{"name": name, "url": url}]);
    // Nothing is fetched for any of these.
    assert!(a.no("models", json!({"install": "mine", "files": file("a.onnx", "https://example.org/a.onnx"), "about": "x"})).contains("licence"));
    assert!(a.no("models", json!({"install": "mine", "files": file("a.exe", "https://example.org/a.exe"), "about": "x", "licence": "MIT"})).contains("no file of a model"));
    assert!(a.no("models", json!({"install": "mine", "files": file("a.onnx", "file:///c:/a.onnx"), "about": "x", "licence": "MIT"})).contains("https://"));
    assert!(a.no("models", json!({"install": "../up", "files": file("a.onnx", "https://example.org/a.onnx"), "about": "x", "licence": "MIT"})).contains("small letters"));
    assert!(a.no("models", json!({"install": "basic-pitch", "files": file("a.onnx", "https://example.org/a.onnx"), "about": "x", "licence": "MIT"})).contains("knows a model called"));
    assert!(a.no("models", json!({"install": "mine", "files": file("a.onnx", "https://example.org/a.onnx"), "about": "x", "licence": "MIT", "script": "return ("})).contains("mine, line 1"));
    // The user can forbid it.
    studio.settings.change(|x| x.no_installs = true);
    assert!(a.no("models", json!({"install": "basic-pitch"})).contains("turned off"));
    assert!(std::fs::read_dir(dir.join("models")).map_or(0, |d| d.count()) == 0);
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Fetches 230 KB, so it runs only when asked for: `cargo test -p kanade-studio --test models -- --ignored`
#[test]
#[ignore]
fn basic_pitch_hears_a_tune() {
    let (channel, dir, studio) = setup("models-heard");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let t = a.ok("models", json!({"install": "basic-pitch"}));
    assert!(t.contains("Installed basic-pitch (0.2 MB, Apache-2.0)"), "{t}");
    let s = song(&mut a, json!({"name": "Heard", "bpm": 120}));
    for n in ["Tune", "Copy"] { a.ok("track_add", json!({"song": s, "name": n, "kind": "synth"})); }
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Tune", "track": "Tune", "at": [4], "melody": "D4:2 F4:1 G4:1 A4:2 r:1 C5:1 A4:4"}]}));
    let t = a.ok("models", json!({"song": s, "run": "basic-pitch", "from": 4, "to": 16, "tracks": ["Tune"], "into": "Copy", "grid": 0.5, "args": {"one": true}}));
    assert!(t.contains("notes as pattern") && t.contains("at beat 4"), "{t}");
    let p = studio.song(SongId::from(s as u32)).unwrap().project();
    let heard = p.patterns.iter().find(|x| x.name.starts_with("Heard by")).unwrap();
    let l: Vec<(f64, u8)> = heard.notes.iter().map(|n| (n.start, n.pitch)).collect();
    assert_eq!(l, [(0.0, 62), (2.0, 65), (3.0, 67), (4.0, 69), (7.0, 72), (8.0, 69)]);
    assert!(a.no("models", json!({"song": s, "run": "basic-pitch", "args": {"loud": 1}})).contains("knows no \"loud\""));
    assert!(a.ok("models", json!({"remove": "basic-pitch"})).contains("Removed"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Fetches 390 MB: `cargo test -p kanade-studio --test models -- --ignored`
#[test]
#[ignore]
fn beats_and_parts_are_found() {
    let (channel, dir, studio) = setup("models-large");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let at: Vec<u32> = (0..20).map(|i| i * 3).collect();
    // Twenty bars of three beats at 100, with a bass, for longer than one piece of either model.
    let s = song(&mut a, json!({"name": "Parts", "bpm": 100, "beats_per_bar": 3}));
    for (n, sound) in [("Drums", "Drum kit"), ("Bass", "Upright bass")] { a.ok("track_add", json!({"song": s, "name": n, "kind": "ready", "ready": sound})); }
    a.ok("pattern_write", json!({"song": s, "parts": [
        {"pattern": "Low", "track": "Bass", "at": at, "length": 3, "melody": "D2:2.5 r:.5"},
        {"pattern": "Beat", "track": "Drums", "at": at, "length": 3, "drums": {"C2": "X.....x.....", "D2": "....x...x...", "F#2": "x...x...x..."}}]}));
    a.ok("models", json!({"install": "beat-this"}));
    let t = a.ok("models", json!({"song": s, "run": "beat-this"}));
    assert!(t.contains("\"bpm\":100") || t.contains("\"bpm\":99.9") || t.contains("\"bpm\":100.1"), "{t}");
    assert!(t.contains("\"beats_in_a_bar\":3"), "{t}");
    a.ok("models", json!({"install": "demucs"}));
    let t = a.ok("models", json!({"song": s, "run": "demucs", "to": 24}));
    let files: Vec<&str> = t.lines().filter_map(|l| l.strip_prefix("Made ")).collect();
    assert_eq!(files.len(), 4, "{t}");
    let loud = |f: &str| { let x = kanade_engine::Sample::read(std::path::Path::new(f)).unwrap(); (x.left.iter().map(|v| v * v).sum::<f32>() / x.left.len() as f32).sqrt() };
    let l: Vec<f32> = files.iter().map(|f| loud(f)).collect();
    eprintln!("drums, bass, other, vocals: {l:?}");
    assert!(l[0] > 5.0 * l[3] && l[1] > 5.0 * l[3], "{l:?}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_tune_is_looked_at() {
    let (channel, dir, studio) = setup("tune");
    serve::start(studio, channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let s = song(&mut a, json!({"name": "Tunes"}));
    a.ok("track_add", json!({"song": s, "name": "Flute", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [
        {"pattern": "First", "track": "Flute", "melody": "D4:1 E4:1 F4:2 A4:1 G4:1 F4:2 E4:1 D4:3"},
        {"pattern": "Moved", "track": "Flute", "at": [12], "melody": "G4:2 A4:2 A#4:4 D5:2 C5:2 A#4:4 A4:2 G4:6"},
        {"pattern": "Other", "track": "Flute", "at": [40], "melody": "C6:.5 A5:.5 F5:.5 D5:2 C6:.5 G5:.5 E5:.5 C5:2 D5:.5"}]}));
    let t = a.ok("tune_look", json!({"song": s, "pattern": "First", "beside": [{"pattern": "Moved"}, {"pattern": "Other"}]}));
    assert!(t.contains("8 notes from D4 to A4") && t.contains("Beside Moved: steps between notes: nearly the same") && t.contains("Beside Other: steps between notes: no more alike"), "{t}");
    assert!(a.ok("tune_look", json!({"song": s, "track": "Flute", "from": 12, "to": 36})).starts_with("Flute: 8 notes from G4 to D5"));
    assert!(a.no("tune_look", json!({"song": s})).contains("either"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn soft_and_hard_playing_are_compared() {
    let (channel, dir, studio) = setup("react");
    serve::start(studio, channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let s = song(&mut a, json!({"name": "Answers"}));
    for (n, ready) in [("Guitar", "Nylon guitar"), ("Kit", "Drum kit")] { a.ok("track_add", json!({"song": s, "name": n, "kind": "ready", "ready": ready})); }
    let t = a.ok("sound_try", json!({"song": s, "track": "Guitar", "react": true, "notes": ["G3", "D4", "A4"]}));
    assert!(t.contains("G3: ") && t.contains("Playing harder makes it") && !t.contains("silent"), "{t}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}
