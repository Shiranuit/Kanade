//! The list of tools as assistants get it.
//!
//! Programs differ in what they understand of a tool's description, and some shorten long ones. So it is
//! brought to plain forms that all of them know, and says of each tool what it can do to things outside the songs.

use std::sync::LazyLock;

use rmcp::model::{Tool, ToolAnnotations};
use serde_json::{Map, Value};

use crate::tools::Server;

/// Tools that can replace or delete files, throw unsaved work away, record, or change the program itself. Everything
/// else is a step in a song that can be taken back. Assistants that ask their user before such things go by this.
const HEAVY: [&str; 10] = ["collection_change", "collection_export", "export", "extensions", "models", "record", "script", "settings", "song_close", "sound_keep"];
/// Tools that can reach the network. A script can use every tool.
const ONLINE: [&str; 3] = ["extensions", "models", "script"];

static TOOLS: LazyLock<Vec<Tool>> = LazyLock::new(|| {
    let mut all = Server::raw_tools();
    for t in &mut all {
        let mut s = Value::Object((*t.input_schema).clone());
        plain(&mut s);
        // Told once, by track_add. Codex leaves out every explanation of a tool that needs more than 5000 letters.
        if t.name == "track_change" { for k in ["settings", "patch"] { if let Some(d) = s.pointer_mut(&format!("/$defs/Sound/properties/{k}/description")) { *d = "As in track_add.".into() } } }
        if let Value::Object(s) = s { t.input_schema = s.into() }
        let looks = Server::looks(&t.name);
        let mut a = ToolAnnotations::new().read_only(looks).open_world(ONLINE.contains(&&*t.name));
        if !looks { a = a.destructive(HEAVY.contains(&&*t.name)) }
        t.annotations = Some(a);
    }
    all
});

pub fn tools() -> Vec<Tool> {
    TOOLS.clone()
}

fn is_null(v: &Value) -> bool {
    v["type"] == "null"
}

/// Brings a description of arguments to forms every program knows.
fn plain(v: &mut Value) {
    let Value::Object(m) = v else { return };
    for k in ["$schema", "title", "format"] { if m.get(k).is_some_and(Value::is_string) { m.remove(k); } }
    // What may be left out need not also be allowed to be nothing.
    if m.get("default").is_some_and(Value::is_null) { m.remove("default"); }
    if let Some(Value::Array(l)) = m.get_mut("type") {
        l.retain(|t| t != "null");
        if let [one] = &l[..] { let one = one.clone(); m.insert("type".into(), one); }
    }
    if let Some(Value::Array(l)) = m.get_mut("enum") { l.retain(|x| !x.is_null()) }
    if let Some(Value::Array(l)) = m.get_mut("anyOf") {
        l.retain(|x| !is_null(x));
        if let [Value::Object(one)] = &l[..] {
            let one = one.clone();
            m.remove("anyOf");
            for (k, v) in one { m.entry(k).or_insert(v); }
        }
    }
    choices(m);
    for k in ["properties", "$defs"] { if let Some(Value::Object(p)) = m.get_mut(k) { p.values_mut().for_each(plain) } }
    for k in ["anyOf", "oneOf"] { if let Some(Value::Array(l)) = m.get_mut(k) { l.iter_mut().for_each(plain) } }
    for k in ["items", "additionalProperties"] { if let Some(x) = m.get_mut(k) { plain(x) } }
}

/// Words to choose from, each with its meaning: one list, and the meanings in the text.
fn choices(m: &mut Map<String, Value>) {
    let Some(Value::Array(l)) = m.get("oneOf") else { return };
    let (mut words, mut about) = (vec![], m.get("description").and_then(Value::as_str).map(str::to_owned).into_iter().collect::<Vec<_>>());
    for x in l {
        let here: Vec<Value> = match (&x["const"], &x["enum"]) { (Value::String(w), _) => vec![w.clone().into()], (_, Value::Array(w)) if w.iter().all(Value::is_string) => w.clone(), _ => return };
        if let (Some(d), [Value::String(w)]) = (x["description"].as_str(), &here[..]) { about.push(format!("`{w}`: {d}")) }
        words.extend(here);
    }
    m.remove("oneOf");
    m.insert("type".into(), "string".into());
    m.insert("enum".into(), words.into());
    if !about.is_empty() { m.insert("description".into(), about.join("\n").into()); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_program_can_read_the_tools() {
        fn look(v: &Value, tool: &str) {
            match v {
                Value::Object(m) => for (k, x) in m {
                    assert!(!["$schema", "format", "const", "oneOf"].contains(&k.as_str()) || x.is_object(), "{tool}: {k}");
                    assert!(k != "type" || x.is_string() || x.is_object(), "{tool}: {x}");
                    look(x, tool)
                },
                Value::Array(l) => l.iter().for_each(|x| look(x, tool)),
                _ => {}
            }
        }
        let all = tools();
        assert_eq!(all.len(), Server::NAMES.len());
        for t in &all {
            let s = Value::Object((*t.input_schema).clone());
            look(&s, &t.name);
            assert_eq!(s["type"], "object", "{}", t.name);
            // Codex would leave out what each argument means.
            assert!(s.to_string().len() <= 5000, "{} needs {} letters", t.name, s.to_string().len());
        }
        for n in HEAVY.iter().chain(&ONLINE) { assert!(Server::NAMES.contains(n) && !Server::looks(n), "{n}") }
        let say = |n: &str| all.iter().find(|t| t.name == n).and_then(|t| t.annotations.clone()).unwrap();
        assert_eq!((say("track_add").destructive_hint, say("export").destructive_hint, say("song_read").read_only_hint), (Some(false), Some(true), Some(true)));
    }
}
