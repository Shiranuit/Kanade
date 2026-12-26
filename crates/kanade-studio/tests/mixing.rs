//! Levels, near and far, and how a song moves from section to section, through the tools.

mod common;
use common::*;
use kanade_core::{MASTER, Target};
use kanade_studio::serve;
use serde_json::json;

#[test]
fn a_swell_is_written_read_and_goes_along() {
    let (channel, dir, studio) = setup("swell");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let s = song(&mut a, json!({"name": "Swell"}));
    a.ok("track_add", json!({"song": s, "name": "Pad", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Long", "track": "Pad", "melody": "C4:8", "loudness": [[8, 0], [0, -12]]}]}));
    let points = "loudness: [[0, -12], [8, 0]]";
    let t = a.ok("pattern_read", json!({"song": s, "pattern": "Long"}));
    assert!(t.contains(points), "{t}");
    assert!(a.ok("song_read", json!({"song": s})).contains("loudness [[0, -12], [8, 0]]"));
    // New notes leave it, a copy has it, and slower notes swell slower.
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Long", "melody": "D4:8"}]}));
    assert!(a.ok("pattern_read", json!({"song": s, "pattern": "Long"})).contains(points));
    a.ok("pattern_shape", json!({"song": s, "pattern": "Long", "copy_as": "Slow", "stretch": 2}));
    assert!(a.ok("pattern_read", json!({"song": s, "pattern": "Slow"})).contains("loudness: [[0, -12], [16, 0]]"));
    a.ok("pattern_shape", json!({"song": s, "pattern": "Long", "loudness": []}));
    assert!(!a.ok("pattern_read", json!({"song": s, "pattern": "Long"})).contains("loudness"));
    assert!(a.no("pattern_shape", json!({"song": s, "pattern": "Long", "loudness": [[-1, 0]]})).contains("beats from 0 on"));
    // The fader takes a moving level along.
    a.ok("automation_set", json!({"song": s, "what": "track_gain", "of": "Pad", "points": [[0, -10], [4, 0]]}));
    a.ok("track_change", json!({"song": s, "track": "Pad", "gain_db": -6}));
    let t = a.ok("song_read", json!({"song": s}));
    assert!(t.contains("0:-16 4:-6"), "{t}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tracks_go_where_they_are_wanted_in_one_step() {
    let (channel, dir, studio) = setup("balance");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let s = song(&mut a, json!({"name": "Balance", "bpm": 120}));
    for (name, gain) in [("Lead", -12.0), ("Pad", 0.0), ("Bass", 3.0), ("Unused", 0.0)] { a.ok("track_add", json!({"song": s, "name": name, "kind": "synth", "gain_db": gain})); }
    // The pad plays only half of the time, which must not make it seem softer.
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "L", "track": "Lead", "melody": "A4:8 A4"}, {"pattern": "P", "track": "Pad", "melody": "A4:8", "length": 16}, {"pattern": "B", "track": "Bass", "melody": "A4:16"}]}));
    a.ok("automation_set", json!({"song": s, "what": "track_gain", "of": "Pad", "points": [[0, 0], [8, 0]]}));
    let t = a.ok("balance", json!({"song": s}));
    assert!(t.contains("Compared with Bass") && t.contains("Unused: silent"), "{t}");
    let t = a.ok("balance", json!({"song": s, "tracks": [{"track": "Lead", "level": 0, "far": 0}, {"track": "Pad", "level": -9, "far": 0.5}, {"track": "Bass", "level": -6}, {"track": "Unused", "level": -3}]}));
    assert!(t.contains("Measured by Lead") && t.contains("Unused plays nothing here"), "{t}");
    let id = kanade_core::SongId::from(s as u32);
    let p = studio.song(id).unwrap().project();
    let by = |n: &str| p.tracks.iter().find(|t| t.name == n).unwrap();
    assert_eq!(by("Lead").gain_db, -12.0, "the one the others are measured by stays");
    // A hall was made, for the pad only, and the moving level went along.
    let hall = by("Hall").id;
    assert_eq!(by("Pad").sends.iter().map(|x| (x.to, x.gain_db)).collect::<Vec<_>>(), [(hall, -15.0)]);
    assert!(by("Lead").sends.is_empty() && by("Hall").output == Some(MASTER));
    let curve = p.automation.iter().find(|x| x.target == Target::TrackGain { track: by("Pad").id }).unwrap();
    assert!((curve.points[0].1 - by("Pad").gain_db).abs() < 0.01, "{curve:?}");
    // Measured again, everything is where it was wanted.
    let l = studio.places(id, None).unwrap();
    let loud = |n: &str| l.iter().find(|x| x.name == n).unwrap().loudness.unwrap();
    for (n, want) in [("Pad", -9.0), ("Bass", -6.0)] { assert!((loud(n) - loud("Lead") - want).abs() < 0.3, "{n}: {} instead of {want}", loud(n) - loud("Lead")) }
    assert!((l.iter().find(|x| x.name == "Pad").unwrap().far - 0.5).abs() < 0.01);
    // One step to undo, and a hall is used again.
    let t = a.ok("balance", json!({"song": s, "tracks": [{"track": "Lead", "far": 0.2}]}));
    assert!(t.contains("Lead: far 0.20"), "{t}");
    assert_eq!(studio.song(id).unwrap().project().tracks.iter().filter(|t| t.is_bus() && t.id != MASTER).count(), 1);
    // Section by section, in one table: the pad is only there at first.
    assert!(a.no("balance", json!({"song": s, "sections": true})).contains("no sections yet"));
    a.ok("song_change", json!({"song": s, "markers": [{"beat": 0, "name": "Begin"}, {"beat": 9, "name": "Later on"}]}));
    let t = a.ok("balance", json!({"song": s, "sections": true, "against": "Lead"}));
    let row = |n: &str| t.lines().find(|l| l.starts_with(n)).unwrap().split_whitespace().skip(1).map(str::to_owned).collect::<Vec<_>>();
    assert!(row("Lead") == ["leads", "leads"] && row("Bass") == ["-6", "-6"] && row("Pad")[0] == "-9" && !t.contains("Unused"), "{t}");
    assert!(a.no("balance", json!({"song": s, "sections": true, "from": 2})).contains("whole song"));
    assert!(a.no("balance", json!({"song": s, "against": "Unused", "tracks": [{"track": "Lead", "level": 0}]})).contains("Unused is silent"));
    assert!(a.no("balance", json!({"song": s, "tracks": [{"track": "Hall", "far": 0.2}]})).contains("shared track"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn it_finds_what_hides_what() {
    let (channel, dir, studio) = setup("covered");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let s = song(&mut a, json!({"name": "Crowded", "bpm": 120}));
    for t in ["Tune", "Wall", "Bass"] { a.ok("track_add", json!({"song": s, "name": t, "kind": "synth"})); }
    // The wall plays the same notes much louder, but only in the second half. The bass is far below.
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Tune", "track": "Tune", "at": [0], "melody": "A4:8 A4 A4 A4"}, {"pattern": "Wall", "track": "Wall", "at": [16], "melody": "A4:8 A4"}, {"pattern": "Bass", "track": "Bass", "at": [0], "melody": "A1:8 A1 A1 A1"}]}));
    a.ok("track_change", json!({"song": s, "track": "Tune", "gain_db": -24}));
    a.ok("track_change", json!({"song": s, "track": "Bass", "gain_db": -12}));
    let id = kanade_core::SongId::from(s as u32);
    let l = studio.covered(id, None).unwrap();
    assert!(l[0].name == "Tune" && l[0].by[0].1 == "Wall" && l[0].worst.0 >= 16.0 && l[0].worst.2 > 0.6, "{l:#?}");
    let first = studio.covered(id, Some((0.0, 16.0))).unwrap();
    assert!(first.iter().find(|c| c.name == "Tune").unwrap().hidden < l[0].worst.2 / 2.0, "{first:#?}");
    let t = a.ok("covered", json!({"song": s}));
    assert!(t.contains("Tune: ") && t.contains("by Wall") && t.contains("Worst from beat"), "{t}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sections_are_told_apart() {
    let (channel, dir, studio) = setup("sections-heard");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let s = song(&mut a, json!({"name": "Scenes", "bpm": 120}));
    a.ok("track_add", json!({"song": s, "name": "Lead", "kind": "synth"}));
    assert!(a.no("sections_listen", json!({"song": s})).contains("no sections"));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Soft", "track": "Lead", "at": [0, 16], "melody": "A4:16", "loudness": [[0, -12]]}, {"pattern": "Loud", "track": "Lead", "at": [32], "melody": "A4:16"}]}));
    a.ok("song_change", json!({"song": s, "markers": [{"beat": 0, "name": "One"}, {"beat": 16, "name": "Two"}, {"beat": 32, "name": "Three"}]}));
    let t = a.ok("sections_listen", json!({"song": s}));
    assert!(t.contains("One and Two sound much the same") && !t.contains("Two and Three sound"), "{t}");
    assert!(t.contains("Three is the loudest, 1") && t.contains("Three, 32 to 48: "), "{t}");
    let l = studio.scenery(kanade_core::SongId::from(s as u32)).unwrap();
    let loud: Vec<f64> = l.iter().map(|x| x.sound.as_ref().unwrap().loudness).collect();
    assert!((loud[2] - loud[1] - 12.0).abs() < 0.7, "{loud:?}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_sound_strikes_on_the_beat_and_a_track_begins_in_its_place() {
    let (channel, dir, studio) = setup("strike");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let s = song(&mut a, json!({"name": "Strike", "bpm": 120}));
    // Rises for a second and a half, strikes, and fades for another second.
    let x: Vec<f32> = (0..120_000).map(|i| { let t = i as f32 / 48000.0; (t * 2000.0).sin() * if t < 1.5 { 0.2 * t } else { 0.9 * (-(t - 1.5) * 5.0).exp() } }).collect();
    let f = dir.join("rise.wav");
    kanade_export::write(&f, &[x.clone(), x], 48000, kanade_export::Format::Wav { bits: 24 }, false).unwrap();
    let start = |a: &mut Agent, more: serde_json::Value| {
        let mut c = json!({"track": "Hits", "audio": f});
        c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        a.ok("clips_place", json!({"song": s, "clips": [c]}));
        studio.song(kanade_core::SongId::from(s as u32)).unwrap().project().clips.last().unwrap().start
    };
    // Two beats a second: three beats before beat 8. An octave up it takes half as long, and backwards it comes after one second.
    for (more, want) in [(json!({"loudest_at": 8}), 5.0), (json!({"loudest_at": 8, "semitones": 12}), 6.5), (json!({"loudest_at": 8, "reverse": true}), 6.0), (json!({"loudest_at": 1, "offset": 2}), 0.0)] {
        let got = start(&mut a, more.clone());
        assert!((got - want).abs() < 0.04, "{more}: {got} instead of {want}");
    }
    let place = |c: serde_json::Value| json!({"song": s, "clips": [c]});
    assert!(a.no("clips_place", place(json!({"track": "Hits", "audio": f, "loudest_at": 1}))).contains("before the song begins"));
    assert!(a.no("clips_place", place(json!({"track": "Hits", "audio": f, "loudest_at": 8, "offset": 4}))).contains("skipped"));
    assert!(a.no("clips_place", place(json!({"track": "Hits", "audio": f}))).contains("either `start` or"));
    // Echo and output are chosen while adding.
    a.ok("track_add", json!({"song": s, "name": "Strings", "kind": "shared"}));
    a.ok("track_add", json!({"song": s, "name": "Violin", "kind": "synth", "far": 0.4, "output": "Strings"}));
    a.ok("track_add", json!({"song": s, "name": "Viola", "kind": "synth", "sends": [{"to": "Hall", "gain_db": -9}]}));
    let p = studio.song(kanade_core::SongId::from(s as u32)).unwrap().project();
    let by = |n: &str| p.tracks.iter().find(|t| t.name == n).unwrap();
    assert_eq!((by("Violin").output, by("Violin").sends[0].to, by("Viola").sends[0].gain_db), (Some(by("Strings").id), by("Hall").id, -9.0));
    assert!(a.no("track_add", json!({"song": s, "name": "X", "kind": "synth", "output": "Violin"})).len() > 5);
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}
