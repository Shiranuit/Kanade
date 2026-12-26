//! The panel of an extension: what it shows, and what it can ask Kanade for.
//!
//! A panel is a list of parts in JSON, drawn by Kanade. [`Panel::open`] shows it for the first time, and [`Panel::press`] is
//! called for each button. Every call here waits for its answer; meanwhile the window goes on.
//!
//! ```ignore
//! use kanade_extension::*;
//!
//! struct Hello;
//! impl Panel for Hello {
//!     const ABOUT: &str = r#"{ "name": "hello", "title": "Hello", "about": "Greets", "panel": true }"#;
//!     fn new() -> Self { Self }
//!     fn open(&mut self, _: &Event) {
//!         desk::show(json!([{ "kind": "field", "id": "name", "label": "Your name" }, { "kind": "button", "id": "greet", "label": "Greet", "main": true }]));
//!     }
//!     fn press(&mut self, _id: &str, e: &Event) {
//!         desk::show(json!([{ "kind": "heading", "text": format!("Hello {}!", e.text("name")) }]));
//!     }
//! }
//! panel!(Hello);
//! ```

use serde_json::{Map, Value, json};

pub trait Panel: Sized {
    /// Its description as JSON: `name`, `title`, `about`, `author`, `licence`, `"panel": true` or, without a panel, `"settings": true`, and what it `wants`: `sites` (a
    /// list such as `["freesound.org"]`), `files`, `sounds`, `programs` and `songs`. The user decides what it gets.
    const ABOUT: &str;
    fn new() -> Self;
    /// It is shown, or its settings or permissions have changed.
    fn open(&mut self, e: &Event);
    /// A button was pressed, something was chosen or ticked in the panel, or Enter was pressed in a field.
    fn press(&mut self, id: &str, e: &Event);
    /// One of its settings has a new value.
    fn set(&mut self, _id: &str, e: &Event) {
        self.open(e)
    }
}

#[derive(Clone, PartialEq)]
pub enum What {
    Open,
    Press(String),
    Set(String),
}

/// What has happened, with everything that is filled in at the moment.
pub struct Event {
    pub what: What,
    /// Fields of the panel and of the settings, by their `id`.
    pub fields: Map<String, Value>,
    pub settings: Map<String, Value>,
    /// Number and name of the open song, if it may work on songs.
    pub song: Option<(u64, String)>,
}

