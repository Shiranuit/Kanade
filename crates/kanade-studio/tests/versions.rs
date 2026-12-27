//! Versions, alternatives and proposals through the tools.

mod common;
use common::*;
use kanade_core::{Author, MASTER};
use kanade_studio::serve;
use serde_json::json;

#[test]
fn versions_and_alternatives() {
    let (channel, dir, studio) = setup("versions");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Versions");
    let s = song(&mut a, json!({"name": "Two ways", "bpm": 120, "key": "C major"}));
    a.ok("track_add", json!({"song": s, "name": "Lead", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Tune", "track": "Lead", "melody": "C5:1 D5 E5 F5 G5 F5 E5 D5 C5 E5 G5 E5 D5 E5 D5 C5"}]}));
    a.ok("version", json!({"song": s, "action": "keep", "name": "Quiet"}));
    a.ok("track_change", json!({"song": s, "track": "Lead", "gain_db": 6, "pan": 0.3}));
    let t = a.ok("version", json!({"song": s, "action": "compare", "version": "Quiet"}));
    assert!(t.contains("Lead: +6.0 dB, moved left or right") && t.contains("Loudness -"), "{t}");

    // Heard in turn, equally loud, without losing the place.
    let live = studio.live(s as _).unwrap();
    live.ready();
    a.ok("playback", json!({"song": s, "action": "play", "beat": 4}));
    std::thread::sleep(std::time::Duration::from_millis(300));
    let id = studio.song(s as _).unwrap().project().versions[0].id;
    a.ok("version", json!({"song": s, "action": "hear", "version": "Quiet"}));
    std::thread::sleep(std::time::Duration::from_millis(100));
    let st = live.status();
    assert!(st.playing && st.other == Some(id) && st.beat > 4.2 && st.beat < 12.0, "{:?} {}", st.other, st.beat);
    a.ok("version", json!({"song": s, "action": "hear"}));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(live.status().other.is_none() && live.status().playing);
    a.ok("playback", json!({"song": s, "action": "stop"}));
    let p = studio.song(s as _).unwrap().project();
    let (x, y) = studio.evened(&p, &p.versions[0].song).unwrap();
    let (x, y) = (studio.loudness_of(&x.into()).unwrap(), studio.loudness_of(&y.into()).unwrap());
    assert!((x - y).abs() < 0.3, "{x} {y}");

    a.ok("version", json!({"song": s, "action": "go_back", "version": "Quiet"}));
    let p = studio.song(s as _).unwrap().project();
    assert!(p.tracks[1].gain_db == 0.0 && p.versions.len() == 1);

    // Alternatives for the second half, and a file of each.
    let t = a.ok("alternatives", json!({"song": s, "place": "Answer", "tracks": ["Lead"], "from": 8, "to": 16, "vary": {"count": 2, "much": 0.6}}));
    assert!(t.contains("1. First (HEARD), 2. Variation 1, 3. Variation 2"), "{t}");
    let t = a.ok("alternatives", json!({"song": s, "place": "Answer", "add": "Silence", "empty": true}));
    assert!(t.contains("4. Silence (HEARD)") && t.contains("Heard now: nothing"), "{t}");
    a.ok("export", json!({"song": s, "path": dir.join("way.wav"), "each": "Answer", "echo": "own_file"}));
    let sounds: Vec<Vec<f32>> = ["First", "Variation 1", "Variation 2", "Silence"].iter().map(|n| read(&dir.join(format!("way - {n}.wav")))[0].clone()).collect();
    for (i, x) in sounds.iter().enumerate() {
        assert!(sounds[..i].iter().all(|y| y != x), "{i}");
        // The first half is the same in all.
        assert_eq!(x[..3 * 48000], sounds[0][..3 * 48000]);
    }
    a.ok("alternatives", json!({"song": s, "place": "Answer", "choose": "Variation 2", "keep": true}));
    let p = studio.song(s as _).unwrap().project();
    assert!(p.choices.is_empty() && p.patterns.len() == 2);

    // Saved and opened again, everything is there.
    let f = dir.join("two.kanade");
    a.ok("song_save", json!({"song": s, "path": f}));
    a.ok("song_close", json!({"song": s}));
    assert!(a.ok("song_open", json!({"path": f})).contains("Versions: ["));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn assistants_ask_first() {
    let (channel, dir, studio) = setup("proposals");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Ada");
    let mut b = Agent::new(&channel, "Bob");
    let s = song(&mut a, json!({"name": "Mine", "bpm": 100}));
    a.ok("track_add", json!({"song": s, "name": "Lead", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Tune", "track": "Lead", "melody": "C5:1 D5 E5 F5"}]}));
    a.ok("song_change", json!({"song": s, "ask_first": true}));
    let id = s as kanade_core::SongId;
    let main = studio.song(id).unwrap();
    let before = main.project();
    // Looking changes nothing; the first change begins a proposal.
    assert!(a.ok("song_read", json!({"song": s})).contains("WANTS TO BE ASKED"));
    assert!(studio.proposals(id).is_empty());
    a.ok("track_change", json!({"song": s, "track": "Lead", "gain_db": -4}));
    a.ok("track_add", json!({"song": s, "name": "Bass", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Low", "track": "Bass", "melody": "C2:4"}]}));
    b.ok("song_change", json!({"song": s, "bpm": 80}));
    assert_eq!(main.project(), before);
    // Each works on with what they proposed, and sees nothing of the other.
    let t = a.ok("song_read", json!({"song": s}));
    assert!(t.contains("Bass") && t.contains("100 bpm"));
    assert!(!b.ok("song_read", json!({"song": s})).contains("Bass"));
    assert!(a.ok("listen", json!({"song": s, "no_picture": true})).contains("Bass"));
    assert!(!a.ok("songs_list", json!({})).contains("[2]"), "proposals are not listed as songs");
    // Meanwhile the user goes on, on the same track.
    studio.edit(id, &Author::User, "Pan", |p| { let t = p.tracks[1].id; p.track_mut(t)?.pan = -0.5; p.add_track("Hall", kanade_core::Source::Bus); Ok(()) }).unwrap();
    assert!(a.ok("song_read", json!({"song": s})).contains("Hall"));
    assert!(a.no("proposal", json!({"song": s, "action": "accept"})).contains("Only the user"));
    assert!(a.no("song_change", json!({"song": s, "ask_first": false})).contains("Only the user"));
    let t = a.ok("proposal", json!({"song": s, "action": "ready", "text": "A bass below"}));
    assert!(t.contains("1. Lead: -4.0 dB") && t.contains("New track Bass") && !t.contains("Hall"), "{t}");
    assert!(a.no("song_close", json!({"song": s})).contains("nobody has answered"));

    let all = studio.proposals(id);
    assert_eq!(all.len(), 2);
    let ada = all.iter().find(|p| p.by.to_string() == "Ada").unwrap();
    assert!(ada.ready && ada.text == "A bass below");
    // Heard before it is answered.
    studio.hear(id, Some((ada.id, ada.song.clone()))).unwrap();
    let live = studio.live(id).unwrap();
    live.ready();
    assert_eq!(live.status().other, Some(ada.id));
    studio.hear(id, None).unwrap();
    // The bass is accepted, the level is not.
    let part = |w: &str| ada.changes.iter().find(|c| c.text.contains(w)).unwrap().part.clone();
    studio.accept(ada.id, Some(&[part("Low")]), "").unwrap();
    let p = main.project();
    assert!(p.tracks.iter().any(|t| t.name == "Bass") && p.clips.len() == 2 && p.tracks[1].gain_db == 0.0 && p.tracks[1].pan == -0.5);
    let left = studio.proposals(id);
    let ada = left.iter().find(|p| p.by.to_string() == "Ada").unwrap();
    assert_eq!(ada.changes.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["Lead: -4.0 dB"]);
    studio.refuse(ada.id, Some(&[ada.changes[0].part.clone()]), "").unwrap();
    // Nothing is left of it, so it is over. The other one is accepted as a whole, as one step.
    let bob = &studio.proposals(id)[..];
    assert!(bob.len() == 1 && bob[0].by.to_string() == "Bob");
    studio.accept(bob[0].id, None, "").unwrap();
    assert!(main.project().bpm() == 80.0 && studio.proposals(id).is_empty());
    main.lock().undo();
    assert!(main.project().bpm() == 100.0 && main.project().track(MASTER).is_ok());
    // The next change begins anew.
    a.ok("track_change", json!({"song": s, "track": "Lead", "mute": true}));
    assert_eq!(studio.proposals(id).len(), 1);
    a.ok("proposal", json!({"song": s, "action": "withdraw"}));
    assert!(studio.proposals(id).is_empty());
    drop((a, b));
    std::fs::remove_dir_all(dir).unwrap();
}
