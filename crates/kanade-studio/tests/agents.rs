//! Two agents on one Kanade, through the same kind of channel real ones use.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};
use kanade_studio::{Studio, serve};
use serde_json::{Value, json};

struct Agent {
    stream: BufReader<Stream>,
    id: u64,
}

impl Agent {
    fn new(channel: &str, name: &str) -> Self {
        let s = Stream::connect(channel.to_ns_name::<GenericNamespaced>().unwrap()).unwrap();
        let mut a = Self { stream: BufReader::new(s), id: 0 };
        let hello = a.ask("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": name, "version": "1"}}));
        assert!(hello["result"]["instructions"].as_str().unwrap().contains("Kanade"));
        writeln!(a.stream.get_mut(), "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
        a
    }
    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        writeln!(self.stream.get_mut(), "{}", json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params})).unwrap();
        loop {
            let mut line = String::new();
            assert!(self.stream.read_line(&mut line).unwrap() > 0, "the connection was closed");
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == self.id {
                return v;
            }
        }
    }
    fn raw(&mut self, tool: &str, args: Value) -> (bool, String, Value) {
        let r = self.ask("tools/call", json!({"name": tool, "arguments": args}));
        assert!(r["error"].is_null(), "{tool}: {r}");
        let r = r["result"].clone();
        (r["isError"] != true, r["content"][0]["text"].as_str().unwrap().to_owned(), r)
    }
    fn ok(&mut self, tool: &str, args: Value) -> String {
        let (ok, text, _) = self.raw(tool, args);
        assert!(ok, "{tool}: {text}");
        text
    }
    fn no(&mut self, tool: &str, args: Value) -> String {
        let (ok, text, _) = self.raw(tool, args);
        assert!(!ok, "{tool} should refuse, but said: {text}");
        text
    }
}

fn setup(name: &str) -> (String, PathBuf, std::sync::Arc<Studio>) {
    // No sound is played and no microphone opened.
    static SILENT: std::sync::Once = std::sync::Once::new();
    SILENT.call_once(|| unsafe { std::env::set_var("KANADE_SILENT", "1") });
    let id = format!("kanade-test-{name}-{}", std::process::id());
    let dir = std::env::temp_dir().join(&id);
    std::fs::create_dir_all(&dir).unwrap();
    let studio = Studio::new(&dir);
    (id, dir, studio)
}

