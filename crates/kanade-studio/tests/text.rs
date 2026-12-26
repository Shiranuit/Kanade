//! Songs as folders of text, and where their sounds come from, through the tools.

mod common;
use common::*;
use kanade_core::SongId;
use kanade_studio::serve;
use serde_json::json;
use std::path::{Path, PathBuf};

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
    l.sort();
    l
}

/// A second of a tone in a file.
fn tone(path: &Path) {
    let x: Vec<f32> = (0..48000).map(|i| (i as f32 * 0.05).sin() * 0.4).collect();
    kanade_export::write(path, &[x.clone(), x], 48000, kanade_export::Format::Wav { bits: 24 }, false).unwrap();
}

#[test]
fn a_song_can_be_text() {
    let (channel, dir, studio) = setup("text");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Text");
    let s = song(&mut a, json!({"name": "Written", "bpm": 92.5, "key": "D minor"}));
    tone(&dir.join("hit.wav"));
    a.ok("track_add", json!({"song": s, "name": "Lead: high", "kind": "synth", "gain_db": -3.3, "layer": "Tune"}));
    a.ok("track_add", json!({"song": s, "name": "Hits", "kind": "recordings"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "A/B", "track": "Lead: high", "melody": "D5:1.5@101 Eb5:.333 [F#5 A5]:2 r C-1:1"}]}));
    a.ok("clips_place", json!({"song": s, "clips": [{"track": "Hits", "audio": dir.join("hit.wav"), "start": 2.25}]}));
    a.ok("effect_add", json!({"song": s, "track": "Lead: high", "effect": "delay"}));
    a.ok("automation_set", json!({"song": s, "what": "track_pan", "of": "Lead: high", "points": [[0, -0.7], [8, 0.7]]}));
    a.ok("automation_set", json!({"song": s, "what": "layer_gain", "of": "Tune", "points": [[0, -6], [4, 0]]}));
    a.ok("version", json!({"song": s, "action": "keep", "name": "Before"}));
    a.ok("track_change", json!({"song": s, "track": "Hits", "mute": true}));
    let id = s as SongId;
    let place = dir.join("Written.kanade");
    a.ok("song_save", json!({"song": s, "path": place, "as_text": true}));
    let before = studio.song(id).unwrap().project();
    assert!(place.is_dir() && files(&place.join("tracks")).len() == 3);
    let notes = files(&place.join("patterns"));
    let text = std::fs::read_to_string(&notes[0]).unwrap();
    assert!(notes[0].file_name().unwrap().to_string_lossy().ends_with(" A_B.txt") && text.contains("\n0 1.5 D5 101\n") && text.contains("0.333 D#5"), "{text}");
    // Numbers are short, as people write them.
    let track = std::fs::read_to_string(&files(&place.join("tracks"))[1]).unwrap();
    assert!(track.contains("\"gain_db\": -3.3,") && track.contains("\"automation\": [\n"), "{track}");

    // Opened again, it is the same song, with its versions.
    a.ok("song_close", json!({"song": s}));
    let t = a.ok("song_open", json!({"path": place}));
    let s: u64 = t.split_whitespace().nth(1).unwrap().parse().unwrap();
    let id = s as SongId;
    let now = studio.song(id).unwrap().project();
    let sorted = |p: &kanade_core::Project| { let mut p = p.clone(); p.clips.sort_by_key(|c| c.id); p.automation.sort_by_key(|a| a.id); p.versions.clear(); p };
    assert_eq!(sorted(&now), sorted(&before));
    assert_eq!(sorted(&now.versions[0].song), sorted(&before.versions[0].song));

    // One change touches one file. A new name moves it, and what is gone goes.
    let all = |sub: &str| files(&place.join(sub)).into_iter().map(|f| (f.clone(), std::fs::read(f).unwrap())).collect::<Vec<_>>();
    let (tracks, patterns, head) = (all("tracks"), all("patterns"), std::fs::read(place.join("song.json")).unwrap());
    std::fs::write(place.join("notes.md"), "mine").unwrap();
    a.ok("track_change", json!({"song": s, "track": "Hits", "pan": 0.5}));
    a.ok("song_save", json!({"song": s}));
    let changed: Vec<bool> = tracks.iter().zip(all("tracks")).map(|(a, b)| *a != b).collect();
    assert_eq!(changed, [false, false, true]);
    assert!(patterns == all("patterns") && head == std::fs::read(place.join("song.json")).unwrap());
    a.ok("track_change", json!({"song": s, "track": "Hits", "rename": "Knocks"}));
    a.ok("song_save", json!({"song": s}));
    let names: Vec<String> = files(&place.join("tracks")).iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert!(names.len() == 3 && names[2].ends_with("Knocks.json") && place.join("notes.md").is_file(), "{names:?}");

    // Changed by hand, it says what is wrong and where; or takes the change.
    a.ok("song_close", json!({"song": s}));
    let good = std::fs::read_to_string(&notes[0]).unwrap();
    std::fs::write(&notes[0], good.replace("0 1.5 D5 101", "0 1.5 H5 101")).unwrap();
    let e = a.no("song_open", json!({"path": place}));
    assert!(e.contains("A_B.txt: line 3") && e.contains("H5"), "{e}");
    std::fs::write(&notes[0], good.replace("0 1.5 D5 101", "0 1.5 G5 101")).unwrap();
    let s: u64 = a.ok("song_open", json!({"path": place.join("song.json")})).split_whitespace().nth(1).unwrap().parse().unwrap();
    assert_eq!(studio.song(s as SongId).unwrap().project().patterns[0].notes[0].pitch, 79);

    // With its sounds inside: each under a name of its own, never over one that is in use, and it can move.
    std::fs::create_dir(dir.join("more")).unwrap();
    let louder: Vec<f32> = (0..48000).map(|i| (i as f32 * 0.02).sin() * 0.6).collect();
    kanade_export::write(&dir.join("more/hit.wav"), &[louder.clone(), louder], 48000, kanade_export::Format::Wav { bits: 24 }, false).unwrap();
    a.ok("clips_place", json!({"song": s, "clips": [{"track": "Knocks", "audio": dir.join("more/hit.wav"), "start": 6}]}));
    a.ok("song_save", json!({"song": s, "pack": true}));
    let sounds = || files(&place.join("samples")).iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert_eq!(sounds(), ["hit 2.wav", "hit.wav"]);
    let first = std::fs::read(place.join("samples/hit.wav")).unwrap();
    a.ok("song_save", json!({"song": s, "pack": true}));
    assert!(sounds().len() == 2 && std::fs::read(place.join("samples/hit.wav")).unwrap() == first);
    let moved = dir.join("Moved.kanade");
    a.ok("song_close", json!({"song": s}));
    std::fs::rename(&place, &moved).unwrap();
    let s: u64 = a.ok("song_open", json!({"path": moved})).split_whitespace().nth(1).unwrap().parse().unwrap();
    let p = studio.song(s as SongId).unwrap().project();
    assert!(p.clips.iter().filter_map(|c| if let kanade_core::Content::Audio { path, .. } = &c.content { Some(path) } else { None }).all(|f| f.starts_with(&moved) && f.is_file()));

    // As one file again, and never over something else.
    std::fs::create_dir(dir.join("full.kanade")).unwrap();
    std::fs::write(dir.join("full.kanade").join("x"), "").unwrap();
    assert!(a.no("song_save", json!({"song": s, "path": dir.join("full.kanade"), "as_text": true})).contains("exists already"));
    a.ok("song_save", json!({"song": s, "path": dir.join("one.kanade"), "as_text": false}));
    assert!(dir.join("one.kanade").is_file());
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sounds_have_makers() {
    let (channel, dir, studio) = setup("origins");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Origins");
    let sounds = dir.join("sounds");
    for d in ["Bells/soft/a/b/c/d/e", "Drums", "Shop"] { std::fs::create_dir_all(sounds.join(d)).unwrap() }
    for f in ["Bells/soft/a/b/c/d/e/bell.wav", "Drums/kick.wav", "Drums/snare.wav", "Shop/sweep.wav"] { tone(&sounds.join(f)) }
    std::fs::write(sounds.join("Bells/LICENSE.txt"), "Bells by Ann.\nCreative Commons Attribution-NonCommercial 4.0 International").unwrap();
    let s = song(&mut a, json!({"name": "Sourced", "bpm": 100}));
    a.ok("track_add", json!({"song": s, "name": "Lead", "kind": "synth"}));
    a.ok("track_add", json!({"song": s, "name": "Bell", "kind": "sampler", "path": sounds.join("Bells/soft/a/b/c/d/e/bell.wav")}));
    a.ok("track_add", json!({"song": s, "name": "Kit", "kind": "sampler", "files": [sounds.join("Drums/kick.wav"), sounds.join("Drums/snare.wav")]}));
    a.ok("track_add", json!({"song": s, "name": "Air", "kind": "recordings"}));
    a.ok("clips_place", json!({"song": s, "clips": [{"track": "Air", "audio": sounds.join("Shop/sweep.wav"), "start": 0}]}));

    let t = a.ok("origins", json!({"song": s}));
    assert!(t.contains("kick.wav, snare.wav: UNKNOWN ORIGIN") && t.contains("sweep.wav: UNKNOWN") && t.contains("CC BY-NC 4.0 (not in anything that earns money") && t.contains("LICENSE.txt") && !t.contains("Lead"), "{t}");
    let t = a.ok("check", json!({"song": s}));
    assert!(t.contains("Nobody noted where these sounds come from") && t.contains("under CC BY-NC 4.0"), "{t}");

    a.ok("origins", json!({"song": s, "action": "set", "of": ["Kit"], "title": "Old drums", "maker": "Bo", "licence": "CC BY 4.0", "link": "https://example.org/drums"}));
    assert!(a.no("origins", json!({"song": s, "action": "set", "of": ["nothing.wav"], "maker": "Bo"})).contains("uses no sound"));
    a.ok("origins", json!({"song": s, "action": "set", "everywhere": sounds.join("Shop"), "maker": "A shop", "licence": "Bought, own terms"}));
    let t = a.ok("origins", json!({"song": s, "action": "credits", "path": dir.join("credits.txt")}));
    assert!(t.contains("Old drums\n  by Bo\n  Licence: CC BY 4.0\n  https://example.org/drums\n  Heard in: Kit") && t.contains("by A shop") && !t.contains("UNKNOWN"), "{t}");
    assert!(std::fs::read_to_string(dir.join("credits.txt")).unwrap().starts_with("Sourced"));
    // Another song knows about the shop too.
    let other = song(&mut a, json!({"name": "Other"}));
    a.ok("track_add", json!({"song": other, "name": "Air", "kind": "sampler", "path": sounds.join("Shop/sweep.wav")}));
    assert!(a.ok("origins", json!({"song": other})).contains("A shop"));

    // The description for programs says it, and a packed song takes it along.
    a.ok("export", json!({"song": s, "path": dir.join("x.wav"), "description": true}));
    let d: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("x.json")).unwrap()).unwrap();
    assert!(d["origins"].as_array().unwrap().iter().any(|o| o["maker"] == "Bo"));
    let packed = dir.join("packed.kanade");
    a.ok("song_save", json!({"song": s, "path": packed, "pack": true}));
    a.ok("song_close", json!({"song": s}));
    std::fs::remove_dir_all(sounds.join("Bells")).unwrap();
    let s: u64 = a.ok("song_open", json!({"path": packed})).split_whitespace().nth(1).unwrap().parse().unwrap();
    let t = a.ok("origins", json!({"song": s}));
    assert!(t.contains("CC BY-NC 4.0") && t.contains("Old drums") && !t.contains("UNKNOWN"), "{t}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn slides_go_through_the_tools_and_through_text() {
    let (channel, dir, studio) = setup("slides");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Slides");
    let s = song(&mut a, json!({"name": "Flute"}));
    a.ok("track_add", json!({"song": s, "name": "Flute", "kind": "synth"}));
    let tune = "D5<-2/0.5%30/1:2@90 ~E5@90 ~[F5 A5]>-1:1@80";
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Tune", "track": "Flute", "melody": tune}]}));
    let read = a.ok("pattern_read", json!({"song": s, "pattern": "Tune"}));
    assert!(read.contains("D5:2@90<-2/0.5%30/1 ~E5@90 | ~[F5 A5]:1@80>-1"), "{read}");
    // What it says can be written again and is the same.
    let id = s as SongId;
    let before = studio.song(id).unwrap().project().patterns[0].notes.clone();
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Tune", "melody": read.lines().nth(1).unwrap()}]}));
    assert_eq!(studio.song(id).unwrap().project().patterns[0].notes, before);
    // Only what is given changes, and only on long notes.
    a.ok("pattern_shape", json!({"song": s, "pattern": "Tune", "bend": {"vibrato": 20, "at_least": 2}}));
    let now = studio.song(id).unwrap().project().patterns[0].notes.clone();
    assert_eq!(now.iter().map(|n| n.bend.vibrato).collect::<Vec<_>>(), [20.0, 20.0, 0.0, 0.0]);
    assert_eq!((now[0].bend.from, now[0].bend.delay), (-2.0, 1.0));
    assert!(a.no("pattern_shape", json!({"song": s, "pattern": "Tune", "bend": {"vibrato": 900}})).contains("400"));
    assert!(a.no("track_change", json!({"song": s, "track": "Flute", "wheel": 12})).contains("Only plugins"));
    a.ok("song_save", json!({"song": s, "path": dir.join("Flute.kanade"), "as_text": true}));
    let text = std::fs::read_to_string(&files(&dir.join("Flute.kanade/patterns"))[0]).unwrap();
    assert!(text.contains("\n0 2 D5 90 <-2/0.5%20/1\n") && text.contains("\n2 2 E5 90 ~%20\n"), "{text}");
    a.ok("song_close", json!({"song": s}));
    let t = a.ok("song_open", json!({"path": dir.join("Flute.kanade")}));
    let s: u64 = t.split_whitespace().nth(1).unwrap().parse().unwrap();
    assert_eq!(studio.song(s as SongId).unwrap().project().patterns[0].notes, now);
}

