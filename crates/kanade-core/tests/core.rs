use std::sync::Arc;

use kanade_core::theory::*;
use kanade_core::*;

fn demo() -> Project {
    let mut p = Project { tempo: vec![TempoPoint { beat: 0.0, bpm: 140.0 }], ..Default::default() };
    let ch = p.add_channel("Koto", Instrument::Synth(Synth::default()));
    let pat = p.add_pattern("Theme", 16.0);
    let (notes, length) = notation::melody("[Bb3 D4 F4]:4 | [C4 E4 G4]:4 | [D4 F4 A4]:8", ch, 0.0, 90).unwrap();
    assert_eq!(length, 16.0);
    p.pattern_mut(pat).unwrap().notes = notes;
    let t = p.add_track("Melody");
    p.add_clip(t, 0.0, 32.0, Content::Pattern { pattern: pat }).unwrap();
    p
}

#[test]
fn notes_keys_and_chords() {
    for (text, n) in [("C4", 60), ("Bb3", 58), ("F#5", 78), ("B#3", 60), ("Cb4", 59), ("61", 61)] {
        assert_eq!(parse_note(text).unwrap(), n, "{text}");
    }
    assert!(parse_note("H2").is_err() && parse_note("C99").is_err() && parse_note("").is_err());
    assert_eq!(Key::parse("D minor").unwrap().name(), "D minor");
    assert_eq!(Key::parse("Bbm").unwrap(), Key { root: 10, scale: Scale::Minor });
    assert_eq!(Key::parse("D in").unwrap().scale, Scale::In);
    assert!(Key::parse("D wobbly").is_err());
    for name in ["Dm", "Bb", "F#m7", "C/E", "Gsus4", "Am7b5", "Ebmaj7"] {
        assert_eq!(Chord::parse(name).unwrap().name(!name.contains('#')), name);
    }
    let key = Key::parse("D minor").unwrap();
    let numerals: Vec<_> = ["Bb", "C", "Dm", "Am"].iter().map(|c| Chord::parse(c).unwrap().numeral(key).unwrap()).collect();
    assert_eq!(numerals, ["VI", "VII", "i", "v"]);
}

#[test]
fn harmony_is_recognised() {
    let p = demo();
    let notes = midi::song_notes(&p);
    assert_eq!(notes.len(), 18, "a clip twice as long as its pattern repeats it");
    let names: Vec<_> = chords(&notes, 32.0, 4.0).iter().map(|s| s.chord.unwrap().name(true)).collect();
    assert_eq!(names, ["Bb", "C", "Dm", "Bb", "C", "Dm"]);
    let keys: Vec<_> = guess_keys(&notes).iter().map(|k| k.0.name()).collect();
    assert!(keys.contains(&"D minor".to_string()), "{keys:?}");
}

#[test]
fn drums_and_bad_text() {
    let (n, len) = notation::steps("X..x o...", 5, 4.0, 0.5, 36, 100).unwrap();
    assert_eq!((n.len(), len), (3, 4.0));
    assert_eq!((n[0].velocity, n[2].velocity, n[2].start), (120, 60, 6.0));
    for bad in ["C4:x", "[C4 E4", "C4:0", "Q3", "C4:-1"] {
        assert!(notation::melody(bad, 1, 0.0, 90).is_err(), "{bad}");
    }
}

#[test]
fn undo_redo_and_failed_edits() {
    let mut s = Session::new(demo(), None);
    s.edit(Author::Agent("Composer".into()), "Tempo", |p| { p.tempo[0].bpm = 90.0; Ok(()) }).unwrap();
    assert!(s.is_dirty());
    let before = s.revision();
    assert!(s.edit(Author::User, "Bad", |p| { p.name = "x".into(); p.channel(999).map(|_| ()) }).is_err());
    assert_eq!((s.project().name.as_str(), s.revision()), ("Untitled", before), "a failed edit changes nothing");
    for v in [1.0, 2.0, 3.0] {
        s.drag(Author::User, "gain", "Volume", |p| { p.mixer[0].gain_db = v; Ok(()) }).unwrap();
    }
    assert_eq!(s.history().0.len(), 3, "a drag is one step");
    assert_eq!(s.undo().as_deref(), Some("Volume"));
    assert_eq!(s.project().mixer[0].gain_db, 0.0);
    assert_eq!(s.undo().as_deref(), Some("Tempo"));
    assert_eq!((s.project().bpm(), s.undo()), (140.0, None));
    assert!(!s.is_dirty());
    s.redo();
    assert_eq!(s.project().bpm(), 90.0);
}

#[test]
fn removing_things_leaves_no_loose_ends() {
    let mut p = demo();
    let ch = p.channels[0].id;
    let (out, bus) = (p.channels[0].output, p.add_mixer_track("Hall"));
    p.mixer_track_mut(out).unwrap().sends.push(Send { to: bus, gain_db: -6.0 });
    p.automation.push(Automation { id: 900, target: Target::SendGain { track: out, to: bus }, points: vec![(0.0, 0.0)] });
    assert!(p.would_loop(bus, out) && !p.would_loop(out, bus));
    p.remove_mixer_track(bus).unwrap();
    assert!(p.mixer_track(out).unwrap().sends.is_empty() && p.automation.is_empty());
    p.remove_channel(ch).unwrap();
    assert!(p.patterns[0].notes.is_empty() && p.mixer.len() == 1);
    assert!(p.remove_mixer_track(MASTER).is_err());
}

