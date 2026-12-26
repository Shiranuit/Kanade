use std::sync::Arc;

use kanade_core::theory::*;
use kanade_core::*;

fn demo() -> Project {
    let mut p = Project { tempo: vec![TempoPoint { beat: 0.0, bpm: 140.0 }], ..Default::default() };
    let ch = p.add_instrument("Koto", Instrument::Synth(Synth::default()));
    let pat = p.add_pattern("Theme", 16.0);
    let (notes, length) = notation::melody("[Bb3 D4 F4]:4 | [C4 E4 G4]:4 | [D4 F4 A4]:8", 0.0, 90).unwrap();
    assert_eq!(length, 16.0);
    p.pattern_mut(pat).unwrap().notes = notes;
    p.add_clip(ch, 0.0, 32.0, Content::Pattern { pattern: pat }).unwrap();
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
    let notes = midi::heard(&p);
    assert_eq!(notes.len(), 18, "a clip twice as long as its pattern repeats it");
    let names: Vec<_> = chords(&notes, 32.0, 4.0).iter().map(|s| s.chord.unwrap().name(true)).collect();
    assert_eq!(names, ["Bb", "C", "Dm", "Bb", "C", "Dm"]);
    let keys: Vec<_> = guess_keys(&notes).iter().map(|k| k.0.name()).collect();
    assert!(keys.contains(&"D minor".to_string()), "{keys:?}");
}

#[test]
fn drums_and_bad_text() {
    let (n, len) = notation::steps("X..x o...", 4.0, 0.5, 36, 100).unwrap();
    assert_eq!((n.len(), len), (3, 4.0));
    assert_eq!((n[0].velocity, n[2].velocity, n[2].start), (120, 60, 6.0));
    for bad in ["C4:x", "[C4 E4", "C4:0", "Q3", "C4:-1"] {
        assert!(notation::melody(bad, 0.0, 90).is_err(), "{bad}");
    }
}

#[test]
fn undo_redo_and_failed_edits() {
    let mut s = Session::new(demo(), None);
    s.edit(Author::Agent("Composer".into()), "Tempo", |p| { p.tempo[0].bpm = 90.0; Ok(()) }).unwrap();
    assert!(s.is_dirty());
    let before = s.revision();
    assert!(s.edit(Author::User, "Bad", |p| { p.name = "x".into(); p.track(999).map(|_| ()) }).is_err());
    assert_eq!((s.project().name.as_str(), s.revision()), ("Untitled", before), "a failed edit changes nothing");
    for v in [1.0, 2.0, 3.0] {
        s.drag(Author::User, "gain", "Volume", |p| { p.tracks[0].gain_db = v; Ok(()) }).unwrap();
    }
    assert_eq!(s.history().0.len(), 3, "a drag is one step");
    assert_eq!(s.undo().as_deref(), Some("Volume"));
    assert_eq!(s.project().tracks[0].gain_db, 0.0);
    assert_eq!(s.undo().as_deref(), Some("Tempo"));
    assert_eq!((s.project().bpm(), s.undo()), (140.0, None));
    assert!(!s.is_dirty());
    s.redo();
    assert_eq!(s.project().bpm(), 90.0);
}

#[test]
fn removing_things_leaves_no_loose_ends() {
    let mut p = demo();
    let (koto, hall) = (p.tracks[1].id, p.add_track("Hall", Source::Bus));
    p.track_mut(koto).unwrap().sends.push(Send { to: hall, gain_db: -6.0 });
    p.automation.push(Automation { id: 900, target: Target::SendGain { track: koto, to: hall }, points: vec![(0.0, 0.0)] });
    assert!(p.would_loop(hall, koto) && !p.would_loop(koto, hall));
    p.remove_track(hall).unwrap();
    assert!(p.track(koto).unwrap().sends.is_empty() && p.automation.is_empty());
    for spot in [Spot { tracks: vec![koto], pattern: None, from: 0.0, to: 4.0, keys: None }, Spot { tracks: vec![], pattern: None, from: 0.0, to: 4.0, keys: None }] {
        let id = p.new_id();
        p.comments.push(Comment { id, spot, thread: vec![], done: false });
    }
    let unused = p.add_pattern("Idea", 4.0);
    p.remove_track(koto).unwrap();
    assert!(p.clips.is_empty() && p.tracks.len() == 1 && p.comments.len() == 1);
    assert_eq!(p.patterns.iter().map(|q| q.id).collect::<Vec<_>>(), [unused], "its patterns go with it, others stay");
    assert!(p.remove_track(MASTER).is_err());
}