impl Event {
    #[doc(hidden)]
    pub fn read(text: &[u8]) -> Self {
        let v: Value = serde_json::from_slice(text).unwrap_or_default();
        let map = |k: &str| v[k].as_object().cloned().unwrap_or_default();
        let id = v["id"].as_str().unwrap_or("").to_owned();
        Self { what: match v["event"].as_str() { Some("press") => What::Press(id), Some("set") => What::Set(id), _ => What::Open }, fields: map("fields"), settings: map("settings"), song: v["song"]["song"].as_u64().map(|n| (n, v["song"]["name"].as_str().unwrap_or("").to_owned())) }
    }
    /// What was typed or chosen in a field.
    pub fn text(&self, id: &str) -> &str {
        self.fields.get(id).and_then(Value::as_str).unwrap_or("").trim()
    }
    /// Is this setting ticked?
    pub fn is(&self, id: &str) -> bool {
        self.settings.get(id).and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn setting(&self, id: &str) -> &str {
        self.settings.get(id).and_then(Value::as_str).unwrap_or("").trim()
    }
}

pub type Answer<T = ()> = Result<T, String>;

#[cfg(target_arch = "wasm32")]
mod outside {
    #[link(wasm_import_module = "kanade")]
    unsafe extern "C" {
        pub fn ask(at: *const u8, bytes: i32) -> i32;
        pub fn send(at: *const u8, bytes: i32);
        pub fn take(at: *mut u8);
    }
}

/// Asks Kanade for something, with data beside the question.
pub fn ask_with(question: Value, data: &[u8]) -> Answer<Vec<u8>> {
    #[cfg(target_arch = "wasm32")]
    {
        let q = question.to_string();
        let (n, out) = unsafe {
            if !data.is_empty() { outside::send(data.as_ptr(), data.len() as i32) }
            let n = outside::ask(q.as_ptr(), q.len() as i32);
            let mut out = vec![0u8; if n < 0 { -1 - n } else { n } as usize];
            outside::take(out.as_mut_ptr());
            (n, out)
        };
        if n < 0 { Err(String::from_utf8_lossy(&out).into_owned()) } else { Ok(out) }
    }
    #[cfg(not(target_arch = "wasm32"))]
    { let _ = (question, data); Err("Only inside Kanade".into()) }
}
pub fn ask(question: Value) -> Answer<Vec<u8>> {
    ask_with(question, &[])
}
fn text(b: Vec<u8>) -> String {
    String::from_utf8_lossy(&b).into_owned()
}

/// Draws the panel anew. Panics tell nobody anything, so what is wrong with it is shown instead.
pub fn show(panel: Value) {
    if let Err(e) = ask(json!({ "do": "show", "panel": panel })) { let _ = ask(json!({ "do": "show", "panel": [{ "kind": "text", "text": e }] })); }
}
/// Draws its page in the settings. Kanade keeps what is filled in, and gives it with every event.
pub fn show_settings(items: Value) -> Answer {
    ask(json!({ "do": "show", "settings": items })).map(|_| ())
}
/// The answer of a site: a text, or anything else.
pub fn fetch(url: &str, headers: &[(&str, &str)]) -> Answer<Vec<u8>> {
    ask(json!({ "do": "fetch", "url": url, "headers": headers.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<Map<_, _>>() }))
}
pub fn fetch_json(url: &str, headers: &[(&str, &str)]) -> Answer<Value> {
    serde_json::from_slice(&fetch(url, headers)?).map_err(|e| format!("The answer makes no sense: {e}"))
}
/// Sends data to a site.
pub fn post(url: &str, headers: &[(&str, &str)], data: &[u8]) -> Answer<Vec<u8>> {
    ask_with(json!({ "do": "fetch", "url": url, "headers": headers.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<Map<_, _>>() }), data)
}
/// Files of a folder of its own.
pub fn read(file: &str) -> Answer<Vec<u8>> {
    ask(json!({ "do": "read", "file": file }))
}
pub fn write(file: &str, data: &[u8]) -> Answer {
    ask_with(json!({ "do": "write", "file": file }), data).map(|_| ())
}
pub fn delete(file: &str) -> Answer {
    ask(json!({ "do": "delete", "file": file })).map(|_| ())
}
/// Names and sizes of all of them.
pub fn list() -> Answer<Vec<(String, u64)>> {
    let v: Value = serde_json::from_slice(&ask(json!({ "do": "list" }))?).unwrap_or_default();
    Ok(v.as_array().into_iter().flatten().map(|f| (f["file"].as_str().unwrap_or("").to_owned(), f["size"].as_u64().unwrap_or(0))).collect())
}
/// Lets the user hear a sound.
pub fn play(url: &str) -> Answer {
    ask(json!({ "do": "play", "url": url })).map(|_| ())
}
pub fn play_file(file: &str) -> Answer {
    ask(json!({ "do": "play", "file": file })).map(|_| ())
}

/// Who made something, and what may be done with it. Kanade writes it into the credits of every song that uses it.
#[derive(Default, Clone)]
pub struct Made<'a> {
    pub title: &'a str,
    pub maker: &'a str,
    pub licence: &'a str,
    pub link: &'a str,
}

/// Adds a sound for all songs, or an archive (.zip) of them, under a file name. Returns where it lies.
pub fn add_sound(url: &str, name: &str, of: &Made) -> Answer<String> {
    ask(json!({ "do": "add_sound", "url": url, "name": name, "title": of.title, "maker": of.maker, "licence": of.licence, "link": of.link })).map(text)
}
/// The same for a file of its own folder, such as a sound it has calculated.
pub fn add_own_sound(file: &str, name: &str, of: &Made) -> Answer<String> {
    ask(json!({ "do": "add_sound", "file": file, "name": name, "title": of.title, "maker": of.maker, "licence": of.licence, "link": of.link })).map(text)
}
/// Fetches a program. The user then decides whether to start it.
pub fn add_program(url: &str, name: &str, of: &Made) -> Answer<String> {
    ask(json!({ "do": "add_program", "url": url, "name": name, "title": of.title, "maker": of.maker, "licence": of.licence, "link": of.link })).map(text)
}
/// Uses one of the tools that assistants have, on the open song unless `args` name another.
pub fn tool(name: &str, args: Value) -> Answer<String> {
    ask(json!({ "do": "tool", "tool": name, "args": args })).map(text)
}
/// For addresses: everything but letters, digits and -_.~ is written as %XX.
pub fn escaped(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
