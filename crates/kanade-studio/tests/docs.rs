//! What the documentation shows must work.

mod common;
use common::*;
use kanade_studio::serve;
use kanade_studio::tools::Server;
use serde_json::json;

/// What stands between the fences of a language.
fn blocks(text: &str, language: &str) -> Vec<String> {
    text.replace('\r', "").split("```").collect::<Vec<_>>().chunks(2).filter_map(|x| x.get(1)?.strip_prefix(language)?.strip_prefix('\n').map(str::to_owned)).collect()
}

#[test]
fn the_examples_run() {
    let (channel, _, studio) = setup("docs");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Docs");
    let s = song(&mut a, json!({"name": "Docs", "bpm": 90, "key": "D minor"}));
    a.ok("track_add", json!({"song": s, "name": "Lead", "kind": "synth"}));

    let scripts = blocks(include_str!("../../../docs/scripts.md"), "lua");
    assert_eq!(scripts.len(), 2);
    a.ok("script", json!({"song": s, "text": scripts[0], "args": {"track": "Lead"}}));
    a.ok("script", json!({"song": s, "text": scripts[1]}));
    assert!(a.ok("song_read", json!({"song": s})).contains("Bell"));

    let notes = blocks(include_str!("../../../docs/notation.md"), "");
    let [melody, chords, drums] = &notes[..] else { panic!("{notes:?}") };
    let drums: serde_json::Map<String, serde_json::Value> = drums.lines().filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.into(), v.into())).collect();
    assert_eq!(drums.len(), 2);
    a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "A", "track": "Lead", "melody": melody}, {"pattern": "B", "chords": chords.trim()}, {"pattern": "C", "drums": drums}]}));
    for one in ["~E5", "D5<-2", "D5>-1", "D5:2%30", "D5<-2/.5", "D5:4%30/1/6"] {
        a.ok("pattern_write", json!({"song": s, "parts": [{"pattern": "D", "melody": format!("C5:1 {one}")}]}));
    }
}

#[test]
fn every_tool_is_listed() {
    let text = include_str!("../../../docs/assistants.md");
    for tool in Server::NAMES { assert!(text.contains(&format!("`{tool}`")), "{tool} is missing in docs/assistants.md") }
}