#[test]
fn each_track_takes_only_what_it_can_play() {
    let mut p = demo();
    let (koto, q) = (p.tracks[1].id, p.patterns[0].id);
    let (tape, hall) = (p.add_track("Tape", Source::Recordings), p.add_track("Hall", Source::Bus));
    let sound = Content::Audio { path: "a.wav".into(), seconds: 1.0, gain_db: 0.0, fade_in: 0.5, fade_out: 0.5, semitones: 0.0, reverse: false, effects: vec![] };
    for (track, c, ok) in [(koto, &sound, false), (tape, &sound, true), (hall, &sound, false), (tape, &Content::Pattern { pattern: q }, false)] {
        assert_eq!(p.add_clip(track, 0.0, 4.0, c.clone()).is_ok(), ok);
    }
    assert_eq!(p.rows().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Koto", "Tape"]);
    // Copies have effects of their own.
    let a = p.clips.last().unwrap().id;
    let e = p.add_effect(a, EffectKind::preset("reverb").unwrap(), None).unwrap();
    let b = p.cut_clip(a, 1.5).unwrap();
    let (x, y) = (p.clip(a).unwrap().clone(), p.clip(b).unwrap().clone());
    assert_eq!((x.length, y.start, y.length, y.offset), (1.5, 1.5, 2.5, 1.5));
    assert_ne!(x.effects()[0].id, y.effects()[0].id);
    p.remove_effect(e).unwrap();
    assert!(p.clip(a).unwrap().effects().is_empty() && p.clip(b).unwrap().effects().len() == 1);
    assert!(p.add_effect(p.clips[0].id, EffectKind::preset("eq").unwrap(), None).is_err(), "patterns have none");
}

/// A song from before tracks and instruments became one.
#[test]
fn old_songs_are_converted() {
    let synth = r#"{"type":"synth"}"#;
    let channel = |id, name, out, gain| format!(r#"{{"id":{id},"name":"{name}","color":[1,2,3],"instrument":{synth},"output":{out},"gain_db":{gain},"pan":0,"mute":false,"solo":false}}"#);
    let strip = |id, name, gain, effects, out| format!(r#"{{"id":{id},"name":"{name}","color":[4,5,6],"gain_db":{gain},"pan":0,"mute":false,"solo":false,"effects":[{effects}],"sends":[],"output":{out}}}"#);
    let note = |c, pitch| format!(r#"{{"channel":{c},"start":0,"length":1,"pitch":{pitch},"velocity":90}}"#);
    let eq = r#"{"id":20,"enabled":true,"mix":1,"kind":{"type":"saturator","drive_db":3}}"#;
    let clip = |id, track, mute, content: &str| format!(r#"{{"id":{id},"track":{track},"start":0,"length":4,"offset":0,"mute":{mute},"content":{content}}}"#);
    let row = |id, name, mute| format!(r#"{{"id":{id},"name":"{name}","color":[7,8,9],"mute":{mute},"solo":false}}"#);
    let both = r#"{"type":"pattern","pattern":30}"#;
    let song = format!(r#"{{"format":1,"name":"Old","tempo":[{{"beat":0,"bpm":90}}],"beats_per_bar":4,"key":null,"loop_range":null,"next_id":100,
        "channels":[{},{},{}],"patterns":[{{"id":30,"name":"Verse","color":[0,0,0],"length":4,"notes":[{},{}]}}],
        "tracks":[{},{}],"clips":[{},{},{}],"mixer":[{},{},{},{}],
        "automation":[{{"id":50,"target":{{"type":"track_gain","track":2}},"points":[[0,1]]}}]}}"#,
        channel(3, "Lead", 2, 0), channel(5, "Bass", 4, -3), channel(7, "Extra", 4, 0), note(3, 60), note(5, 40),
        row(10, "Song", false), row(11, "Off", true),
        clip(40, 10, false, both), clip(41, 11, false, both), clip(42, 10, false, r#"{"type":"audio","path":"C:/a.wav","seconds":2,"gain_db":0,"fade_in":0,"fade_out":0,"output":6,"semitones":0}"#),
        strip(1, "Master", 0, "", "null"), strip(2, "Lead", -6, eq, "1"), strip(4, "Low", 0, eq, "1"), strip(6, "Tape", 2, "", "1"));
    let dir = std::env::temp_dir().join(format!("kanade-old-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("old.kanade");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
    zip.start_file("song.json", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut zip, song.as_bytes()).unwrap();
    zip.finish().unwrap();
    let p = file::load(&file, &dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let names: Vec<_> = p.tracks.iter().map(|t| (t.name.as_str(), t.gain_db, t.output, t.effects.len())).collect();
    assert_eq!(names, [("Master", 0.0, None, 0), ("Lead", -6.0, Some(1), 1), ("Bass", -3.0, Some(4), 0), ("Song", 2.0, Some(1), 0), ("Extra", 0.0, Some(4), 0), ("Low", 0.0, Some(1), 1)]);
    assert_eq!(p.patterns.iter().map(|q| (q.name.as_str(), q.notes[0].pitch)).collect::<Vec<_>>(), [("Verse Lead", 60), ("Verse Bass", 40)]);
    assert_eq!(p.clips.len(), 5);
    assert_eq!(p.clips.iter().filter(|c| c.mute).count(), 2, "what lay on a muted row stays silent");
    assert_eq!(p.automation[0].target, Target::TrackGain { track: 3 });
    for c in &p.clips { p.fits(c.track, &c.content).unwrap(); }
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
    midi::import(&mut q, song, |_| Instrument::Synth(Synth::default())).unwrap();
    let key = |n: &Note| (n.start, n.length, n.pitch, n.velocity);
    let (mut a, mut b): (Vec<_>, Vec<_>) = (midi::heard(&p).iter().map(key).collect(), q.patterns[0].notes.iter().map(key).collect());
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
    p.add_instrument("Omni", Instrument::Plugin(PluginRef { path: "C:/x.vst3".into(), class: "00".into(), name: "Omni".into(), wheel: 2.0, state }));
    p.add_instrument("Hit", Instrument::Sampler { zones: vec![Zone { path: dir.join("sounds/hit.wav"), ..Default::default() }], envelope: Envelope::default() });
    let file = dir.join("song.kanade");
    file::save(&p, &file, false).unwrap();
    assert_eq!(file::load(&file, &dir.join("cache")).unwrap(), p);
    // Packed songs work without the original samples.
    file::save(&p, &file, true).unwrap();
    std::fs::remove_file(dir.join("sounds/hit.wav")).unwrap();
    let q = file::load(&file, &dir.join("cache")).unwrap();
    let Instrument::Sampler { zones, .. } = &**q.tracks[3].instrument().unwrap() else { panic!() };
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
                    w.song(id).unwrap().lock().edit(me.clone(), "Note", |p| { let q = p.patterns[0].id; p.pattern_mut(q)?.notes.push(Note::new(i as f64, 1.0, id as u8, 90)); Ok(()) }).unwrap();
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

#[test]
fn a_note_a_little_early_belongs_to_the_next_chord() {
    use kanade_core::{Note, theory};
    let chord = |start: f64, keys: [u8; 3]| keys.map(|pitch| Note::new(start, 2.0, pitch, 90));
    // C, then Bb whose lowest note comes a hair too soon.
    let mut notes = [chord(0.0, [60, 64, 67]), chord(2.0, [58, 62, 65])].concat();
    notes[3].start = 1.996;
    notes[5].start = 1.996;
    let spans = theory::chords(&notes, 4.0, 2.0);
    assert!(theory::clashes(&notes, &spans, true).is_empty());
    // One that stays on the wrong chord is still named.
    notes.push(Note::new(0.0, 2.0, 77, 90));
    assert_eq!(theory::clashes(&notes, &spans, true).len(), 1);
}

#[test]
fn moving_pitch_is_written_and_read_the_same_everywhere() {
    let (n, length) = notation::melody("D5<-2/.5:2@80%30/1/6 ~E5:1 [C5 G5]>-1:.5 r D5", 0.0, 90).unwrap();
    assert_eq!(length, 4.5);
    assert_eq!(n[0].bend, Bend { from: -2.0, slide: 0.5, vibrato: 30.0, delay: 1.0, speed: 6.0, ..Default::default() });
    let (l, _) = notation::melody("D5:4^6%20 E5^-3.5 ~F5>-1/.5^2", 0.0, 90).unwrap();
    assert_eq!(l.iter().map(|n| n.bend.swell).collect::<Vec<_>>(), [6.0, -3.5, 2.0]);
    for n in &l { assert_eq!(kanade_core::Bend::from_word(&n.bend.word()).unwrap(), n.bend) }
    assert!(notation::melody("D5^90", 0.0, 90).is_err() && notation::melody("D5^3/1", 0.0, 90).is_err());
    assert_eq!((n[0].length, n[0].velocity, n[1].bend.joined, n[1].velocity), (2.0, 80, true, 90));
    assert_eq!((n[2].bend, n[3].bend.to), (n[3].bend, -1.0));
    assert!(n[4].bend.none());
    for x in &n { assert_eq!(Bend::from_word(&x.bend.word()).unwrap(), x.bend, "{}", x.bend.word()) }
    for wrong in ["D5<", "D5%1/2/3/4", "D5<-99", "D5%x", "D5>nan"] { assert!(notation::melody(wrong, 0.0, 90).is_err(), "{wrong}") }
    // Plain notes are stored as before, and old songs open.
    assert_eq!(serde_json::to_string(&n[4]).unwrap(), r#"{"start":4.0,"length":0.5,"pitch":74,"velocity":90}"#);
    assert_eq!(serde_json::from_str::<Note>(&serde_json::to_string(&n[0]).unwrap()).unwrap(), n[0]);
}

#[test]
fn a_moving_level_goes_along_with_the_fader() {
    let mut p = Project::default();
    let t = p.add_track("A", Source::Recordings);
    p.automation.push(Automation { id: 90, target: Target::TrackGain { track: t }, points: vec![(0.0, -10.0), (4.0, 0.0)] });
    p.automation.push(Automation { id: 91, target: Target::TrackPan { track: t }, points: vec![(0.0, -1.0)] });
    p.set_level(t, -6.0).unwrap();
    assert_eq!(p.track(t).unwrap().gain_db, -6.0);
    assert_eq!((p.automation[0].points.clone(), p.automation[1].points[0].1), (vec![(0.0, -16.0), (4.0, -6.0)], -1.0));
    let l = p.add_layer("L");
    p.automation.push(Automation { id: 92, target: Target::LayerGain { layer: l }, points: vec![(0.0, 1.0)] });
    p.set_layer_level(l, 2.0).unwrap();
    assert_eq!(p.automation[2].points[0].1, 3.0);
}

#[test]
fn a_swell_is_kept_in_order_and_with_its_notes() {
    let mut p = Project::default();
    let id = p.add_pattern("q", 4.0);
    let q = p.pattern_mut(id).unwrap();
    // Patterns without one are stored as before.
    assert!(!serde_json::to_string(q).unwrap().contains("swell"));
    assert!(q.set_swell(vec![(-1.0, 0.0)]).is_err() && q.set_swell(vec![(0.0, f32::NAN)]).is_err());
    q.set_swell(vec![(4.0, 90.0), (0.0, -12.0)]).unwrap();
    assert_eq!(q.swell, [(0.0, -12.0), (4.0, 24.0)]);
    assert_eq!((along(&q.swell, 2.0), along(&q.swell, 9.0), along(&[], 0.0)), (Some(6.0), Some(24.0), None));
    assert_eq!(serde_json::from_str::<Pattern>(&serde_json::to_string(q).unwrap()).unwrap(), *q);
}