#[test]
fn clock_follows_tempo_changes() {
    let c = Clock::new(&[TempoPoint { beat: 0.0, bpm: 120.0 }, TempoPoint { beat: 8.0, bpm: 60.0 }]);
    assert_eq!((c.seconds(8.0), c.seconds(10.0), c.beat(6.0), c.bpm_at(9.0)), (4.0, 6.0, 10.0, 60.0));
}

#[test]
fn midi_round_trip() {
    let p = demo();
    let song = midi::read(&midi::write(&p)).unwrap();
    assert_eq!((song.tempo[0].bpm.round(), song.parts.len(), song.parts[0].name.as_str()), (140.0, 1, "Koto"));
    let mut q = Project::default();
    midi::import(&mut q, song, "In", |_| Instrument::Synth(Synth::default())).unwrap();
    let key = |n: &Note| (n.start, n.length, n.pitch, n.velocity);
    let (mut a, mut b): (Vec<_>, Vec<_>) = (midi::song_notes(&p).iter().map(key).collect(), q.patterns[0].notes.iter().map(key).collect());
    a.sort_by(|x, y| x.partial_cmp(y).unwrap());
    b.sort_by(|x, y| x.partial_cmp(y).unwrap());
    assert_eq!(a, b);
    assert!(midi::read(b"not midi").is_err());
}

#[test]
fn files_keep_everything() {
    let dir = std::env::temp_dir().join(format!("kanade-test-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sounds")).unwrap();
    std::fs::write(dir.join("sounds/hit.wav"), b"pretend audio").unwrap();
    let mut p = demo();
    let state = Arc::new(PluginBlob { component: vec![1, 2, 3], controller: vec![] });
    p.add_channel("Omni", Instrument::Plugin(PluginRef { path: "C:/x.vst3".into(), class: "00".into(), name: "Omni".into(), state }));
    p.add_channel("Hit", Instrument::Sampler { zones: vec![Zone { path: dir.join("sounds/hit.wav"), ..Default::default() }], envelope: Envelope::default() });
    let file = dir.join("song.kanade");
    file::save(&p, &file, false).unwrap();
    assert_eq!(file::load(&file, &dir.join("cache")).unwrap(), p);
    // Packed songs work without the original samples.
    file::save(&p, &file, true).unwrap();
    std::fs::remove_file(dir.join("sounds/hit.wav")).unwrap();
    let q = file::load(&file, &dir.join("cache")).unwrap();
    let Instrument::Sampler { zones, .. } = &*q.channels[2].instrument else { panic!() };
    assert_eq!(std::fs::read(&zones[0].path).unwrap(), b"pretend audio");
    assert!(file::save(&p, &file, true).is_err(), "missing samples are reported");
    std::fs::write(&file, b"garbage").unwrap();
    assert!(file::load(&file, &dir).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn agents_work_on_different_songs_at_once() {
    let dir = std::env::temp_dir().join(format!("kanade-many-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let w = Arc::new(Workspace::new(dir.join("cache")));
    let songs: Vec<_> = (0..4).map(|i| w.create(Project { name: format!("Song {i}"), ..demo() })).collect();
    // Song 0 stays locked the whole time; the others must not notice.
    let held = songs[0].lock();
    let threads: Vec<_> = songs[1..]
        .iter()
        .map(|s| {
            let (w, id) = (w.clone(), s.id);
            std::thread::spawn(move || {
                let me = Author::Agent(format!("Agent {id}").into());
                for i in 0..100 {
                    w.song(id).unwrap().lock().edit(me.clone(), "Note", |p| { let c = p.channels[0].id; let q = p.patterns[0].id; p.pattern_mut(q)?.notes.push(Note { channel: c, start: i as f64, length: 1.0, pitch: id as u8, velocity: 90 }); Ok(()) }).unwrap();
                }
            })
        })
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());
    drop(held);
    for s in &songs[1..] {
        let p = s.project();
        assert_eq!(p.patterns[0].notes.iter().filter(|n| n.pitch == s.id as u8).count(), 100);
        assert!(p.patterns[0].notes[9..].iter().all(|n| n.pitch == s.id as u8), "no notes from other songs");
        assert_eq!(s.lock().history().0.len(), 101);
    }
    let file = dir.join("a.kanade");
    w.save(songs[1].id, Some(&file), false).unwrap();
    assert_eq!(w.open(&file).unwrap().id, songs[1].id, "a file is never open twice");
    assert!(w.save(songs[2].id, Some(&file), false).is_err(), "and never overwritten by another song");
    assert!(w.close(songs[2].id, false).is_err(), "unsaved work is protected");
    w.close(songs[1].id, false).unwrap();
    assert!(w.song(songs[1].id).err().unwrap().0.contains("Song 2"));
    assert_eq!(w.open(&file).unwrap().project().patterns, songs[1].project().patterns);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn keys_are_spelled_as_usual() {
    use kanade_core::theory::Key;
    for (key, flats) in [("D in", true), ("D minor", true), ("E minor", false), ("A minor", false), ("G phrygian", true), ("E phrygian", false), ("Bb major", true), ("D major", false), ("C dorian", true), ("D yo", false)] {
        assert_eq!(Key::parse(key).unwrap().flats(), flats, "{key}");
    }
}
