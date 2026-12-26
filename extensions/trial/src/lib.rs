//! Tries everything an extension can ask for. Kanade's tests use it, and it shows how each is written.

use kanade_extension::*;

struct Double;
impl Extension for Double {
    const ABOUT: &str = r#"{
        "name": "trial", "title": "Trial", "about": "Twice as loud, and a panel that tries everything", "author": "Kanade", "licence": "MIT OR Apache-2.0",
        "inputs": [{ "name": "in", "value": 0, "low": -1, "high": 1 }],
        "panel": true, "settings": true,
        "wants": { "sites": ["example.com"], "files": true, "sounds": true, "programs": true, "songs": true }
    }"#;
    fn new(_rate: f32) -> Self {
        Self
    }
    fn run(&mut self, [input, ..]: [&[f32]; 8], left: &mut [f32], _right: &mut [f32]) {
        for (o, i) in left.iter_mut().zip(input) { *o = i * 2.0 }
    }
}

struct Trial {
    log: Vec<String>,
}

impl Trial {
    fn draw(&self, e: &Event) {
        let buttons = ["write", "read", "list", "delete", "outside", "fetch", "elsewhere", "sound", "song", "forbidden", "program", "panic", "forever"].map(|b| json!({ "kind": "button", "id": b, "label": b }));
        desk::show(json!([
            { "kind": "heading", "text": "Trial" },
            { "kind": "field", "id": "text", "label": "Text", "hint": "anything" },
            { "kind": "choice", "id": "size", "label": "Size", "value": "small", "options": ["small", "large"] },
            { "kind": "check", "id": "loud", "label": "Loud" },
            { "kind": "slider", "id": "much", "label": "How much", "value": 0.5, "low": 0, "high": 1 },
            { "kind": "row", "items": buttons },
            { "kind": "card", "items": [
                { "kind": "text", "text": format!("shout {}, name {:?}, key of {} letters", e.is("shout"), e.setting("nick"), e.setting("key").len()), "quiet": true },
                { "kind": "text", "text": self.log.join("\n") }
            ]}
        ]));
    }
}

/// One tenth of a second of a tone, as a sound file.
fn tone() -> Vec<u8> {
    let data: Vec<u8> = (0..4800).flat_map(|i| ((((i as f32 * 0.0576).sin()) * 12000.0) as i16).to_le_bytes()).collect();
    let mut w = b"RIFF".to_vec();
    w.extend((36 + data.len() as u32).to_le_bytes());
    w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    w.extend(48000u32.to_le_bytes());
    w.extend(96000u32.to_le_bytes());
    w.extend(b"\x02\0\x10\0data");
    w.extend((data.len() as u32).to_le_bytes());
    w.extend(data);
    w
}

impl Panel for Trial {
    const ABOUT: &str = <Double as Extension>::ABOUT;
    fn new() -> Self {
        Self { log: vec![] }
    }
    fn open(&mut self, e: &Event) {
        let _ = desk::show_settings(json!([
            { "kind": "check", "id": "shout", "label": "Shout" },
            { "kind": "field", "id": "nick", "label": "What it calls you", "value": "friend" },
            { "kind": "field", "id": "key", "label": "Key", "secret": true }
        ]));
        self.draw(e);
    }
    fn press(&mut self, id: &str, e: &Event) {
        let made = desk::Made { title: "Tone", maker: "Trial", licence: "CC0", link: "https://example.com" };
        let r = match id {
            "write" => desk::write("notes/one.txt", e.text("text").as_bytes()).map(|_| "written".into()),
            "read" => desk::read("notes/one.txt").map(|b| String::from_utf8_lossy(&b).into_owned()),
            "list" => desk::list().map(|l| format!("{l:?}")),
            "delete" => desk::delete("notes/one.txt").map(|_| "deleted".into()),
            "outside" => desk::read("../kept.json").map(|_| "READ IT".into()),
            "fetch" => desk::fetch("https://example.com/", &[]).map(|b| format!("{} bytes", b.len())),
            "elsewhere" => desk::fetch("https://example.org/", &[]).map(|_| "GOT IT".into()),
            "sound" => desk::write("tone.wav", &tone()).and_then(|_| desk::add_own_sound("tone.wav", "A tone.wav", &made)),
            "song" => desk::tool("track_add", json!({ "name": "From the trial", "kind": "synth" })),
            "forbidden" => desk::tool("settings", json!({})),
            "program" => desk::add_program("https://example.org/setup.exe", "setup.exe", &made),
            "panic" => panic!("on purpose"),
            "forever" => loop { std::hint::black_box(0); },
            _ => Ok(String::new()),
        };
        self.log = vec![match r { Ok(t) => format!("{id}: {t}"), Err(t) => format!("{id} failed: {t}") }];
        self.draw(e);
    }
}

extension!(Double, Trial);
