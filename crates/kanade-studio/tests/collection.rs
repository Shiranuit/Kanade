//! Songs that belong together, and what they share.

mod common;
use common::*;
use kanade_studio::serve;
use serde_json::json;

#[test]
fn songs_share_themes_sounds_and_styles() {
    let (channel, dir, studio) = setup("collection");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Collections");
    let folder = dir.join("Set");
    assert!(a.no("collection", json!({"folder": folder})).contains("not a collection"));
    let calm = json!({"wave": "triangle", "blend": 0, "amp": {"attack": 0.01, "sustain": 1.0, "release": 0.1}});

    let one = song(&mut a, json!({"name": "First", "bpm": 90, "key": "D minor"}));
    a.ok("track_add", json!({"song": one, "name": "Flute", "kind": "synth", "settings": calm, "gain_db": -7}));
    a.ok("effect_add", json!({"song": one, "track": "Flute", "effect": "reverb"}));
    a.ok("pattern_write", json!({"song": one, "parts": [{"pattern": "Tune", "track": "Flute", "melody": "D5:1 F5 A5@110 Bb5 | A5:4"}]}));
    assert!(a.no("collection_change", json!({"song": one, "keep_theme": {"pattern": "Tune", "name": "Hero"}})).contains("no collection"));
    a.ok("collection_change", json!({"folder": folder, "create": true, "name": "Island"}));
    a.ok("song_save", json!({"song": one, "path": folder.join("First.kanade")}));
    a.ok("export", json!({"song": one, "save_as": "Files", "only_keep": true, "path": dir.join("x.wav"), "layers": false, "description": false}));
    let t = a.ok("collection_change", json!({"song": one, "keep_theme": {"pattern": "Tune", "name": "Hero", "about": "For the brave"}, "keep_sound": {"track": "Flute", "name": "Soft flute"}, "keep_recipe": "Files",
        "style": {"name": "Seaside", "like_song": true, "avoid": ["guitar"]}}));
    assert_eq!(t.matches("is kept").count(), 4, "{t}");
    a.ok("song_change", json!({"song": one, "style": "Seaside"}));
    a.ok("song_save", json!({"song": one}));

    // Another song: major, twice as fast, with none of the first one's sounds.
    let two = song(&mut a, json!({"name": "Second", "bpm": 180, "key": "F major"}));
    a.ok("song_save", json!({"song": two, "path": folder.join("deep").join("Second.kanade")}));
    a.ok("collection_place", json!({"song": two, "sound": "Soft flute", "theme": "Hero", "beat": 4}));
    let p = studio.song(two as _).unwrap().project();
    let t = p.rows().next().unwrap();
    assert_eq!((t.name.as_str(), t.gain_db, t.effects.len()), ("Soft flute", -7.0, 1));
    let q = &p.patterns[0];
    assert_eq!((q.theme.as_deref(), q.length, p.clips[0].start), (Some("Hero"), 16.0, 4.0));
    let notes: Vec<(f64, u8)> = q.notes.iter().map(|n| (n.start, n.pitch)).collect();
    // D F A Bb A of D minor are F A C Db.. in F: the scale turns major with it.
    assert_eq!(notes, [(0.0, 77), (2.0, 81), (4.0, 84), (6.0, 86), (8.0, 84)]);
    assert_eq!(q.notes[2].velocity, 110);
    a.ok("collection_place", json!({"song": two, "theme": "Hero", "track": "Soft flute", "key": "E minor", "stretch": 1, "octaves": -1}));
    assert_eq!(studio.song(two as _).unwrap().project().patterns[1].notes[0].pitch, 64);

    // The first fits its own style, the second does not.
    a.ok("song_change", json!({"song": two, "style": "Seaside"}));
    a.ok("track_add", json!({"song": two, "name": "Loud guitar", "kind": "synth"}));
    let t = a.ok("check", json!({"song": two}));
    for x in ["tempo of 180", "F major", "guitar"] { assert!(t.contains(x), "{x}: {t}") }
    assert!(!a.ok("check", json!({"song": one})).contains("the style"));
    a.ok("song_save", json!({"song": two}));

    let t = a.ok("collection", json!({"song": one}));
    assert!(t.contains("After First: Second (same notes, about twice the tempo)") && t.contains("used in First, Second. For the brave") && t.contains("Soft flute: synth, Reverb"), "{t}");

    // Only what has changed is written again, open or not.
    let out = dir.join("out");
    let t = a.ok("collection_export", json!({"folder": folder, "to": out, "recipe": "Files"}));
    assert!(t.contains("Wrote First") && t.contains("Wrote deep - Second") && out.join("deep - Second.wav").exists(), "{t}");
    a.ok("song_close", json!({"song": one}));
    assert_eq!(a.ok("collection_export", json!({"folder": folder, "to": out, "recipe": "Files"})).trim(), "2 had not changed");
    a.ok("song_change", json!({"song": two, "bpm": 170}));
    let t = a.ok("collection_export", json!({"folder": folder, "to": out, "recipe": "Files"}));
    assert!(t.contains("Wrote deep - Second") && t.contains("1 had not changed"), "{t}");

    // The folder can move, and everything in it is readable.
    a.ok("song_close", json!({"song": two, "discard": true}));
    let new = dir.join("Moved");
    std::fs::rename(&folder, &new).unwrap();
    assert!(a.ok("collection", json!({"folder": new})).contains("Soft flute"));
    assert!(std::fs::read_to_string(new.join("themes/Hero.json")).unwrap().contains("\"0 1 D5 "));
    a.ok("collection_change", json!({"folder": new, "remove": {"kind": "theme", "name": "hero"}}));
    assert!(!new.join("themes/Hero.json").exists());
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
}
