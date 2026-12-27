//! An agent, and a Kanade for it to talk to.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};
use kanade_studio::Studio;
use serde_json::{Value, json};

pub struct Agent {
    stream: BufReader<Stream>,
    id: u64,
}

impl Agent {
    pub fn new(channel: &str, name: &str) -> Self {
        let s = Stream::connect(channel.to_ns_name::<GenericNamespaced>().unwrap()).unwrap();
        let mut a = Self { stream: BufReader::new(s), id: 0 };
        let hello = a.ask("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": name, "version": "1"}}));
        assert!(hello["result"]["instructions"].as_str().unwrap().contains("Kanade"));
        writeln!(a.stream.get_mut(), "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
        a
    }
    pub fn ask(&mut self, method: &str, params: Value) -> Value {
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
    pub fn raw(&mut self, tool: &str, args: Value) -> (bool, String, Value) {
        let r = self.ask("tools/call", json!({"name": tool, "arguments": args}));
        assert!(r["error"].is_null(), "{tool}: {r}");
        let r = r["result"].clone();
        (r["isError"] != true, r["content"][0]["text"].as_str().unwrap().to_owned(), r)
    }
    pub fn ok(&mut self, tool: &str, args: Value) -> String {
        let (ok, text, _) = self.raw(tool, args);
        assert!(ok, "{tool}: {text}");
        text
    }
    pub fn no(&mut self, tool: &str, args: Value) -> String {
        let (ok, text, _) = self.raw(tool, args);
        assert!(!ok, "{tool} should refuse, but said: {text}");
        text
    }
}

pub fn setup(name: &str) -> (String, PathBuf, std::sync::Arc<Studio>) {
    // No sound is played and no microphone opened.
    static SILENT: std::sync::Once = std::sync::Once::new();
    SILENT.call_once(|| unsafe {
        if std::env::var_os("KANADE_SILENT").is_none() { std::env::set_var("KANADE_SILENT", "1") }
        // Whatever is installed here, tests see the same. One of them brings an FL Studio of its own.
        if std::env::var_os("KANADE_FL").is_none() { std::env::set_var("KANADE_FL", "none") }
        if std::env::var_os("KANADE_ASSISTANTS").is_none() { std::env::set_var("KANADE_ASSISTANTS", "none") }
    });
    let id = format!("kanade-test-{name}-{}", std::process::id());
    let dir = std::env::temp_dir().join(&id);
    // An earlier run may have had the same number.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let studio = Studio::new(&dir);
    (id, dir, studio)
}

/// A new song, by its number.
pub fn song(a: &mut Agent, args: Value) -> u64 {
    a.ok("song_create", args).split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// What is in a sound file, side after side.
pub fn read(path: &std::path::Path) -> [Vec<f32>; 2] {
    let s = kanade_engine::Sample::read(path).unwrap();
    [s.left.to_vec(), s.right.to_vec()]
}
