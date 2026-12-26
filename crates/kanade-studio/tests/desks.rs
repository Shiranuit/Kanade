//! Panels of extensions: what is allowed, what is refused, and that assistants can use them like people.
//! `trial.wasm` is built from extensions/trial.

mod common;

use common::*;
use kanade_studio::serve;
use serde_json::json;

const TRIAL: &[u8] = include_bytes!("trial.wasm");
/// A program has one list of extensions, as there is one Kanade. So the tests that change it take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn an_extension_does_only_what_it_may() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (channel, dir, studio) = setup("desks");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let file = dir.join("trial.wasm");
    std::fs::write(&file, TRIAL).unwrap();
    let t = a.ok("extensions", json!({"install": file}));
    assert!(t.contains("Installed trial") && t.contains("example.com (not allowed)"), "{t}");
    let mut press = |b: &str| a.ok("extensions", json!({"panel": "trial", "press": b, "fields": {"text": "hello"}}));
    // Nothing is allowed at first, whatever it wants.
    for (b, what) in [("write", "keep files"), ("fetch", "reach example.com"), ("sound", "keep files"), ("song", "work on songs"), ("program", "fetch programs")] {
        let t = press(b);
        assert!(t.contains(&format!("{b} failed: trial is not allowed to {what}")), "{t}");
    }
    assert!(a.no("extensions", json!({"panel": "trial", "allow": ["example.org"]})).contains("does not want"));
    let t = a.ok("extensions", json!({"panel": "trial", "allow": ["files", "sounds", "programs"]}));
    assert!(t.contains("allowed files") && t.contains("NOT ALLOWED songs") && t.contains("NOT ALLOWED example.com"), "{t}");

    let mut press = |b: &str| a.ok("extensions", json!({"panel": "trial", "press": b, "fields": {"text": "hello"}}));
    assert!(press("write").contains("write: written"));
    assert!(press("read").contains("read: hello"));
    assert!(press("list").contains("notes/one.txt\", 5"));
    assert_eq!(std::fs::read_to_string(dir.join("extensions/files/trial/notes/one.txt")).unwrap(), "hello");
    assert!(press("outside").contains("is no name for a file of its folder"));
    // Not even with programs allowed: this site is not among those it named.
    assert!(press("program").contains("not allowed to reach example.org"));
    assert!(press("elsewhere").contains("not allowed to reach example.org"));
    let t = press("sound");
    assert!(t.contains("sound: ") && t.contains("A tone.wav"), "{t}");
    assert!(dir.join("downloads/sounds/Trial/A tone.wav").is_file());
    assert!(studio.settings.get().folders.contains(&studio.fetched()));
    assert!(press("delete").contains("delete: deleted") && press("read").contains("There is no file"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn settings_and_keys_are_kept() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (channel, dir, studio) = setup("desk-settings");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    studio.install(TRIAL).unwrap();
    let t = a.ok("extensions", json!({"panel": "trial"}));
    assert!(t.contains("What it calls you = \"friend\"") && t.contains("Key = (empty)") && t.contains("name \"friend\", key of 0 letters"), "{t}");
    let t = a.ok("extensions", json!({"panel": "trial", "settings": {"nick": "Aki", "shout": true, "key": "abcdef-123"}}));
    // The extension gets the key, and nobody else sees it.
    assert!(t.contains("Key = (set, not shown)") && t.contains("shout true, name \"Aki\", key of 10 letters") && !t.contains("abcdef"), "{t}");
    let kept = std::fs::read_to_string(dir.join("extensions/kept.json")).unwrap();
    assert!(kept.contains("Aki") && !kept.contains("abcdef"), "{kept}");
    assert!(a.no("extensions", json!({"panel": "trial", "settings": {"shout": "yes"}})).contains("does not suit"));
    assert!(a.no("extensions", json!({"panel": "trial", "fields": {"size": "huge"}})).contains("does not suit"));
    assert!(a.no("extensions", json!({"panel": "trial", "press": "nothing"})).contains("no button"));
    assert!(a.ok("extensions", json!({"panel": "trial", "fields": {"size": "large", "much": 0.25}})).contains("= \"large\", of small | large"));

    // Another program under the same name begins with nothing.
    a.ok("extensions", json!({"panel": "trial", "allow": ["all"]}));
    let mut other = TRIAL.to_vec();
    // A section that means nothing, so that the program differs.
    other.extend([0, 5, 4, b'm', b'i', b'n', b'e']);
    studio.install(&other).unwrap();
    let t = a.ok("extensions", json!({"panel": "trial"}));
    assert!(!t.contains("\nallowed") && t.contains("key of 0 letters") && t.contains("name \"Aki\""), "{t}");

    a.ok("extensions", json!({"remove": "trial"}));
    assert!(!std::fs::read_to_string(dir.join("extensions/kept.json")).unwrap().contains("Aki"));
    assert_eq!(kanade_studio::vault::get("trial", "key"), None);
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn it_works_on_the_song_and_recovers() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (channel, dir, studio) = setup("desk-song");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    studio.install(TRIAL).unwrap();
    a.ok("song_create", json!({"name": "Ume"}));
    let song = studio.workspace.songs().last().unwrap().id;
    let mut press = |b: &str| a.ok("extensions", json!({"panel": "trial", "allow": ["songs"], "press": b, "song": song}));
    let t = press("song");
    assert!(t.contains("song: "), "{t}");
    assert!(press("forbidden").contains("cannot use the tool settings"));
    let p = studio.song(song).unwrap().project().clone();
    assert!(p.tracks.iter().any(|t| t.name == "From the trial"));
    // One that fails, or never ends, is stopped, and starts anew.
    for b in ["panic", "forever"] {
        let e = a.no("extensions", json!({"panel": "trial", "press": b}));
        assert!(e.contains("trial"), "{e}");
        assert!(a.ok("extensions", json!({"panel": "trial"})).contains("Panel:"));
    }
    studio.settings.change(|x| x.no_installs = true);
    assert!(a.no("extensions", json!({"panel": "trial", "allow": ["all"]})).contains("turned off"));
    assert!(a.no("extensions", json!({"remove": "trial"})).contains("turned off"));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn those_that_come_with_kanade_show_their_panels() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (channel, dir, studio) = setup("desk-ready");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let t = a.ok("extensions", json!({"panel": "sound_finder", "press": "search"}));
    assert!(t.contains("[choice from] Look in") && t.contains("Versilian orchestra") && t.contains("Freesound key = (empty)"), "{t}");
    let t = a.ok("extensions", json!({"panel": "sound_finder", "fields": {"from": "Wikimedia Commons", "words": "gong"}, "press": "search"}));
    assert!(t.contains("not allowed to reach commons.wikimedia.org"), "{t}");
    let t = a.ok("extensions", json!({"panel": "free_instruments"}));
    assert!(t.contains("Surge XT") && t.contains("[button 0] Get the newest"), "{t}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Reaches the internet, so only when asked for.
#[test]
#[ignore]
fn sounds_and_programs_are_fetched() {
    let (channel, dir, studio) = setup("desk-fetch");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    let mut t = String::new();
    // The search there is often busy.
    for _ in 0..6 {
        t = a.ok("extensions", json!({"panel": "sound_finder", "allow": ["all"], "fields": {"from": "Wikimedia Commons", "words": "gong"}, "press": "search"}));
        if !t.contains("too busy") { break }
        std::thread::sleep(std::time::Duration::from_secs(4));
    }
    println!("{t}");
    let id = t.split("[button get ").nth(1).expect("something was found").split(']').next().unwrap();
    let t = a.ok("extensions", json!({"panel": "sound_finder", "press": format!("hear {id}")}));
    assert!(t.contains("Lets the user hear"), "{t}");
    let t = a.ok("extensions", json!({"panel": "sound_finder", "press": format!("get {id}")}));
    assert!(t.contains("Added. You find it"), "{t}");
    let t = a.ok("extensions", json!({"panel": "free_instruments", "allow": ["all"], "press": "1"}));
    println!("{t}");
    let arrived = studio.desks.arrivals.lock().unwrap()[0].clone();
    assert!(arrived.title == "OB-Xf" && arrived.file.is_file() && t.contains("only the user can start it"));
    #[cfg(windows)]
    assert!(std::fs::read_to_string(format!("{}:Zone.Identifier", arrived.file.display())).unwrap().contains("ZoneId=3"));
    let at = studio.take_plugins(&arrived).unwrap();
    println!("{}", at.display());
    assert!(studio.settings.get().plugin_folders.iter().any(|f| at.starts_with(f)));
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}
