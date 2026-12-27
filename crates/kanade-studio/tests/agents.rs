//! Two agents on one Kanade, through the same kind of channel real ones use.

mod common;

use common::*;
use kanade_studio::serve;
use serde_json::{Value, json};

fn compose(a: &mut Agent, name: &str, dir: &std::path::Path) -> u64 {
    let text = a.ok("song_create", json!({"name": name, "bpm": 120, "key": "D minor"}));
    let song: u64 = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    a.ok("track_add", json!({"song": song, "name": "Lead", "kind": "synth", "settings": {"wave": "triangle", "amp": {"release": 0.2}}, "gain_db": -6}));
    a.ok("track_add", json!({"song": song, "name": "Bass", "kind": "synth", "settings": {"wave": "sine"}}));
    let t = a.ok("pattern_write", json!({"song": song, "parts": [
        {"pattern": "Verse", "track": "Lead", "at": [0, 8], "melody": "D5:1.5 E5:.5 F5:2 | A5@110 G5:1 r"},
        {"pattern": "Verse low", "track": "Bass", "melody": "[D3 A3]:4 | C3:4"}]}));
    assert!(t.contains("8 beats") && t.contains("on Lead at 0, 8") && t.contains("on Bass at 0"), "{t}");
    a.ok("clips_place", json!({"song": song, "clips": [{"track": "Bass", "pattern": "Verse low", "start": 8}]}));
    a.ok("track_add", json!({"song": song, "name": "Hall", "kind": "shared"}));
    a.ok("effect_add", json!({"song": song, "track": "Hall", "effect": "reverb", "settings": {"size": 1.5}}));
    a.ok("track_change", json!({"song": song, "track": "Lead", "sends": [{"to": "Hall", "gain_db": -12}]}));
    a.ok("effect_add", json!({"song": song, "track": "Master", "effect": "limiter"}));
    let file = dir.join(format!("{name}.ogg"));
    let t = a.ok("export", json!({"song": song, "path": file, "loudness": -16, "seamless_loop": true, "stems": true}));
    assert!(t.contains("(8 s") && t.contains("Loudness -16.0") && t.contains("Lead, Bass, Hall"), "{t}");
    song
}

