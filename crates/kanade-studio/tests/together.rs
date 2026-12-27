//! An assistant offers ideas and waits; the user hears them, chooses, and says why.

mod common;
use std::time::{Duration, Instant};

use common::*;
use kanade_core::{Author, Part, Spot, note_changes};
use kanade_studio::ideas::Lit;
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
    let all = studio.table(id).offers;
    assert!(all.len() == 3 && all.iter().all(|o| o.idea.about == "Which mood?" && o.on() == 0) && studio.table(id).song.is_none());
    // Afterwards the assistant works on the song itself again.
    a.ok("track_change", json!({"song": s, "track": "Lead", "gain_db": -2}));
    assert_eq!(main.project().tracks[1].gain_db, -2.0);

    // Changes are switched on one by one, and heard in the song, which does not know them.
    let now = || studio.table(id);
    let find = |n: &str| now().offers.into_iter().find(|o| o.idea.name == n).unwrap();
    let live = || { let l = studio.live(id).unwrap(); l.ready(); std::thread::sleep(Duration::from_millis(60)); l.status().other };
    let tried = || now().song.expect("something is on");
    let has = |p: &kanade_core::Project, n: &str| p.tracks.iter().any(|t| t.name == n);
    let drone = find("Low drone");
    let was = main.project();
    studio.switch(id, drone.idea.id, &drone.parts(), true).unwrap();
    assert!(has(&tried(), "Drone") && !has(&main.project(), "Drone") && Some(kanade_studio::live::TRIAL) == live());
    // The other idea has the same track, so there it is on as well.
    assert_eq!(find("Both").lit.iter().filter(|l| **l == Lit::On).count(), 1);
    assert_eq!((now().on, find("Low drone").on()), (1, 1));
    // The user goes on working on the song meanwhile, and hears that too.
    studio.edit(id, &Author::User, "Mute", |p| { p.tracks[1].mute = true; Ok(()) }).unwrap();
    assert!(tried().tracks[1].mute && has(&tried(), "Drone"));
    main.lock().undo();
    // A pattern alone, and afterwards the song on trial again, at the place where it stood. Without a sound output nothing plays.
    let l = studio.live(id).unwrap();
    if l.shared().is_some() {
        let calm = || { l.ready(); std::thread::sleep(Duration::from_millis(60)); l.status() };
        l.seek(2.0);
        assert!((calm().beat - 2.0).abs() < 1e-3);
        l.play_pattern(main.project().patterns[0].id, None, 0.0);
        assert!(calm().alone.is_some());
        studio.switch_all(id, false).unwrap();
        assert!(calm().alone.is_some(), "it goes on while changes are switched");
        studio.switch_all(id, true).unwrap();
        l.stop();
        let st = calm();
        assert!(st.other == Some(kanade_studio::live::TRIAL) && st.alone.is_none() && (st.beat - 2.0).abs() < 1e-3, "{:?} {}", st.other, st.beat);
    }
    // Everything off, to compare, and the same on again.
    studio.switch_all(id, false).unwrap();
    assert!(now().song.is_none() && now().before == 1 && live().is_none());
    studio.switch_all(id, true).unwrap();
    assert!(has(&tried(), "Drone") && now().before == 0 && live().is_some());
    // A proposed track is heard alone without anything in the song.
    let new = tried().tracks.iter().find(|t| t.name == "Drone").unwrap().id;
    studio.trial_track(id, new, true).unwrap();
    assert!(tried().track(new).unwrap().solo && main.project() == was);
    a.ok("show", json!({"song": s, "track": "Drone", "panel": "piano_roll"}));
    assert_eq!(studio.view.lock().unwrap().take().unwrap().track, Some(new), "what is on trial can be shown");
    assert!(a.ok("proposal", json!({"song": s, "action": "solo", "track": "Drone"})).contains("all tracks again") && !tried().track(new).unwrap().solo);
    assert!(a.ok("proposal", json!({"song": s, "action": "solo", "track": "Drone"})).contains("alone") && a.no("proposal", json!({"song": s, "action": "solo", "track": "Lead"})).contains("track_change"));
    // Measured on what comes out: the drone sounds, and the lead does not.
    let l = studio.live(id).unwrap();
    if let Some(shared) = { l.ready(); l.shared() } {
        let loud = |track| { let s = l.status(); s.meters.iter().find(|m| m.0 == track).map_or(0.0, |m| shared.take_peak(m.1).into_iter().fold(0.0, f32::max)) };
        let hear = || {
            l.play(Some(0.0));
            std::thread::sleep(Duration::from_millis(400));
            for t in &tried().tracks { loud(t.id); }
            std::thread::sleep(Duration::from_millis(400));
            let r = (loud(new), loud(kanade_core::MASTER), loud(main.project().tracks[1].id));
            l.stop();
            r
        };
        let (drone, master, lead) = hear();
        assert!(drone > 0.001 && master > 0.001 && lead < 1e-5, "alone: {drone} {master} {lead}");
        studio.trial_track(id, new, true).unwrap();
        l.ready();
        let (drone, _, lead) = hear();
        assert!(drone > 0.001 && lead > 0.001, "together: {drone} {lead}");
        studio.trial_track(id, new, true).unwrap();
        println!("measured");
    }
    studio.trial_track(id, new, true).unwrap();

    // The user changes the proposed track by hand: the idea changes and stays on, and the song knows nothing of it.
    let low = drone.idea.id;
    let level = || tried().track(new).unwrap().gain_db;
    let t = now();
    assert!(t.home(&was, new) == Some(low) && t.home(&was, was.tracks[1].id).is_none());
    for x in [-3.0, -5.0] { studio.edit_idea(id, low, Some("level"), "Level", |p| { p.track_mut(new)?.gain_db = x; Ok(()) }).unwrap(); }
    assert!(level() == -5.0 && now().on == 1 && now().note.is_empty() && main.project() == was);
    let fresh = studio.edit_idea(id, low, None, "Copy a track", |p| p.copy_track(new, true)).unwrap();
    let o = find("Low drone");
    assert!(o.lit.iter().all(|l| *l == Lit::On) && tried().track(fresh).is_ok() && tried().clips.iter().any(|c| c.track == fresh), "what is added is on as well: {:?}", o.idea.changes.iter().map(|c| &c.text).zip(&o.lit).collect::<Vec<_>>());
    assert_eq!(studio.undo_idea(id, low, true).as_deref(), Some("Copy a track"));
    assert_eq!(studio.undo_idea(id, low, true).as_deref(), Some("Level"));
    assert!(level() == 0.0 && now().on == 1 && studio.undo_idea(id, low, true).is_none(), "what she did stays");
    assert_eq!(studio.undo_idea(id, low, false).as_deref(), Some("Level"));
    assert_eq!(level(), -5.0);
    // Back, so that the rest finds what she made.
    studio.undo_idea(id, low, true).unwrap();
    assert!(studio.undo_idea(id, low, true).is_none() && main.project() == was);

    // Single notes of an idea: only the last one, and what it replaces.
    let high = find("Higher end").idea;
    let pattern = main.project().patterns[0].id;
    let (come, gone) = note_changes(&main.project().pattern(pattern).unwrap().notes, &high.song.pattern(pattern).unwrap().notes);
    let last = *come.iter().max_by(|a, b| a.start.total_cmp(&b.start)).unwrap();
    let old = kanade_core::replaced(&last, &gone).unwrap();
    assert!(last.pitch == 81 && old.pitch == 77 && last.start == old.start);
    let one = Part::Notes { pattern, gone: vec![old], new: vec![last] };
    let pitches = |p: &kanade_core::Project| p.pattern(pattern).unwrap().notes.iter().map(|n| n.pitch).collect::<Vec<_>>();
    studio.switch(id, high.id, std::slice::from_ref(&one), true).unwrap();
    assert!(pitches(&tried()) == [72, 74, 76, 81] && find("Higher end").lit == [Lit::Some(2, 4)]);
    studio.switch(id, high.id, &[high.changes[0].part.clone()], true).unwrap();
    assert!(pitches(&tried()) == [72, 74, 79, 81] && find("Higher end").lit == [Lit::On]);
    studio.switch(id, high.id, &[one], false).unwrap();
    assert!(pitches(&tried()) == [72, 74, 79, 77] && now().on == 2);

    // Not convinced: comments go to her, and everything stays. She waits, and the window can show that.
    let mut waiter = Agent::new(&channel, "Ada");
    let t = std::thread::spawn(move || waiter.ok("wait_for_user", json!({"song": s, "seconds": 20})));
    until("it is shown that she waits", || studio.together.waiting() == [(Author::Agent("Ada".into()), id)]);
    studio.send_comments(id, &[(Some(drone.idea.id), "but softer".into()), (None, "more life. ".into()), (None, " ".into())]).unwrap();
    let t = t.join().unwrap();
    assert!(t.contains("not convinced") && t.contains("They changed \"Low drone\" by hand") && t.contains("About \"Low drone\" they say: \"but softer\"") && t.contains("They say: \"more life\"") && t.contains("`from`"), "{t}");
    until("she knows", || studio.asked(id) == [(Author::Agent("Ada".into()), true)]);
    until("she no longer waits", || studio.together.waiting().is_empty());
    assert!(a.ok("wait_for_user", json!({"song": s, "seconds": 0.2})).contains("not answered yet"));
    assert!(now().on == 2 && now().talk.len() == 2);
    a.ok("proposal", json!({"song": s, "action": "say", "idea": "Low drone", "text": "Softer it is"}));
    assert!(now().talk.last().is_some_and(|l| l.text == "Softer it is" && l.idea == Some(drone.idea.id)) && studio.asked(id).is_empty());
    // She offers another one beside the old ones. Its drone is another one, so both cannot be had.
    a.ok("proposal", json!({"song": s, "action": "begin", "idea": "Soft drone", "from": "Low drone"}));
    a.ok("track_change", json!({"song": s, "track": "Drone", "gain_db": -9}));
    assert_eq!(now().offers.len(), 3, "not before it is ready");
    assert_eq!(now().busy, [Author::Agent("Ada".into())]);
    let t = a.ok("proposal", json!({"song": s, "action": "ready"}));
    assert!(t.contains("All 4 are on offer") && t.contains("the user: but softer"), "{t}");
    let soft = find("Soft drone");
    studio.switch(id, soft.idea.id, &soft.parts(), true).unwrap();
    let t = now();
    assert!(t.note.starts_with("New track Drone (1 note) (\"Low drone\") is disabled now, because of a clash") && t.on == 2 && find("Low drone").on() == 0, "{}", t.note);
    // What she changes of something that is on is off until the user has seen it.
    a.ok("proposal", json!({"song": s, "action": "begin", "idea": "Soft drone"}));
    a.ok("track_change", json!({"song": s, "track": "Drone", "gain_db": -20}));
    a.ok("proposal", json!({"song": s, "action": "ready"}));
    assert!(now().note.contains("was changed by Ada, so it is disabled") && find("Soft drone").on() == 0 && !has(&tried(), "Drone"));
    // She can switch for the user, but not decide.
    assert!(a.ok("proposal", json!({"song": s, "action": "enable", "idea": "both", "changes": [1]})).contains("on trial"));
    assert!(a.no("proposal", json!({"song": s, "action": "keep"})).contains("Only the user") && a.no("proposal", json!({"song": s, "action": "send"})).contains("Only the user"));
    let on: Vec<String> = now().offers.iter().flat_map(|o| o.idea.changes.iter().zip(&o.lit).filter(|x| *x.1 != Lit::Off).map(|x| x.0.text.clone())).collect();
    assert_eq!(on, ["Lead, Tune: 2 new notes, 2 notes gone", "Lead: further right"]);
    // What she withdraws is no longer heard.
    a.ok("proposal", json!({"song": s, "action": "withdraw", "idea": "Soft drone"}));
    assert_eq!(now().offers.len(), 3);
    assert_eq!(main.project(), was, "nothing of all this is in the song");

    // Deciding ends it: what is on goes into the song as one step, and she hears all of it.
    studio.switch(id, find("Both").idea.id, &find("Both").parts(), true).unwrap();
    let tried = tried();
    studio.keep_changes(id, &[(None, "lovely".into())]).unwrap();
    let p = main.project();
    assert!(has(&p, "Drone") && p.tracks[1].pan == 0.4 && pitches(&p) == [72, 74, 79, 77] && studio.proposals(id).is_empty());
    assert_eq!(kanade_core::differences(&p, &tried), vec![], "what was heard is what is kept");
    assert!(live().is_none() && now().offers.is_empty() && now().talk.is_empty());
    let (_, _, r) = a.raw("song_read", json!({"song": s}));
    let t = r["content"][1]["text"].as_str().unwrap();
    assert!(t.starts_with("MEANWHILE") && t.contains("In the song now") && t.contains("only these notes in Tune: new: G5 at beat 2, gone: E5 at beat 2 (\"Higher end\")") && t.contains("\"lovely\""), "{t}");
    assert!(a.raw("song_read", json!({"song": s})).2["content"][1].is_null(), "it is said once");
    main.lock().undo();
    assert_eq!(main.project(), was, "one step to undo");

    // Nothing of it, with a reason.
    for n in ["One", "Two"] {
        a.ok("proposal", json!({"song": s, "action": "begin", "idea": n}));
        a.ok("track_change", json!({"song": s, "track": "Lead", "pan": if n == "One" { -0.5 } else { 0.5 }}));
    }
    a.ok("proposal", json!({"song": s, "action": "begin", "idea": "Three"}));
    a.ok("track_change", json!({"song": s, "track": "Lead", "mute": true}));
    a.ok("proposal", json!({"song": s, "action": "ready"}));
    let (x, y, z) = (find("One"), find("Two"), find("Three"));
    for o in [&x, &z, &y] { studio.switch(id, o.idea.id, &o.parts(), true).unwrap() }
    assert!(now().note.starts_with("Lead: further left (\"One\") is disabled") && now().on == 2 && now().song.unwrap().tracks[1].mute);
    studio.switch_all(id, false).unwrap();
    studio.keep_changes(id, &[(None, "keep it in the middle".into())]).unwrap();
    let t = a.ok("wait_for_user", json!({"song": s}));
    assert!(t.contains("kept the song as it is") && t.contains("in the middle") && studio.proposals(id).is_empty() && main.project() == was);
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
