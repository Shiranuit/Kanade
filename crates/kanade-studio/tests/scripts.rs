//! Scripts through the tools.

mod common;
use common::*;
use kanade_core::{Author, Instrument, SongId};
use kanade_studio::script::Given;
use kanade_studio::serve;
use kanade_studio::tools::Server;
use serde_json::json;

#[test]
fn scripts_work_on_songs() {
    let (channel, dir, studio) = setup("scripts");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Scripts");
    let s = song(&mut a, json!({"name": "Made", "bpm": 120, "key": "C major"}));
    let id = s as SongId;
    let steps = || studio.song(id).unwrap().lock().history().0.len();
    let now = || studio.song(id).unwrap().project();

    // Many tools, one step.
    let n = steps();
    let text = r#"
        -- Makes some tracks
        -- @many = 2  How many
        for i = 1, args.many do
            local text, id = kanade.track_add{ name = "Voice " .. i, kind = "synth" }
            assert(text:find("Voice") and id > 0)
            local melody = {}
            for _ = 1, 8 do table.insert(melody, kanade.name(math.random(60, 72))) end
            kanade.pattern_write{ parts = {{ pattern = "Tune " .. i, track = id, melody = table.concat(melody, " ") }} }
            print("made", i)
        end
        return { tracks = #kanade.song().tracks }
    "#;
    let t = a.ok("script", json!({"song": s, "text": text, "args": {"many": 3}, "seed": 5}));
    assert!(t.contains("made 3") && t.contains("\"tracks\": 4"), "{t}");
    assert_eq!(steps(), n + 1);
    let first = now();
    assert!(a.ok("history", json!({"song": s, "action": "list"})).contains("Script"));
    // The same seed gives the same song, another one does not.
    let mut tunes = vec![];
    for seed in [5, 6] {
        a.ok("history", json!({"song": s, "action": "undo"}));
        a.ok("script", json!({"song": s, "text": text, "args": {"many": 3}, "seed": seed}));
        tunes.push(now().patterns.iter().map(|q| q.notes.clone()).collect::<Vec<_>>());
    }
    assert!(tunes[0] == first.patterns.iter().map(|q| q.notes.clone()).collect::<Vec<_>>() && tunes[0] != tunes[1]);

    // What fails leaves nothing behind, and says where.
    let before = now();
    let e = a.no("script", json!({"song": s, "name": "Half", "text": "kanade.track_change{track = 'Voice 1', mute = true}\nprint('so far')\nkanade.track_change{track = 'Nobody', mute = true}"}));
    assert!(e.contains("Half, line 3") && e.contains("Nobody") && e.contains("so far"), "{e}");
    assert_eq!(now(), before);
    assert!(a.no("script", json!({"song": s, "text": "local x = = 2"})).contains("line 1"));
    assert!(a.no("script", json!({"song": s, "text": text, "args": {"mny": 3}})).contains("It has: many"));
    // A script can go on after a mistake if it wants to.
    assert!(a.ok("script", json!({"song": s, "text": "return tostring((pcall(kanade.track_change, {track = 'Nobody'})))"})).contains("false"));

    // The whole song as a table, there and back.
    a.ok("script", json!({"song": s, "text": "local p = kanade.song()\nfor _, q in p.patterns do for _, n in q.notes do n.pitch += 12 end end\nkanade.set(p)"}));
    assert_eq!(now().patterns[0].notes[0].pitch, before.patterns[0].notes[0].pitch + 12);
    assert!(a.no("script", json!({"song": s, "text": "local p = kanade.song() p.tracks[2].output = 99 kanade.set(p)"})).contains("99"));
    assert!(a.no("script", json!({"song": s, "text": "local p = kanade.song() p.patterns[1].notes[1].pitch = 1/0 kanade.set(p)"})).contains("finite"));

    // Nothing outside the song without leave.
    let wave = dir.join("x.wav");
    let export = json!({"song": s, "text": format!("return kanade.export{{path = [[{}]]}}", wave.display())});
    assert!(a.no("script", export.clone()).contains("may not use files"));
    let mut may = export;
    may["files"] = true.into();
    assert!(a.ok("script", may).contains("Wrote") && wave.is_file());
    assert_eq!(a.ok("script", json!({"song": s, "text": "return tostring(io) .. tostring(require) .. tostring(os)"})), "nilnilnil");

    // It ends when it is told to.
    let t = a.ok("script", json!({"song": s, "text": "while true do end", "background": true}));
    let job: u64 = t.split_whitespace().nth(1).unwrap().parse().unwrap();
    assert!(a.ok("jobs", json!({"job": job, "stop": true})).contains("Stopped"));

    // One that was there while the song changed brings over only its own work.
    let other = studio.clone();
    let change = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        other.edit(id, &Author::User, "Pan", |p| { p.tracks[2].pan = 0.5; Ok(()) }).unwrap();
    });
    a.ok("script", json!({"song": s, "text": "kanade.track_change{track = 'Voice 1', gain_db = -7}\nfor i = 1, 6 do kanade.listen{no_picture = true} kanade.track_change{track = 'Voice 1', pan = i / 10} end"}));
    change.join().unwrap();
    assert!(now().tracks[1].gain_db == -7.0 && now().tracks[2].pan == 0.5);

    // Kept by name.
    a.ok("script", json!({"action": "save", "name": "Quiet all", "text": "-- Everything quieter\n-- @by = 3  dB\nfor _, t in kanade.song().tracks do kanade.track_change{track = t.id, gain_db = t.gain_db - args.by} end"}));
    assert!(a.ok("script", json!({"action": "list"})).contains("Quiet all: Everything quieter\n    by = 3  dB"));
    a.ok("script", json!({"song": s, "name": "quiet all"}));
    assert_eq!(now().tracks[1].gain_db, -10.0);
    assert!(a.no("script", json!({"action": "remove", "name": "Glass bell"})).contains("comes with"));
    assert!(a.no("script", json!({"action": "save", "name": "../x", "text": ""})).contains("Name a script"));
    a.ok("script", json!({"action": "remove", "name": "Quiet all"}));

    // The description of an export in a form of one's own.
    a.ok("script", json!({"action": "save", "name": "Short", "text": "return `{args.name} at {args.tempo}`"}));
    a.ok("export", json!({"song": s, "path": dir.join("d.wav"), "shape": "Short"}));
    let t = std::fs::read_to_string(dir.join("d.json")).unwrap();
    assert!(t.starts_with("Made at 120"), "{t}");

    // Where the user wants to be asked, a script makes a proposal like anything else.
    a.ok("song_change", json!({"song": s, "ask_first": true}));
    let before = now();
    a.ok("script", json!({"song": s, "text": "kanade.track_change{track = 'Voice 2', mute = true}"}));
    assert!(now() == before && studio.proposals(id)[0].changes.len() == 1);
    // The user's own scripts act at once.
    studio.run_script(&Author::User, Some(id), "Mine", "kanade.track_change{track = 'Voice 3', mute = true}", &Given::default()).unwrap();
    assert!(now().tracks[3].mute);
    assert_eq!(studio.workspace.songs().len(), 1);
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_library_works() {
    let (channel, dir, studio) = setup("library");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Library");
    // Scripts reach every tool there is.
    let list = a.ask("tools/list", json!({}));
    let mut tools: Vec<String> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect();
    let mut names: Vec<String> = Server::NAMES.iter().map(|n| n.to_string()).collect();
    tools.sort();
    names.sort();
    assert_eq!(tools, names);

    let s = song(&mut a, json!({"name": "Library", "bpm": 100, "key": "A minor"}));
    let mut run = |name: &str, args: serde_json::Value| a.ok("script", json!({"song": s, "name": name, "args": args, "files": name.starts_with("Export")}));
    run("Plucked string", json!({"name": "Harp"}));
    run("Glass bell", json!({}));
    let p = || studio.song(s as _).unwrap().project();
    assert!(p().tracks.iter().filter(|t| matches!(t.instrument().map(|i| &**i), Some(Instrument::Patch(_)))).count() == 2);
    run("Even rhythm", json!({"track": "Bell", "note": "A5", "bars": 2}));
    assert_eq!(p().patterns[0].notes.len(), 5);
    studio.edit(s as _, &Author::User, "Chords", |p| {
        let t = p.tracks[1].id;
        let q = p.add_pattern("Chords", 8.0);
        for (i, k) in [57, 60, 64, 53, 57, 60].into_iter().enumerate() { p.pattern_mut(q)?.notes.push(kanade_core::Note::new((i / 3 * 4) as f64, 4.0, k, 90)) }
        p.add_clip(t, 0.0, 8.0, kanade_core::Content::Pattern { pattern: q })
    }).unwrap();
    run("Broken chords", json!({"pattern": "Chords", "way": "both"}));
    let keys: Vec<u8> = p().patterns[1].notes.iter().map(|n| n.pitch).collect();
    assert_eq!(keys[..6], [57, 60, 64, 60, 57, 60]);
    run("Repeat in the distance", json!({"track": "Harp"}));
    run("Swell", json!({"track": "Harp", "to": 8}));
    run("Moving filter", json!({"track": "Bell"}));
    assert_eq!(p().automation.len(), 1);
    run("Export in several keys", json!({"path": dir.join("k.wav"), "steps": "0 -3"}));
    assert!(dir.join("k +0.wav").is_file() && dir.join("k -3.wav").is_file());
    let sound = read(&dir.join("k +0.wav"));
    assert!(sound[0].iter().any(|x| x.abs() > 0.05) && sound[0].iter().all(|x| x.abs() < 1.0));
    // It put the keys back, and what it says about itself is true.
    assert_eq!(p().patterns[1].notes[0].pitch, 57);
    assert!(studio.scripts().iter().all(|x| x.built_in && !x.about.is_empty()));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scripts_share_code_and_know_how_a_song_is_built() {
    let (channel, dir, studio) = setup("scripts-share");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Sharing");
    let s = song(&mut a, json!({"name": "Shared"}));
    let save = |a: &mut Agent, name: &str, text: &str| a.ok("script", json!({"action": "save", "name": name, "text": text}));
    save(&mut a, "Helpers", "local n = 0\nreturn { count = function() n += 1 return n end, lead = function(name) return kanade.track_add{name = name, kind = 'synth'} end }");
    save(&mut a, "Round", "return kanade.use('Trip')");
    save(&mut a, "Trip", "return kanade.use('Round')");
    save(&mut a, "Nothing", "local x = 1");
    // It is run once, however often it is asked for, and has the same tools.
    let t = a.ok("script", json!({"song": s, "text": "local h = kanade.use('helpers')\nh.count()\nh.lead('From afar')\nreturn kanade.use('Helpers').count()"}));
    assert!(t.contains('2'), "{t}");
    assert!(a.ok("song_read", json!({"song": s})).contains("From afar"));
    assert!(a.no("script", json!({"song": s, "text": "kanade.use('Round')"})).contains("uses itself"));
    assert!(a.no("script", json!({"song": s, "text": "kanade.use('Nothing')"})).contains("returns nothing"));
    assert!(a.no("script", json!({"song": s, "text": "kanade.use('Nobody')"})).contains("There are: "));

    // One of everything is in the example, so everything is told.
    let p = kanade_studio::shape::example().unwrap();
    kanade_core::file::valid(&p).unwrap();
    let t = a.ok("script", json!({"action": "data"}));
    for x in ["beats_per_bar: 4", "low_velocity", "threshold_db", "vibrato", "swell?: [[0,-9],[4,0]]", "next_id", "loop_range: [0,4]", "type \"reverb\" {", "bend?: {"] { assert!(t.contains(x), "{x} is missing in\n{t}") }
    for (k, v) in serde_json::to_value(&p).unwrap().as_object().unwrap() { assert!(t.contains(&format!("\n  {k}: ")), "{k}: {v}") }
    assert!(t.len() < 7000, "{} characters", t.len());
    println!("{t}");
    let t = a.ok("script", json!({"action": "data", "song": s}));
    assert!(t.contains("\"Shared\"") && !t.contains("low_velocity"), "{t}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_script_can_be_a_file() {
    let (channel, dir, studio) = setup("script-file");
    kanade_studio::serve::start(studio, channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Files");
    let s = song(&mut a, json!({"name": "From a file"}));
    let path = dir.join("Two tracks.luau");
    std::fs::write(&path, "-- @many = 2  How many\nfor i = 1, args.many do kanade.track_add{ name = 'T' .. i, kind = 'synth' } end return args.many").unwrap();
    assert!(a.ok("script", json!({"song": s, "path": path, "args": {"many": 3}})).contains('3'));
    assert!(a.ok("song_read", json!({"song": s})).contains("T3"));
    assert!(a.no("script", json!({"song": s, "path": path, "text": "return 1"})).contains("not both"));
    // One script cannot start another, so none reaches a file this way.
    assert!(a.no("script", json!({"song": s, "text": format!("kanade.script{{ path = [[{}]] }}", path.display())})).contains("cannot start another"));
}
