//! The panel from docs/extensions.md.

use kanade_extension::*;

struct Dice { last: u32 }

impl Panel for Dice {
    const ABOUT: &str = r#"{ "name": "dice", "title": "Dice", "about": "A tempo by chance", "panel": true, "wants": { "songs": true } }"#;
    fn new() -> Self { Self { last: 7 } }

    fn open(&mut self, e: &Event) {
        let _ = desk::show_settings(json!([
            { "kind": "slider", "id": "slowest", "label": "Slowest tempo", "value": 60, "low": 40, "high": 120 }
        ]));
        let song = e.song.as_ref().map_or("no song", |s| &s.1);
        desk::show(json!([
            { "kind": "text", "text": format!("For {song}") },
            { "kind": "button", "id": "roll", "label": "Roll", "main": true }
        ]));
    }

    fn press(&mut self, _id: &str, e: &Event) {
        let slowest = e.settings["slowest"].as_f64().unwrap_or(60.0);
        self.last = self.last * 75 % 65537;
        let r = desk::tool("song_change", json!({ "bpm": slowest + (self.last % 60) as f64 }));
        desk::show(json!([
            { "kind": "text", "text": r.unwrap_or_else(|e| e) },
            { "kind": "button", "id": "roll", "label": "Again", "main": true }
        ]));
    }
}

panel!(Dice);