#[test]
fn a_part_can_be_performed_and_still_read() {
    let (channel, _, studio) = setup("perform");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Player");
    let s = song(&mut a, json!({"name": "Played"}));
    a.ok("track_add", json!({"song": s, "name": "Flute", "kind": "synth"}));
    a.ok("track_add", json!({"song": s, "name": "Koto", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [
        {"pattern": "Tune", "track": "Flute", "melody": "D5<-2:2 G5:.5 A5:1.5 | r:2 D5<-2:1.5 C5:.5 | D5<-2:4"},
        {"pattern": "Strokes", "track": "Koto", "melody": "D4:.5 A4 D5 A4 D4 A4 D5 A4 | [D4 A4 D5 F5]:4"},
    ]}));
    let notes = |i: usize| studio.song(s as SongId).unwrap().project().patterns[i].clone();
    let (tune, strokes) = (notes(0), notes(1));
    let t = a.ok("pattern_shape", json!({"song": s, "pattern": "Tune", "perform": {}}));
    assert!(t.contains("2 phrases"), "{t}");
    let t = a.ok("pattern_shape", json!({"song": s, "pattern": "Strokes", "perform": {"much": 0.8, "seed": 4}}));
    assert!(t.contains("1 rolled chord"), "the name of the track says who plays: {t}");
    let pitches = |p: &kanade_core::Pattern| { let mut l: Vec<u8> = p.notes.iter().map(|n| n.pitch).collect(); l.sort(); l };
    assert!(pitches(&tune) == pitches(&notes(0)) && pitches(&strokes) == pitches(&notes(1)));
    assert!(tune != notes(0) && !notes(0).swell.is_empty() && notes(1).swell.is_empty());
    // Small differences in time do not tear a line into voices and rests of a few thousandths.
    let read = a.ok("pattern_read", json!({"song": s, "pattern": "Tune"}));
    assert_eq!(read.lines().filter(|l| l.contains("D5")).count(), 1, "{read}");
    assert_eq!(read.matches("r:").count(), 1, "{read}");
    // Only the chosen beats, and then the breath of the whole part stays.
    let before = notes(0);
    a.ok("pattern_shape", json!({"song": s, "pattern": "Tune", "from": 0, "to": 3, "perform": {"as": "bowed", "much": 1}}));
    assert!(notes(0).swell == before.swell && notes(0).notes.last() == before.notes.last() && notes(0).notes[0] != before.notes[0]);
    assert!(a.no("pattern_shape", json!({"song": s, "pattern": "Tune", "perform": {"much": 4}})).contains("very free"));
    // An instrument that wavers by itself stops doing so, once its notes do: together they would sound steady.
    a.ok("track_add", json!({"song": s, "name": "Bamboo", "kind": "ready", "ready": "Bamboo flute"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Long", "track": "Bamboo", "melody": "D5:6 A5:6"}]}));
    let knob = || { let p = studio.song(s as SongId).unwrap().project(); match &p.tracks.iter().find(|t| t.name == "Bamboo").unwrap().source { kanade_core::Source::Instrument(i) => match &**i { kanade_core::Instrument::Patch(x) => x.knobs.iter().find(|k| k.name == "vibrato").unwrap().value, _ => panic!() }, _ => panic!() } };
    assert!(knob() > 0.0 && !a.ok("pattern_shape", json!({"song": s, "pattern": "Long", "transpose": 1})).contains("knob") && knob() > 0.0);
    let t = a.ok("pattern_shape", json!({"song": s, "pattern": "Long", "perform": {"as": "wind", "much": 1, "seed": 1}}));
    assert!(t.contains("`vibrato` knob of Bamboo") && knob() == 0.0, "{t}");
}
