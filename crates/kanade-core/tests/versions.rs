//! Versions, what differs between them, alternatives and variations.

use kanade_core::*;

fn note(start: f64, pitch: u8) -> Note {
    Note::new(start, 1.0, pitch, 90)
}

fn song() -> (Project, Id, Id, Id) {
    let mut p = Project::default();
    let t = p.add_instrument("Flute", Instrument::Synth(Synth::default()));
    let u = p.add_instrument("Harp", Instrument::Synth(Synth::default()));
    let q = p.add_pattern("Tune", 4.0);
    p.pattern_mut(q).unwrap().notes = vec![note(0.0, 60), note(1.0, 62), note(2.0, 64), note(3.0, 65)];
    for i in 0..2 { p.add_clip(t, i as f64 * 4.0, 4.0, Content::Pattern { pattern: q }).unwrap(); }
    (p, t, u, q)
}

/// Everything taken over gives the new song; taken over backwards, the old one.
fn both_ways(old: &Project, new: &Project) {
    let clean = |p: &Project| { let mut p = p.clone(); p.next_id = 0; p.clips.sort_by_key(|c| c.id); p.patterns.sort_by_key(|q| q.id); p.automation.sort_by_key(|a| a.id); p };
    for (a, b) in [(old, new), (new, old)] {
        let mut p = a.clone();
        for c in differences(a, b) { p.take_over(a, b, &c.part).unwrap() }
        assert_eq!(differences(&p, b), vec![]);
        assert_eq!(clean(&p), clean(b));
    }
}

#[test]
fn parts_are_taken_over_one_by_one() {
    let (old, flute, harp, tune) = song();
    let mut new = old.clone();
    new.next_id += 100_000;
    new.track_mut(flute).unwrap().gain_db = -3.0;
    new.add_effect(flute, EffectKind::preset("reverb").unwrap(), None).unwrap();
    let hall = new.add_track("Hall", Source::Bus);
    new.track_mut(harp).unwrap().sends.push(Send { to: hall, gain_db: -9.0 });
    let q = new.pattern_mut(tune).unwrap();
    q.notes[1].pitch = 63;
    q.notes.push(note(3.5, 67));
    let bass = new.add_instrument("Bass", Instrument::Synth(Synth::default()));
    let low = new.add_pattern("Low", 8.0);
    new.pattern_mut(low).unwrap().notes = vec![note(0.0, 36)];
    new.add_clip(bass, 0.0, 8.0, Content::Pattern { pattern: low }).unwrap();
    new.tempo[0].bpm = 90.0;
    let rhythm = new.add_layer("Rhythm");
    new.set_layer(bass, Some(rhythm)).unwrap();
    both_ways(&old, &new);

    let list = differences(&old, &new);
    let find = |w: &str| list.iter().find(|c| c.text.contains(w)).unwrap_or_else(|| panic!("{w}: {list:#?}"));
    assert_eq!(find("Flute: 3.0 dB quieter").track, Some(flute));
    assert!(find("Harp: also plays into Hall").part == Part::Side(harp, Side::Sends));
    assert!(find("Flute, Tune: 2 new notes, 1 note gone").beats == Some((0.0, 4.0)));
    // The user went on working meanwhile, on the same track and the same notes.
    let mut mine = old.clone();
    mine.track_mut(flute).unwrap().pan = 0.5;
    mine.pattern_mut(tune).unwrap().notes[0].pitch = 48;
    let own = mine.add_pattern("Mine", 4.0);
    mine.take_over(&old, &new, &find("Flute: 3.0").part).unwrap();
    assert!(mine.track(flute).unwrap().effects.is_empty(), "each by itself");
    mine.take_over(&old, &new, &find("Flute: Reverb added").part).unwrap();
    mine.take_over(&old, &new, &find("Flute, Tune").part).unwrap();
    // A new track comes with its notes and its layer.
    assert!(!list.iter().any(|c| c.text.contains("Low")), "{list:#?}");
    mine.take_over(&old, &new, &find("New track Bass (1 note)").part).unwrap();
    let t = mine.track(flute).unwrap();
    assert_eq!((t.pan, t.gain_db, t.effects.len()), (0.5, -3.0, 1));
    assert_eq!(mine.pattern(tune).unwrap().notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), [48, 63, 64, 65, 67]);
    assert!(mine.pattern(own).is_ok() && mine.track(bass).is_ok() && mine.layer(rhythm).is_ok() && mine.track(hall).is_err() && mine.bpm() == 120.0);
    // The rest is refused: the proposal becomes the old song again, but for what was accepted.
    let mut rest = new.clone();
    for c in differences(&old, &new) { rest.take_over(&new, &old, &c.part).unwrap() }
    assert_eq!(differences(&old, &rest), vec![]);
}