#[test]
fn two_agents_work_on_two_songs_at_once() {
    let (channel, dir, studio) = setup("two");
    let agents = serve::start(studio.clone(), channel.clone()).unwrap();
    assert!(serve::start(studio.clone(), channel.clone()).is_err(), "only one Kanade answers");
    let songs: Vec<u64> = std::thread::scope(|s| {
        let work: Vec<_> = ["Asa", "Yoru"].map(|n| { let (c, d) = (&channel, &dir); s.spawn(move || compose(&mut Agent::new(c, n), n, d)) }).into_iter().collect();
        work.into_iter().map(|w| w.join().unwrap()).collect()
    });
    assert_ne!(songs[0], songs[1]);
    let mut a = Agent::new(&channel, "Reader");
    assert!(agents.names().contains(&"Reader".to_owned()) || { std::thread::sleep(std::time::Duration::from_millis(200)); agents.names().contains(&"Reader".to_owned()) });
    for (song, name) in songs.iter().zip(["Asa", "Yoru"]) {
        let h = a.ok("history", json!({"song": song, "action": "list"}));
        assert!(h.lines().all(|l| l.ends_with(&format!("({name})"))), "{h}");
        assert!(a.ok("song_read", json!({"song": song})).contains(&format!("\"{name}\"")));
    }
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_agent_gets_through_a_whole_song() {
    let (channel, dir, studio) = setup("one");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let tools = a.ask("tools/list", json!({}));
    let list = tools["result"]["tools"].as_array().unwrap();
    for t in list {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        let free = ["songs_list", "user_focus", "song_create", "song_open", "plugins_list", "sounds_find", "settings", "collection", "collection_change", "collection_export", "check", "jobs", "script", "sound_try", "patch_look", "sound_keep", "extensions", "models", "instruments"].contains(&t["name"].as_str().unwrap());
        assert!(free || t["inputSchema"]["required"].as_array().unwrap().contains(&json!("song")), "{} names its song", t["name"]);
    }
    println!("{} tools, {} characters", list.len(), tools["result"].to_string().len());

    let song = compose(&mut a, "Umi", &dir);
    // A slip in the name of an argument is told, also deep inside.
    assert!(a.no("track_change", json!({"song": song, "track": "Lead", "volume": -3})).contains("no \"volume\" here. There are: "));
    assert!(a.no("clips_place", json!({"song": song, "clips": [{"track": "Lead", "pattern": "Verse", "begin": 0}]})).contains("no \"begin\""));
    let read = a.ok("pattern_read", json!({"song": song, "pattern": "Verse"}));
    assert!(read.contains("\nD5:1.5@90 E5:0.5@90 F5:2@90 | A5@110"), "{read}");
    // What is read can be written back unchanged.
    let line = read.lines().nth(1).unwrap().to_owned();
    a.ok("pattern_write", json!({"song": song, "parts": [{"pattern": "verse", "melody": line}]}));
    assert_eq!(a.ok("pattern_read", json!({"song": song, "pattern": "Verse"})), read);

    let h = a.ok("harmony", json!({"song": song, "pattern": "Verse"}));
    assert!(h.contains("D minor") && h.contains("0 Dm"), "{h}");
    assert!(a.ok("harmony", json!({"song": song, "without": ["Lead"]})).contains("0 D5"), "only the bass is left");
    let (_, text, whole) = a.raw("listen", json!({"song": song, "from": 0, "to": 8}));
    assert!(text.contains("Lead: -") && whole["content"][1]["mimeType"] == "image/png", "{text}");

    a.ok("pattern_shape", json!({"song": song, "pattern": "Verse", "copy_as": "Verse high", "transpose": 12, "humanize": 0.3}));
    a.ok("automation_set", json!({"song": song, "what": "track_gain", "of": "Lead", "points": [[0, -20], [8, 0]]}));
    let read = a.ok("song_read", json!({"song": song}));
    assert!(read.contains("Verse high") && read.contains("0:-20 8:0"), "{read}");
    println!("{read}\n{h}\n{text}");

    let t = a.ok("pattern_write", json!({"song": song, "parts": [{"pattern": "Slip", "melody": "D5:1 E5 F5 | G5:4"}]}));
    assert!(t.contains("CHECK") && t.contains("beat 3") && t.contains("not placed"), "{t}");
    // Mistakes are explained, and change nothing.
    let before = studio.workspace.songs()[0].lock().revision();
    assert!(a.no("track_change", json!({"song": song, "track": "Hall", "output": "Hall"})).contains("circle"));
    assert!(a.no("effect_add", json!({"song": song, "track": "Hall", "effect": "reverb", "settings": {"sizes": 3}})).contains("predelay_ms"));
    assert!(a.no("track_change", json!({"song": song, "track": "Flute"})).contains("[") );
    assert!(a.no("track_change", json!({"song": song, "track": "Bass", "output": "Lead"})).contains("not a shared track"));
    assert!(a.no("clips_place", json!({"song": song, "clips": [{"track": "Hall", "pattern": "Verse", "start": 0}]})).contains("only collects"));
    assert!(a.no("pattern_write", json!({"song": song, "parts": [{"pattern": "X", "melody": "D5"}, {"pattern": "X", "melody": "D3"}]})).contains("Two parts"));
    assert!(a.no("pattern_write", json!({"song": song, "parts": [{"pattern": "Verse", "melody": "D5 H7"}]})).contains("H7"));
    assert!(a.no("song_read", json!({"song": 99})).contains("99"));
    assert!(a.no("export", json!({"song": song, "path": dir.join("Umi.ogg")})).contains("exists"));
    assert!(a.no("song_close", json!({"song": song})).contains("unsaved"));
    assert_eq!(studio.workspace.songs()[0].lock().revision(), before);

    let file = dir.join("Umi.kanade");
    a.ok("song_save", json!({"song": song, "path": file, "pack": true}));
    a.ok("midi_export", json!({"song": song, "path": dir.join("Umi.mid")}));
    a.ok("history", json!({"song": song, "action": "undo", "steps": 3}));
    assert!(!a.ok("song_read", json!({"song": song})).contains("Verse high"));
    a.ok("history", json!({"song": song, "action": "redo", "steps": 3}));
    a.ok("song_close", json!({"song": song, "discard": true}));
    assert!(a.ok("song_open", json!({"path": file})).contains("Verse high"));
    let second = a.ok("song_create", json!({"name": "From MIDI"}));
    let second: u64 = second.split_whitespace().nth(1).unwrap().parse().unwrap();
    assert!(a.ok("midi_import", json!({"song": second, "path": dir.join("Umi.mid")})).contains("2 parts"));
    // Unsaved work is copied, and can be found again.
    studio.keep_copies();
    assert!(std::fs::read_dir(dir.join("recovery")).unwrap().count() == 1);
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_agent_records_and_gets_help_with_composing() {
    let (id, dir, studio) = setup("record");
    assert!(std::env::var_os("KANADE_SILENT").is_some());
    let _agents = serve::start(studio.clone(), id.clone()).unwrap();
    let mut a = Agent::new(&id, "Recorder");
    let song = compose(&mut a, "Takes", &dir);
    // --- help
    let t = a.ok("compose", json!({"song": song, "want": "rows", "mood": "heroic"}));
    assert!(t.contains("Dm Bb F C"), "{t}");
    assert!(a.no("compose", json!({"song": song, "want": "rows", "mood": "sleepy"})).contains("Battle"));
    assert!(a.ok("compose", json!({"song": song, "want": "next", "chords": "Dm A"})).contains("Dm: comes home"));
    assert!(a.ok("compose", json!({"song": song, "want": "for_melody", "pattern": "Verse", "track": "Lead"})).contains("Dm"));
    a.ok("pattern_write", json!({"song": song, "parts": [{"pattern": "Chords", "chords": "Dm Bb F C", "style": "broken"}, {"pattern": "Chords", "add": true, "melody": "D5:4 F#5:4 A5:4 G5:4"}]}));
    assert!(a.ok("compose", json!({"song": song, "want": "look_over", "pattern": "Chords"})).contains("F#5 is outside D minor") || a.ok("compose", json!({"song": song, "want": "look_over", "pattern": "Chords"})).contains("Gb5 is outside D minor"));
    // --- a sound on its own, turned into an instrument
    assert!(a.no("record", json!({"song": song, "action": "stop"})).contains("Nothing"));
    a.ok("record", json!({"song": song, "action": "start"}));
    assert!(a.no("record", json!({"song": song, "action": "start"})).contains("already"));
    std::thread::sleep(std::time::Duration::from_millis(900));
    let t = a.ok("record", json!({"song": song, "action": "stop"}));
    let file = t.split(" to ").nth(1).unwrap().to_owned();
    assert!(file.ends_with("take 1.wav") && !t.contains("clip"), "{t}");
    let t = a.ok("track_add", json!({"song": song, "name": "Hum", "kind": "sampler", "path": file}));
    assert!(t.contains("Sounds like A4"), "{t}");
    // --- together with the song, from beat 4
    a.ok("record", json!({"song": song, "action": "start", "from": 4}));
    assert!(a.no("playback", json!({"song": song, "action": "stop"})).contains("recording"));
    std::thread::sleep(std::time::Duration::from_millis(1200));
    let t = a.ok("record", json!({"song": song, "action": "stop"}));
    assert!(t.contains("placed as clip"), "{t}");
    let p = studio.song(song as u32).unwrap().project();
    let c = p.clips.iter().find(|c| matches!(c.content, kanade_core::Content::Audio { .. })).unwrap();
    // It begins with the song or a moment later, and is about as long as was waited.
    assert!((4.0..4.3).contains(&c.start) && (1.4..3.2).contains(&c.length), "{} for {}", c.start, c.length);
    assert_eq!(p.track(c.track).unwrap().name, "Recording");
    // --- the rest a person can do
    a.ok("playback", json!({"song": song, "action": "play", "pattern": "Verse"}));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(studio.live(song as u32).unwrap().status().alone.is_some());
    a.ok("playback", json!({"song": song, "action": "stop"}));
    a.ok("show", json!({"song": song, "panel": "piano_roll", "pattern": "Verse"}));
    assert!(a.ok("settings", json!({"theme": "night sea", "block": 512})).contains("theme: Night sea"));
    assert!(a.no("settings", json!({"output": "Nowhere"})).contains("There are"));
    assert!(a.ok("settings", json!({})).contains("samples per second while listening: 48000"));
    assert!(a.ok("settings", json!({"rate": 0})).contains("listening: the sound card's own"));
    assert!(a.no("settings", json!({"rate": 12345})).contains("48000"));
    // The song goes on with the new block size.
    std::thread::sleep(std::time::Duration::from_millis(300));
    a.ok("playback", json!({"song": song, "action": "play"}));
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(a.ok("playback", json!({"song": song, "action": "status"})).contains("Playing"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_agent_cuts_sounds_and_answers_comments() {
    let (id, dir, studio) = setup("notes");
    let _agents = serve::start(studio.clone(), id.clone()).unwrap();
    let mut a = Agent::new(&id, "Editor");
    let song = compose(&mut a, "Pieces", &dir);
    let sound = dir.join("loop.wav");
    kanade_export::write(&sound, &[vec![0.2; 48000 * 4], vec![0.2; 48000 * 4]], 48000, kanade_export::Format::Wav { bits: 24 }, false).unwrap();
    // --- a sample is cut, its pieces change places, one runs backwards and one gets an echo
    assert!(a.no("clips_place", json!({"song": song, "clips": [{"track": "Lead", "audio": sound, "start": 0}]})).contains("track of their own"));
    a.ok("clips_place", json!({"song": song, "clips": [{"track": "Loops", "audio": sound, "start": 0}, {"track": "Loops", "audio": sound, "start": 12, "length": 2}]}));
    let clips = || { let p = studio.song(song as u32).unwrap().project(); let t = p.tracks.iter().find(|t| t.name == "Loops").unwrap().id; let mut c: Vec<_> = p.clips.iter().filter(|c| c.track == t).cloned().collect(); c.sort_by(|a, b| a.start.total_cmp(&b.start)); c };
    let whole = clips()[0].id;
    assert!(a.no("clips_change", json!({"song": song, "clips": [whole], "cut_at": [20]})).contains("beat 20"));
    let t = a.ok("clips_change", json!({"song": song, "clips": [whole], "cut_at": [2, 5]}));
    assert!(t.contains("0 to 2") && t.contains("2 to 5") && t.contains("5 to 8"), "{t}");
    let c = clips();
    a.ok("clips_change", json!({"song": song, "clips": [c[1].id], "move_by": 6, "reverse": true}));
    a.ok("clips_change", json!({"song": song, "clips": [c[2].id], "begin_at": 6}));
    a.ok("effect_add", json!({"song": song, "clip": c[0].id, "effect": "delay"}));
    assert!(a.no("effect_add", json!({"song": song, "clip": 0, "effect": "delay"})).contains("0"));
    let read = a.ok("song_read", json!({"song": song}));
    assert!(read.contains("8 to 11: loop.wav backwards skipping 2") && read.contains("6 to 8: loop.wav skipping 6") && read.contains("delay"), "{read}");
    assert!(a.ok("listen", json!({"song": song, "no_picture": true})).contains("Loops: -"));
    // --- the user leaves a remark on two bars of the lead, and one in the piano roll
    use kanade_core::{Author, Spot};
    let (lead, verse) = { let p = studio.song(song as u32).unwrap().project(); (p.tracks.iter().find(|t| t.name == "Lead").unwrap().id, p.patterns[0].id) };
    let id = studio.edit(song as u32, &Author::User, "Comment", |p| {
        let id = p.add_comment(Spot { tracks: vec![lead], pattern: None, from: 8.0, to: 12.0, keys: None })?;
        p.answer(id, &Author::User, "Too harsh here")?;
        let roll = p.add_comment(Spot { tracks: vec![], pattern: Some(verse), from: 0.0, to: 2.0, keys: Some((70, 80)) })?;
        p.answer(roll, &Author::User, "Longer notes?")?;
        Ok(id)
    }).unwrap();
    assert!(a.ok("song_read", json!({"song": song})).contains("Too harsh here"));
    let t = a.ok("comments_read", json!({"song": song}));
    assert!(t.contains("beats 8 to 12") && t.contains("User: Too harsh here") && t.contains("notes of Lead there (note, beat, length): D5 8 1.5") && t.contains("notes of Verse there (note, beat, length): D5 0 1.5, E5 1.5 0.5"), "{t}");
    let t = a.ok("comment_write", json!({"song": song, "comment": id, "text": "I made it 3 dB softer"}));
    assert!(t.contains("Editor: I made it 3 dB softer") && !t.contains("DONE"), "{t}");
    a.ok("comment_write", json!({"song": song, "comment": id, "done": true}));
    assert!(!a.ok("comments_read", json!({"song": song})).contains("harsh") && a.ok("comments_read", json!({"song": song, "all": true})).contains("(DONE)"));
    assert!(a.ok("comment_write", json!({"song": song, "tracks": ["Bass"], "from": 4, "to": 8, "keys": ["C4", "C3"], "text": "Is this meant to clash?"})).contains("keys C3 to C4"));
    assert!(a.no("comment_write", json!({"song": song, "from": 4, "to": 4, "text": "?"})).contains("after"));
    a.ok("show", json!({"song": song, "panel": "comments", "comment": id}));
    let file = dir.join("Pieces.kanade");
    a.ok("song_save", json!({"song": song, "path": file}));
    let kept = kanade_core::file::load(&file, &dir).unwrap();
    assert_eq!(kept.comments, studio.song(song as u32).unwrap().project().comments);
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn layers_add_up_to_the_song_and_loop_exactly() {
    let (channel, dir, studio) = setup("layers");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Layers");
    let text = a.ok("song_create", json!({"name": "Umi", "bpm": 97, "key": "D minor"}));
    let song: u64 = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    for (name, layer) in [("Lead", "Melody"), ("Bass", "Low"), ("Drone", "")] {
        a.ok("track_add", json!({"song": song, "name": name, "kind": "synth", "settings": {"wave": "sine", "amp": {"release": 0.6}}, "gain_db": -9, "layer": layer}));
    }
    a.ok("pattern_write", json!({"song": song, "parts": [
        {"pattern": "L", "track": "Lead", "melody": "D5:1.5 E5:.5 F5:2 | A5 G5:1 D5"},
        {"pattern": "B", "track": "Bass", "melody": "D3:4 | C3:4"}, {"pattern": "D", "track": "Drone", "melody": "A3:8"}]}));
    a.ok("track_add", json!({"song": song, "name": "Hall", "kind": "shared"}));
    a.ok("effect_add", json!({"song": song, "track": "Hall", "effect": "reverb", "settings": {"size": 1.5}}));
    for t in ["Lead", "Bass"] { a.ok("track_change", json!({"song": song, "track": t, "sends": [{"to": "Hall", "gain_db": -6}]})); }
    let t = a.ok("layer_change", json!({"song": song, "layer": "low", "gain_db": -4, "needed": true}));
    assert!(t.contains("Low holds Bass"), "{t}");
    assert!(a.no("layer_change", json!({"song": song, "layer": "Low", "tracks": ["Hall"]})).contains("shared"));
    a.ok("song_change", json!({"song": song, "markers": [{"beat": 0, "name": "A"}, {"beat": 4, "name": "B"}]}));

    let file = dir.join("loop.wav");
    a.ok("export", json!({"song": song, "path": file, "bits": 32, "echo": "over_start", "layers": true, "description": true, "tags": ["calm"], "save_as": "Loops"}));
    let body = (8.0 * 60.0 / 97.0 * 48000.0f64).round() as usize;
    let (mix, parts) = (read(&file), ["Melody", "Low", "Rest"].map(|n| read(&dir.join(format!("loop - {n}.wav")))));
    for x in parts.iter().chain([&mix]) { assert_eq!([x[0].len(), x[1].len()], [body; 2], "exactly eight beats") }
    let worst = (0..body).flat_map(|i| [0, 1].map(|s| (mix[s][i] - parts.iter().map(|p| p[s][i]).sum::<f32>()).abs())).fold(0.0, f32::max);
    assert!(worst < 1e-4, "the layers together are the song: {worst}");
    // From the end back to the beginning, the wave goes on as smoothly as elsewhere.
    let step = |x: &[f32], i: usize| (x[(i + 1) % body] - x[i]).abs();
    let usual = (0..body - 1).map(|i| step(&mix[0], i)).fold(0.0, f32::max);
    assert!(step(&mix[0], body - 1) <= usual, "{} at the seam, {usual} elsewhere", step(&mix[0], body - 1));
    let d: Value = serde_json::from_slice(&std::fs::read(dir.join("loop.json")).unwrap()).unwrap();
    assert_eq!((d["samples"].as_u64(), d["bars"].as_f64(), d["tags"][0].as_str(), d["sections"][1]["bar"].as_f64()), (Some(body as u64), Some(2.0), Some("calm"), Some(2.0)), "{d:#}");
    assert!(d["files"].as_array().unwrap().iter().any(|f| f["name"] == "Low" && f["needed"] == true && f["holds"] == "layer"));

    // The echo beside the loop, with everything as the recipe says otherwise.
    assert!(a.no("export", json!({"song": song, "recipe": "loops"})).contains("exists"));
    let t = a.ok("export", json!({"song": song, "recipe": "Loops", "path": dir.join("cut.wav"), "echo": "own_file"}));
    assert!(t.contains("Echoes: Umi, Melody, Low"), "{t}");
    let (cut, echo) = (read(&dir.join("cut.wav")), read(&dir.join("cut (echo).wav")));
    let fold: f32 = (0..body).map(|i| (cut[0][i] + echo[0].get(i).unwrap_or(&0.0) - mix[0][i]).abs()).fold(0.0, f32::max);
    assert!(cut[0].len() == body && fold < 1e-4, "the echo laid over the start is the loop: {fold}");
    a.ok("song_change", json!({"song": song, "remove_recipe": "loops"}));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scenes_change_the_layers() {
    let (channel, dir, studio) = setup("scenes");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Scenes");
    let s = song(&mut a, json!({"name": "Tide", "bpm": 120}));
    assert!(a.no("scene_change", json!({"song": s, "scene": "Calm"})).contains("layers first"));
    for (n, l, note) in [("High", "Melody", "A5:8"), ("Deep", "Low", "A2:8")] {
        a.ok("track_add", json!({"song": s, "name": n, "kind": "synth", "settings": {"wave": "sine", "blend": 0, "voices": 1, "cutoff_hz": 18000, "filter_octaves": 0, "amp": {"attack": 0.0, "decay": 0.01, "sustain": 1.0, "release": 0.01}}, "layer": l}));
        a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": n, "track": n, "melody": note}]}));
    }
    assert!(a.ok("scene_change", json!({"song": s, "scene": "Calm", "play": ["Low"]})).contains("plays Low"));
    a.ok("scene_change", json!({"song": s, "scene": "Full", "play": ["Low", "Melody"], "levels": [{"layer": "Low", "gain_db": -6}]}));
    let t = a.ok("scene_run", json!({"song": s, "run": "Show", "passages": [{"scene": "Calm", "bars": 3}, {"scene": "Full", "beats": 8, "fade": 4}, {"scene": "Calm", "seconds": 4}]}));
    assert!(t.contains("3 passages and lasts 7 bars, about 14 s"), "{t}");
    let t = a.ok("song_read", json!({"song": s}));
    assert!(t.contains("Full: Melody, Low -6 dB") && t.contains("Calm for 12 beats, then Full for 8 beats (fade 4), then Calm for 8 beats"), "{t}");

    // One file: seven bars of a song that has two.
    let file = dir.join("show.wav");
    a.ok("export", json!({"song": s, "path": file, "run": "Show", "bits": 32, "echo": "own_file", "description": true, "save_as": "Show"}));
    let x = read(&file);
    assert_eq!(x[0].len(), 14 * 48000);
    // How much of a pitch there is around a second.
    let of = |x: &[f32], hz: f64, at: f64| { let (mut a, mut b) = (0.0, 0.0); let n = 4800; for i in 0..n { let t = i as f64 / 48000.0; let v = x[(at * 48000.0) as usize + i] as f64; a += v * (t * hz * std::f64::consts::TAU).sin(); b += v * (t * hz * std::f64::consts::TAU).cos(); } (a * a + b * b).sqrt() / n as f64 * 2.0 };
    let high = [3.0, 6.95, 8.5, 11.0].map(|t| of(&x[0], 880.0, t));
    assert!(high[0] < 1e-3 && high[2] > 0.02 && high[1] > high[2] * 0.3 && high[1] < high[2] * 0.7 && high[3] < 1e-3, "{high:?}");
    let low = [3.0, 9.0].map(|t| of(&x[0], 110.0, t));
    assert!((low[1] / low[0] - 0.501).abs() < 0.02, "a quarter of the power: {low:?}");
    let d: Value = serde_json::from_slice(&std::fs::read(dir.join("show.json")).unwrap()).unwrap();
    assert_eq!((d["sections"][1]["name"].as_str(), d["sections"][1]["bar"].as_f64(), d["run"].as_str()), (Some("Full"), Some(4.0), Some("Show")));

    // Live: at once, on the next bar, and as a run.
    let status = |a: &mut Agent| a.ok("playback", json!({"song": s, "action": "status"}));
    a.ok("playback", json!({"song": s, "action": "play", "scene": "Calm"}));
    assert!(status(&mut a).contains("scene Calm"));
    a.ok("playback", json!({"song": s, "action": "play", "scene": "Full", "when": "next_bar", "fade": 1}));
    assert!(status(&mut a).contains("scene Full"));
    a.ok("playback", json!({"song": s, "action": "play", "scene": ""}));
    a.ok("playback", json!({"song": s, "action": "play", "run": "Show"}));
    std::thread::sleep(std::time::Duration::from_millis(300));
    let l = studio.live(s as _).unwrap();
    assert!(l.status().run.is_some_and(|r| r.1 > 0.1 && r.1 < 4.0) && l.status().playing, "{:?}", l.status().run);
    a.ok("playback", json!({"song": s, "action": "stop"}));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(l.status().run.is_none() && l.status().scene.is_none());
    a.ok("scene_change", json!({"song": s, "scene": "Full", "remove": true}));
    assert!(a.ok("song_read", json!({"song": s})).contains("Calm for 12 beats, then Calm for 8 beats"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_agent_builds_sounds_from_nodes() {
    let (channel, dir, studio) = setup("nodes");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let song = compose(&mut a, "Nodes", &dir);
    let found = a.ok("sounds_find", json!({"search": "calm"}));
    assert!(found.contains("KEYS") || found.contains("PADS"), "{found}");
    let name = studio.ready().iter().find(|r| !r.effect && !r.patch.knobs.is_empty()).unwrap().patch.clone();
    let made = a.ok("track_add", json!({"song": song, "name": "Ready", "kind": "ready", "ready": name.name, "settings": {name.knobs[0].name.clone(): name.knobs[0].high}}));
    assert!(made.contains("Knobs:"), "{made}");
    assert!(a.no("track_add", json!({"song": song, "name": "None", "kind": "ready", "ready": "No such sound"})).contains("no ready-made"));

    // From nothing to a sound, with what each node gives.
    let t = a.ok("patch_change", json!({"song": song, "track": "Ready", "begin": "empty", "steps": [
        {"do": "describe", "name": "Bell", "values": {"about": "A small bell", "tags": ["calm"], "voices": 6}},
        {"do": "add", "kind": "noise"},
        {"do": "add", "kind": "envelope", "name": "tick", "values": {"attack": 0.001, "decay": 0.01, "sustain": 0}},
        {"do": "add", "kind": "metal", "name": "bell", "values": {"shape": "bell", "input": "noise * tick", "ring": 2}},
        {"do": "add", "kind": "knob", "name": "bright", "values": {"value": 1500, "low": 200, "high": 9000}},
        {"do": "add", "kind": "filter", "values": {"hz": "bright"}},
        {"do": "connect", "from": "bell", "node": "filter", "socket": "input"},
        {"do": "connect", "from": "filter", "node": "out", "socket": "left"},
        {"do": "connect", "from": "velocity", "node": "out", "socket": "left", "how": "multiply"}]}));
    assert!(t.contains("bright: knob, 1500 (200 to 9000)") && t.contains("out: filter * velocity sounds") && !t.contains("NOT") && !t.contains("NOTHING"), "{t}");
    // What does not fit changes nothing at all.
    let wrong = a.no("patch_change", json!({"song": song, "track": "Ready", "steps": [{"do": "remove", "node": "bright"}, {"do": "connect", "from": "nowhere", "node": "filter", "socket": "hz"}]}));
    assert!(wrong.contains("Step 2") && wrong.contains("nowhere"), "{wrong}");
    let ring = a.no("patch_change", json!({"song": song, "track": "Ready", "steps": [{"do": "set", "node": "bell", "values": {"rings": 2}}]}));
    assert!(ring.contains("rings"), "{ring}");
    let look = a.ok("patch_look", json!({"song": song, "track": "Ready"}));
    assert!(t.ends_with(&look) && look.contains("resonance = 0.2,"), "{look}");
    // Nodes from another sound come along with their wires; a copied track leaves the first one as it was.
    let t = a.ok("track_change", json!({"song": song, "track": "Ready", "copy": true, "rename": "Mine"}));
    assert!(t.contains("Mine"), "{t}");
    let t = a.ok("patch_change", json!({"song": song, "track": "Mine", "steps": [{"do": "copy", "ready": "Nylon guitar", "nodes": ["string", "wood"]}, {"do": "copy", "track": "Ready", "nodes": ["bell"]}]}));
    assert!(t.contains("Copied string, wood") && t.contains("bell as bell2"), "{t}");
    assert_eq!(a.ok("patch_look", json!({"song": song, "track": "Ready"})), look);
    a.ok("track_change", json!({"song": song, "track": "Mine", "remove": true}));
    a.ok("show", json!({"song": song, "hear": "harp"}));
    assert_eq!(studio.view.lock().unwrap().take().unwrap().hear.unwrap().patch.name, "Harp");
    a.ok("sound_try", json!({"song": song, "track": "Ready", "notes": ["A4"]}));
    // The place it is played in.
    let t = a.ok("patch_change", json!({"song": song, "track": "Ready", "steps": [{"do": "describe", "values": {"room": {"amount": 0.3, "seconds": 1.2}}}]}));
    assert!(t.contains("room {amount = 0.3, seconds = 1.2"), "{t}");
    assert!(!a.ok("patch_change", json!({"song": song, "track": "Ready", "steps": [{"do": "set", "node": "out", "values": {"room": 0}}]})).contains("room {"));

    // Kept, found and used again, and taken away.
    a.ok("sound_keep", json!({"song": song, "track": "Ready", "name": "Tea bell"}));
    assert!(a.ok("sounds_find", json!({"search": "small bell"})).contains("Tea bell: A small bell [calm]"));
    a.ok("track_add", json!({"song": song, "name": "Again", "kind": "ready", "ready": "tea bell"}));
    a.ok("sound_keep", json!({"name": "Tea bell", "remove": true}));
    assert!(!a.ok("sounds_find", json!({})).contains("Tea bell"));

    // An effect with an extension, which goes with the song.
    let twice = include_str!("twice.wat");
    assert!(a.ok("extensions", json!({"text": twice})).contains("by 0 to 4, 2 unless given"));
    let e = a.ok("effect_add", json!({"song": song, "track": "Again", "effect": "patch", "patch": {"name": "Louder", "parts": [{"name": "twice", "part": "extension", "extension": "twice", "inputs": {"input": "input"}}], "out": "twice"}}));
    let e: u64 = e.split(['[', ']']).nth(1).unwrap().parse().unwrap();
    // Nodes were once called boxes. What was written then still works.
    let t = a.ok("patch_change", json!({"song": song, "effect": e, "steps": [{"do": "set", "box": "twice", "values": {"by": 3}}]}));
    assert!(t.contains("twice: twice {by = 3") && t.contains("sounds"), "{t}");
    let path = dir.join("nodes.kanade");
    a.ok("song_save", json!({"song": song, "path": path}));
    assert!(a.no("extensions", json!({"remove": "twice"})).contains("used in"));
    a.ok("song_close", json!({"song": song}));
    a.ok("extensions", json!({"remove": "twice"}));
    a.ok("song_open", json!({"path": path}));
    assert!(a.ok("extensions", json!({})).contains("twice (came with a song)"));
}
