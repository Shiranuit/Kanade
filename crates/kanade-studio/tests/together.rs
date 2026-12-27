//! An assistant offers ideas and waits; the user hears them, chooses, and says why.

mod common;
use std::time::{Duration, Instant};

use common::*;
use kanade_core::{Author, Part, Spot, note_changes};
use kanade_studio::serve;
use kanade_studio::together::Focus;
use serde_json::json;

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() { assert!(t.elapsed() < Duration::from_secs(10), "{what}"); std::thread::sleep(Duration::from_millis(20)) }
}

#[test]
fn ideas_to_choose_from() {
    let (channel, dir, studio) = setup("ideas");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Ada");
    let s = song(&mut a, json!({"name": "Choice", "bpm": 120, "key": "C major"}));
    let id = s as _;
    a.ok("track_add", json!({"song": s, "name": "Lead", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Tune", "track": "Lead", "melody": "C5:1 D5 E5 F5"}]}));
    let main = studio.song(id).unwrap();
    let before = main.project();

    // Three ideas, the user need not have asked to be asked. The song stays as it is.
    assert!(a.no("proposal", json!({"song": s, "action": "ready"})).contains("no proposal"));
    a.ok("proposal", json!({"song": s, "action": "begin", "idea": "Low drone", "text": "Calm and dark"}));
    a.ok("track_add", json!({"song": s, "name": "Drone", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Low", "track": "Drone", "melody": "C2:4"}]}));
    // Another session of hers is not drawn into the idea.
    let mut other = Agent::new(&channel, "Ada");
    assert!(!other.ok("song_read", json!({"song": s})).contains("Drone") && a.ok("song_read", json!({"song": s})).starts_with("THIS IS THE SONG WITH YOUR IDEA \"Low drone\""));
    a.ok("proposal", json!({"song": s, "action": "begin", "idea": "Higher end"}));
    let t = a.ok("song_read", json!({"song": s}));
    assert!(!t.contains("Drone"), "each idea begins from the song: {t}");
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Tune", "melody": "C5:1 D5 G5 A5"}]}));
    a.ok("proposal", json!({"song": s, "action": "begin", "idea": "Both", "from": "Low drone"}));
    assert!(a.ok("song_read", json!({"song": s})).contains("Drone"));
    assert!(a.no("proposal", json!({"song": s, "action": "begin", "idea": "Fourth", "from": "Nothing"})).contains("no idea"));
    a.ok("track_change", json!({"song": s, "track": "Lead", "pan": 0.4}));
    a.ok("proposal", json!({"song": s, "action": "begin", "idea": "Empty"}));
    assert!(a.no("proposal", json!({"song": s, "action": "ready"})).contains("\"Empty\" changes nothing"));
    a.ok("proposal", json!({"song": s, "action": "withdraw", "idea": "empty"}));
    assert!(main.project() == before);
    let t = a.ok("proposal", json!({"song": s, "action": "ready", "text": "Which mood?"}));
    assert!(["\"Low drone\"", "Calm and dark", "\"Higher end\"", "\"Both\""].iter().all(|w| t.contains(w)), "{t}");
    let all = studio.proposals(id);
    assert!(all.len() == 3 && all.iter().all(|p| p.ready && p.about == "Which mood?") && all[1].begins() == Some(0.0));
    // Afterwards the assistant works on the song itself again.
    a.ok("track_change", json!({"song": s, "track": "Lead", "gain_db": -2}));
    assert_eq!(main.project().tracks[1].gain_db, -2.0);

    // It waits, and the window can show that. Meanwhile the user asks for more of a kind.
    let find = |n: &str| studio.proposals(id).into_iter().find(|p| p.name == n).unwrap();
    let mut waiter = Agent::new(&channel, "Ada");
    let t = std::thread::spawn(move || waiter.ok("wait_for_user", json!({"song": s, "seconds": 20})));
    until("it is shown that she waits", || studio.together.waiting() == [(Author::Agent("Ada".into()), id)]);
    studio.more_like(find("Low drone").id, "but softer").unwrap();
    let t = t.join().unwrap();
    assert!(t.contains("more ideas like \"Low drone\"") && t.contains("\"but softer\"") && t.contains("`from`"), "{t}");
    until("she no longer waits", || studio.together.waiting().is_empty());
    assert!(a.ok("wait_for_user", json!({"song": s, "seconds": 0.2})).contains("not answered yet"));

    // Single notes of an idea: only the last one, and what it replaces.
    let high = find("Higher end");
    let pattern = main.project().patterns[0].id;
    let (new, gone) = note_changes(&main.project().pattern(pattern).unwrap().notes, &high.song.pattern(pattern).unwrap().notes);
    let last = *new.iter().max_by(|a, b| a.start.total_cmp(&b.start)).unwrap();
    let old = kanade_core::replaced(&last, &gone).unwrap();
    assert!(last.pitch == 81 && old.pitch == 77 && last.start == old.start);
    let one = Part::Notes { pattern, gone: vec![old], new: vec![last] };
    let heard = studio.with_parts(high.id, std::slice::from_ref(&one)).unwrap();
    let pitches = |p: &kanade_core::Project| p.pattern(pattern).unwrap().notes.iter().map(|n| n.pitch).collect::<Vec<_>>();
    assert_eq!(pitches(&heard), [72, 74, 76, 81]);
    studio.accept(high.id, Some(&[one]), "").unwrap();
    assert_eq!(pitches(&main.project()), [72, 74, 76, 81]);
    // The rest of it is still there, and refused the same way.
    let high = find("Higher end");
    let q = &high.song.pattern(pattern).unwrap().notes;
    let (new, gone) = note_changes(&main.project().pattern(pattern).unwrap().notes, q);
    assert!(new.len() == 1 && gone.len() == 1);
    studio.refuse(high.id, Some(&[Part::Notes { pattern, gone, new }]), "too high").unwrap();
    assert!(studio.proposals(id).iter().all(|p| p.name != "Higher end"), "nothing is left of it");
    // She does not wait, and learns it with whatever she does next.
    let (_, _, r) = a.raw("song_read", json!({"song": s}));
    let t = r["content"][1]["text"].as_str().unwrap();
    assert!(t.starts_with("MEANWHILE") && t.contains("A5 at beat 3") && t.contains("G5 at beat 2") && t.contains("\"too high\""), "{t}");
    assert!(a.raw("song_read", json!({"song": s})).2["content"][1].is_null(), "it is said once");

    // Choosing one ends the others.
    studio.accept(find("Both").id, None, "").unwrap();
    let p = main.project();
    assert!(p.tracks.iter().any(|t| t.name == "Drone") && p.tracks[1].pan == 0.4 && studio.proposals(id).is_empty());
    assert!(a.ok("wait_for_user", json!({"song": s})).contains("accepted \"Both\""));
    main.lock().undo();
    assert!(!main.project().tracks.iter().any(|t| t.name == "Drone"), "one step to undo");

    // All refused, with a reason.
    for n in ["One", "Two"] {
        a.ok("proposal", json!({"song": s, "action": "begin", "idea": n}));
        a.ok("track_change", json!({"song": s, "track": "Lead", "pan": if n == "One" { -0.5 } else { 0.5 }}));
    }
    a.ok("proposal", json!({"song": s, "action": "ready"}));
    studio.refuse_all(id, &Author::Agent("Ada".into()), "keep it in the middle").unwrap();
    let t = a.ok("wait_for_user", json!({"song": s}));
    assert!(t.contains("refused all") && t.contains("in the middle") && studio.proposals(id).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_the_user_points_at() {
    let (channel, dir, studio) = setup("focus");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Ada");
    let s = song(&mut a, json!({"name": "Look", "bpm": 120}));
    a.ok("track_add", json!({"song": s, "name": "Lead", "kind": "synth"}));
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "Tune", "track": "Lead", "melody": "C5:1 D5 E5 F5"}]}));
    assert!(a.ok("user_focus", json!({})).contains("no window"));
    let p = studio.song(s as _).unwrap().project();
    let q = &p.patterns[0];
    studio.together.look(Some(Focus { song: s as _, seen: vec!["Song".into()], at_work: "piano roll".into(), track: Some(p.tracks[1].id), pattern: Some(q.id), notes: q.notes[1..3].to_vec(), clips: vec![p.clips[0].id], area: Some((4.0, 8.0, vec![p.tracks[1].id])), ..Default::default() }));
    let t = a.ok("user_focus", json!({}));
    assert!(t.contains("piano roll") && t.contains("D5 1 1, E5 2 1") && !t.contains("F5") && t.contains("Tune on Lead") && t.contains("beats 4 to 8 (bars 2 to 2)"), "{t}");

    // A comment ends the waiting, too, but only one she has not seen.
    let song = studio.song(s as _).unwrap();
    let write = |text: &str| song.lock().edit(Author::User, "Comment", |p| { let c = p.add_comment(Spot { tracks: vec![], pattern: None, from: 0.0, to: 4.0, keys: None })?; p.answer(c, &Author::User, text) }).unwrap();
    write("warmer");
    assert!(a.ok("comments_read", json!({"song": s})).contains("warmer"));
    write("slower");
    let t = a.ok("wait_for_user", json!({"song": s}));
    assert!(t.contains("slower") && !t.contains("warmer"), "{t}");
    assert!(a.ok("wait_for_user", json!({"song": s, "seconds": 0})).contains("not answered"));

    // Who goes away no longer waits, and an answer is kept for them.
    use std::io::{BufRead, BufReader, Write};
    use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};
    let mut gone = BufReader::new(Stream::connect(channel.as_str().to_ns_name::<GenericNamespaced>().unwrap()).unwrap());
    let say = |to: &mut BufReader<Stream>, m: serde_json::Value| writeln!(to.get_mut(), "{m}").unwrap();
    for m in [json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "Eve", "version": "1"}}}), json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "wait_for_user", "arguments": {"song": s, "seconds": 0}}})] { say(&mut gone, m) }
    // Both comments are news for her.
    let mut line = String::new();
    while !line.contains("warmer") { line.clear(); assert!(gone.read_line(&mut line).unwrap() > 0) }
    say(&mut gone, json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "wait_for_user", "arguments": {"song": s, "seconds": 600}}}));
    until("Eve waits", || studio.together.waiting().len() == 1);
    drop(gone);
    until("Eve is gone", || studio.together.waiting().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