#[test]
fn versions_come_back_from_a_file() {
    let (mut p, flute, ..) = song();
    let v = p.keep_version("First idea");
    p.remove_track(flute).unwrap();
    p.tempo[0].bpm = 70.0;
    let dir = std::env::temp_dir().join(format!("kanade-versions-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("a.kanade");
    file::save(&p, &f, false).unwrap();
    let mut q = file::load(&f, &dir.join("cache")).unwrap();
    assert_eq!(p, q);
    q.go_back(v).unwrap();
    assert!(q.track(flute).is_ok() && q.bpm() == 120.0 && q.versions.len() == 1);
    q.go_back(v).unwrap();
    assert_eq!(differences(&q.versions[0].song, &q), vec![]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn alternatives_take_turns() {
    let (mut p, flute, harp, tune) = song();
    let first = p.clone();
    let c = p.add_choice("Ending", vec![flute], 2.0, 6.0).unwrap();
    assert!(p.add_choice("Other", vec![flute, harp], 5.0, 7.0).is_err());
    assert_eq!(p.add_option(c, "Second", false).unwrap(), 1);
    // The copy has notes of its own.
    let copy = p.clips.iter().find(|x| x.start == 2.0).unwrap().pattern().unwrap();
    assert_ne!(copy, tune);
    p.pattern_mut(copy).unwrap().notes.clear();
    p.add_notes_option(c, "Third", vec![note(0.0, 72)]).unwrap();
    let heard = |p: &Project| midi::song_notes(p).iter().map(|n| (n.1.start, n.1.pitch)).collect::<Vec<_>>();
    assert_eq!(heard(&p), [(0.0, 60), (1.0, 62), (2.0, 72), (6.0, 64), (7.0, 65)]);
    p.switch(c, 1).unwrap();
    assert_eq!(heard(&p).len(), 4);
    p.switch(c, 0).unwrap();
    assert_eq!(heard(&p), heard(&first));
    // What is not heard is not lost by cleaning up, and survives the file.
    let n = p.patterns.len();
    p.tidy();
    p.remove_clips(&[]);
    assert_eq!(p.patterns.len(), n);
    p.remove_option(c, 0).unwrap();
    assert_eq!((p.choice(c).unwrap().now, p.choice(c).unwrap().options.len()), (0, 2));
    p.keep_choice(c).unwrap();
    assert!(p.choices.is_empty() && p.patterns.iter().all(|q| p.is_used(q.id)));
    assert_eq!(heard(&p).len(), 4);
}

#[test]
fn variations_stay_close() {
    let key = theory::Key::parse("C major").unwrap();
    let tune: Vec<Note> = [60, 62, 64, 65, 67, 65, 64, 62, 60, 67, 65, 64, 62, 64, 62, 60].iter().enumerate().map(|(i, p)| note(i as f64, *p)).collect();
    let make = |seed, much| vary(&tune, 16.0, 4.0, Some(key), false, much, seed);
    assert_eq!(make(1, 0.5), make(1, 0.5));
    let all: Vec<_> = (0..40).map(|s| make(s, 0.5)).collect();
    assert!(all.windows(2).filter(|w| w[0] == w[1]).count() == 0);
    for x in &all {
        assert!(x.iter().all(|n| key.contains(n.pitch) && n.start >= 0.0 && n.start + n.length <= 16.0 + 1e-6 && n.velocity > 0));
        assert!(x[0].pitch == 60 && x.last().unwrap().pitch == 60 && x.len() > 8 && x.len() < 28);
        // One voice stays one voice.
        assert!(x.windows(2).all(|w| w[0].start + w[0].length <= w[1].start + 1e-6), "{x:?}");
    }
    let same = |much: f64| all.len() as f64 / 40.0 * (0..40).map(|s| make(s, much).iter().filter(|n| tune.iter().any(|m| (m.start, m.pitch) == (n.start, n.pitch))).count()).sum::<usize>() as f64;
    assert!(same(0.1) > same(0.5) && same(0.5) > same(1.0));
    let drums = vary(&tune, 16.0, 4.0, None, true, 1.0, 3);
    assert!(drums.iter().all(|n| tune.iter().any(|m| m.pitch == n.pitch)));
}

#[test]
fn changes_that_cannot_both_be_had() {
    let (old, flute, harp, tune) = song();
    let make = |f: &dyn Fn(&mut Project)| { let mut p = old.clone(); f(&mut p); p };
    // Do any changes of one get in the way of any of the other?
    let clashes = |a: &Project, b: &Project| {
        let (x, y) = (differences(&old, a), differences(&old, b));
        let both = |s: &Project, l: &[Change], t: &Project, m: &[Change]| l.iter().any(|c| m.iter().any(|d| clash(&old, (s, &c.part), (t, &d.part))));
        assert_eq!(both(a, &x, b, &y), both(b, &y, a, &x));
        both(a, &x, b, &y)
    };
    let quiet = make(&|p| p.track_mut(flute).unwrap().gain_db = -3.0);
    let loud = make(&|p| p.track_mut(flute).unwrap().gain_db = 2.0);
    let muted = make(&|p| p.track_mut(flute).unwrap().mute = true);
    let gone = make(&|p| p.remove_track(flute).unwrap());
    let other = make(&|p| p.track_mut(harp).unwrap().gain_db = 2.0);
    let notes = make(&|p| p.pattern_mut(tune).unwrap().notes[0].pitch = 48);
    let more = make(&|p| p.pattern_mut(tune).unwrap().notes[1].pitch = 48);
    let place = |at: f64| make(&move |p| { p.next_id += (at * 100.0) as u32 + 100; let q = p.add_pattern("New", 4.0); p.add_clip(harp, at, 4.0, Content::Pattern { pattern: q }).unwrap(); });
    assert!(clashes(&quiet, &loud) && !clashes(&quiet, &quiet.clone()) && !clashes(&quiet, &muted) && !clashes(&quiet, &other));
    assert!(clashes(&gone, &quiet) && clashes(&gone, &muted) && clashes(&gone, &notes) && !clashes(&gone, &other) && !clashes(&gone, &gone.clone()));
    assert!(clashes(&notes, &more) && !clashes(&notes, &quiet));
    assert!(clashes(&place(0.0), &place(2.0)) && !clashes(&place(0.0), &place(4.0)) && !clashes(&place(0.0), &gone));
    // A track goes with all that is on it, and new notes come with their place.
    let l = differences(&old, &gone);
    assert!(l.len() == 1 && l[0].text == "Track Flute removed" && l[0].beats == Some((0.0, 8.0)), "{l:#?}");
    let l = differences(&old, &place(4.0));
    assert!(l.len() == 1 && l[0].text.contains("new notes New"), "{l:#?}");
    both_ways(&old, &gone);
    both_ways(&old, &place(4.0));
    // Another song has moved on meanwhile.
    let both = quiet.followed(&old, &notes);
    assert!(both.track(flute).unwrap().gain_db == -3.0 && both.pattern(tune).unwrap().notes[0].pitch == 48);
}