fn compose(a: &mut Agent, name: &str, dir: &std::path::Path) -> u64 {
    let text = a.ok("song_create", json!({"name": name, "bpm": 120, "key": "D minor"}));
    let song: u64 = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    a.ok("instrument_add", json!({"song": song, "name": "Lead", "kind": "synth", "settings": {"wave": "triangle", "amp": {"release": 0.2}}, "gain_db": -6}));
    a.ok("instrument_add", json!({"song": song, "name": "Bass", "kind": "synth", "settings": {"wave": "sine"}}));
    let t = a.ok("pattern_write", json!({"song": song, "pattern": "Verse", "parts": [
        {"instrument": "Lead", "melody": "D5:1.5 E5:.5 F5:2 | A5@110 G5:1 r"},
        {"instrument": "Bass", "melody": "[D3 A3]:4 | C3:4"}]}));
    assert!(t.contains("8 beats"), "{t}");
    a.ok("clips_place", json!({"song": song, "clips": [{"track": "Song", "pattern": "Verse", "start": 0}, {"track": "Song", "pattern": "Verse", "start": 8}]}));
    a.ok("mixer_change", json!({"song": song, "track": "Hall"}));
    a.ok("effect_add", json!({"song": song, "track": "Hall", "effect": "reverb", "settings": {"size": 1.5}}));
    a.ok("mixer_change", json!({"song": song, "track": "Lead", "sends": [{"to": "Hall", "gain_db": -12}]}));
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
        let free = ["songs_list", "song_create", "song_open", "plugins_list", "sounds_find", "settings"].contains(&t["name"].as_str().unwrap());
        assert!(free || t["inputSchema"]["required"].as_array().unwrap().contains(&json!("song")), "{} names its song", t["name"]);
    }
    println!("{} tools, {} characters", list.len(), tools["result"].to_string().len());

    let song = compose(&mut a, "Umi", &dir);
    let read = a.ok("pattern_read", json!({"song": song, "pattern": "Verse"}));
    assert!(read.contains("Lead: D5:1.5@90 E5:0.5@90 F5:2@90 | A5@110") && read.contains("[D3 A3]:4"), "{read}");
    // What is read can be written back unchanged.
    let line = read.lines().find_map(|l| l.strip_prefix("Lead: ")).unwrap().to_owned();
    a.ok("pattern_write", json!({"song": song, "pattern": "Verse", "parts": [{"instrument": "lead", "melody": line}]}));
    assert_eq!(a.ok("pattern_read", json!({"song": song, "pattern": "Verse"})), read);

    let h = a.ok("harmony", json!({"song": song, "pattern": "Verse"}));
    assert!(h.contains("D minor") && h.contains("0 Dm"), "{h}");
    let (_, text, whole) = a.raw("listen", json!({"song": song, "from": 0, "to": 8}));
    assert!(text.contains("Lead: -") && whole["content"][1]["mimeType"] == "image/png", "{text}");

    a.ok("pattern_shape", json!({"song": song, "pattern": "Verse", "copy_as": "Verse high", "instrument": "Lead", "transpose": 12, "humanize": 0.3}));
    a.ok("automation_set", json!({"song": song, "what": "mixer_gain", "of": "Lead", "points": [[0, -20], [8, 0]]}));
    let read = a.ok("song_read", json!({"song": song}));
    assert!(read.contains("Verse high") && read.contains("0:-20 8:0"), "{read}");
    println!("{read}\n{h}\n{text}");

    let t = a.ok("pattern_write", json!({"song": song, "pattern": "Slip", "parts": [{"instrument": "Lead", "melody": "D5:1 E5 F5 | G5:4"}]}));
    assert!(t.contains("CHECK") && t.contains("beat 3"), "{t}");
    // Mistakes are explained, and change nothing.
    let before = studio.workspace.songs()[0].lock().revision();
    assert!(a.no("mixer_change", json!({"song": song, "track": "Hall", "output": "Hall"})).contains("circle"));
    assert!(a.no("effect_add", json!({"song": song, "track": "Hall", "effect": "reverb", "settings": {"sizes": 3}})).contains("predelay_ms"));
    assert!(a.no("instrument_change", json!({"song": song, "instrument": "Flute"})).contains("[") );
    assert!(a.no("pattern_write", json!({"song": song, "pattern": "Verse", "parts": [{"instrument": "Lead", "melody": "D5 H7"}]})).contains("H7"));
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
    assert!(a.ok("compose", json!({"song": song, "want": "for_melody", "pattern": "Verse", "instrument": "Lead"})).contains("Dm"));
    a.ok("pattern_write", json!({"song": song, "pattern": "Chords", "parts": [{"instrument": "Bass", "chords": "Dm Bb F C", "style": "broken"}, {"instrument": "Lead", "melody": "D5:4 F#5:4 A5:4 G5:4"}]}));
    assert!(a.ok("compose", json!({"song": song, "want": "look_over", "pattern": "Chords"})).contains("F#5 is outside D minor") || a.ok("compose", json!({"song": song, "want": "look_over", "pattern": "Chords"})).contains("Gb5 is outside D minor"));
    // --- a sound on its own, turned into an instrument
    assert!(a.no("record", json!({"song": song, "action": "stop"})).contains("Nothing"));
    a.ok("record", json!({"song": song, "action": "start"}));
    assert!(a.no("record", json!({"song": song, "action": "start"})).contains("already"));
    std::thread::sleep(std::time::Duration::from_millis(900));
    let t = a.ok("record", json!({"song": song, "action": "stop"}));
    let file = t.split(" to ").nth(1).unwrap().to_owned();
    assert!(file.ends_with("take 1.wav") && !t.contains("clip"), "{t}");
    let t = a.ok("instrument_add", json!({"song": song, "name": "Hum", "kind": "sampler", "path": file}));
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
    // The song goes on with the new block size.
    std::thread::sleep(std::time::Duration::from_millis(300));
    a.ok("playback", json!({"song": song, "action": "play"}));
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(a.ok("playback", json!({"song": song, "action": "status"})).contains("Playing"));
    let _ = std::fs::remove_dir_all(&dir);
}
