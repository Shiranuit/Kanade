//! Uses the window without showing it: a few tasks done as a person would, then a long random mess.

use std::sync::Arc;

use eframe::egui::{self, *};
use kanade_core::{Id, MASTER, Project, Source};
use kanade_studio::{Studio, home};

use crate::app::{App, Shown, Tab as Page};

struct Hand {
    app: App,
    ctx: Context,
    time: f64,
    at: Pos2,
    keys: Modifiers,
}

impl Hand {
    fn frame(&mut self, mut events: Vec<Event>) {
        events.insert(0, Event::ModifiersChanged(self.keys));
        self.time += 1.0 / 60.0;
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), events, focused: true, ..Default::default() };
        let app = &mut self.app;
        self.ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
    }
    /// Where a text stands, such as that of a button.
    fn find(&mut self, text: &str) -> Option<Pos2> {
        fn look(s: &Shape, text: &str, out: &mut Option<Pos2>) {
            match s {
                Shape::Text(t) if t.galley.text() == text => *out = Some(t.visual_bounding_rect().center()),
                Shape::Vec(l) => l.iter().for_each(|s| look(s, text, out)),
                _ => {}
            }
        }
        self.time += 1.0;
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), focused: true, ..Default::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
        let mut at = None;
        out.shapes.iter().for_each(|s| look(&s.shape, text, &mut at));
        at
    }
    /// Every place that bears this text.
    fn all(&mut self, text: &str) -> Vec<Pos2> {
        fn look(s: &Shape, text: &str, out: &mut Vec<Pos2>) {
            match s {
                Shape::Text(t) if t.galley.text() == text => out.push(t.visual_bounding_rect().center()),
                Shape::Vec(l) => l.iter().for_each(|s| look(s, text, out)),
                _ => {}
            }
        }
        self.time += 1.0;
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), focused: true, ..Default::default() };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
        let mut at = vec![];
        out.shapes.iter().for_each(|s| look(&s.shape, text, &mut at));
        at
    }
    /// Is this text there? What opens takes a few frames to appear.
    fn sees(&mut self, text: &str) -> bool {
        (0..4).any(|_| self.find(text).is_some())
    }
    /// Clicks what bears this text, once it is there.
    fn choose(&mut self, text: &str) {
        for _ in 0..200 {
            if let Some(at) = self.find(text) { self.rest(); self.click(at); return self.rest() }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("There is no \"{text}\"");
    }
    fn rest(&mut self) {
        // Longer than a double click takes.
        self.time += 1.0;
        self.frame(vec![]);
    }
    fn go(&mut self, to: Pos2) {
        self.at = to;
        self.frame(vec![Event::PointerMoved(to)]);
    }
    fn press(&mut self, button: PointerButton, pressed: bool) {
        self.frame(vec![Event::PointerButton { pos: self.at, button, pressed, modifiers: self.keys }]);
    }
    fn click(&mut self, at: Pos2) {
        self.go(at);
        self.press(PointerButton::Primary, true);
        self.press(PointerButton::Primary, false);
    }
    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.go(from);
        self.press(PointerButton::Primary, true);
        for i in 1..=6 {
            self.go(from + (to - from) * (i as f32 / 6.0));
        }
        self.press(PointerButton::Primary, false);
    }
    fn key(&mut self, key: egui::Key, keys: Modifiers) {
        self.keys = keys;
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: keys }]);
        }
        self.keys = Modifiers::NONE;
    }
    fn shown(&mut self) -> Shown {
        self.app.shown().unwrap()
    }
    fn song(&mut self) -> Arc<Project> {
        self.shown().p
    }
    /// A point inside a part of the window, from its corner.
    fn on(&self, t: Page, x: f32, y: f32) -> Pos2 {
        self.app.places[&t].min + vec2(x, y)
    }
    /// Lets work in the background end.
    fn wait(&mut self) {
        for _ in 0..400 {
            self.frame(vec![]);
            if !self.app.is_busy() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("Something never ends");
    }
}

fn clip_start(p: &Project, id: Id) -> f64 {
    p.clip(id).unwrap().start
}

/// Everything a song refers to must be there, and every number usable.
fn check(p: &Project) -> kanade_core::Result<()> {
    let sane = |what: &str, ok: bool| if ok { Ok(()) } else { kanade_core::fail(what) };
    sane("tempo", p.tempo.first().is_some_and(|t| t.beat == 0.0) && p.tempo.iter().all(|t| t.bpm >= 1.0) && p.tempo.is_sorted_by(|a, b| a.beat < b.beat))?;
    sane("loop", p.loop_range.is_none_or(|l| l.0 >= 0.0 && l.1 > l.0) && p.beats_per_bar > 0)?;
    for q in &p.patterns {
        sane("pattern length", q.length > 0.0)?;
        sane("note", q.notes.iter().all(|n| n.start >= 0.0 && n.length > 0.0 && n.pitch < 128 && (1..128).contains(&n.velocity)))?;
    }
    for c in &p.clips {
        sane("clip on a track that cannot hold it", p.track(c.track)?.takes(&c.content))?;
        sane("clip", c.start >= 0.0 && c.length > 0.0 && c.offset.is_finite() && c.offset >= 0.0)?;
        if let Some(q) = c.pattern() { p.pattern(q)?; }
    }
    sane("master", p.tracks.first().is_some_and(|t| t.id == MASTER))?;
    for m in &p.tracks {
        for to in m.sends.iter().map(|s| s.to).chain(m.output) { sane("shared track", p.track(to)?.source == Source::Bus)?; }
        for q in p.runs.iter().flat_map(|r| &r.passages) { p.scene(q.scene)?; sane("length of a passage", q.beats > 0.0)?; }
        if let Some(l) = m.layer { p.layer(l)?; sane("layer of a shared track", !m.is_bus())?; }
        sane("level", m.gain_db.is_finite() && m.pan.abs() <= 1.0 && m.effects.iter().all(|e| (0.0..=1.0).contains(&e.mix)))?;
    }
    for c in &p.comments {
        sane("comment", !c.thread.is_empty() && c.spot.to > c.spot.from)?;
    }
    Ok(())
}

/// A tone as a sound file, one channel of 16 bits.
fn wav(seconds: f32) -> Vec<u8> {
    let n = (seconds * 48000.0) as u32;
    let mut b = vec![];
    b.extend(b"RIFF");
    b.extend((36 + n * 2).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend([1, 0, 1, 0]);
    b.extend(48000u32.to_le_bytes());
    b.extend(96000u32.to_le_bytes());
    b.extend([2, 0, 16, 0]);
    b.extend(b"data");
    b.extend((n * 2).to_le_bytes());
    b.extend((0..n).flat_map(|i| (((i as f32 * 0.03).sin() * 9000.0) as i16).to_le_bytes()));
    b
}

/// Recordings are only fetched when the user says so.
fn instruments_are_offered(h: &mut Hand) {
    let ask = "Download free real instruments?";
    assert!(!h.sees(ask));
    h.app.studio.ask_for("vsco-2-ce").unwrap();
    assert!(h.sees(ask) && h.sees("An assistant would like to use them."));
    h.choose("Not now");
    assert!(!h.sees(ask) && h.app.settings.offered && !h.app.studio.is_fetching());
    // A sound that needs them asks too, and one that does not is simply heard.
    let violin = h.app.studio.ready_named("Solo violin", false).unwrap();
    h.app.taste(&violin);
    assert!(h.sees("The recordings of Solo violin are not on this computer yet."));
    h.choose("Download");
    h.wait();
    assert!(kanade_studio::sources::all().iter().all(|s| s.here() == 0) && !h.sees(ask), "tests are offline, so nothing came");
    (h.app.dialogs.settings, h.app.dialogs.group) = (true, crate::dialogs::INSTRUMENTS);
    assert!(h.sees("VSCO 2 Community Edition") && h.sees("I have the zip..."));
    h.choose("Done");
}

/// The panel of an extension, what it may do, and its page in the settings.
fn an_extension_asks_first(h: &mut Hand) {
    let may = |h: &Hand| h.app.studio.kept_of(&kanade_core::extension::find("free_instruments").unwrap()).may;
    let s = h.shown();
    h.app.view(&s).tab = Some(Page::Extension(crate::panels::Name(crate::panels::lasting("free_instruments"))));
    h.rest();
    assert!(may(h).nothing(), "nothing is allowed by itself");
    h.choose("Reach github.com on the internet");
    h.choose("Allow what is ticked");
    let now = may(h);
    assert!(now.programs && now.site("api.github.com") && !now.site("github.com"), "only what was left ticked: {now:?}");
    // The panel came, and its button reaches the extension, which finds no internet here.
    h.choose("Get the newest");
    h.wait();
    assert!((0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(10)); h.find("Kanade is offline").is_some() }), "the panel says what went wrong");
    // A program that has arrived is only started when the user says so.
    let file = home().join("setup.exe");
    std::fs::write(&file, b"nothing").unwrap();
    h.app.studio.desks.arrivals.lock().unwrap().push(kanade_studio::desks::Arrival { file, title: "Koto".into(), maker: "Somebody".into(), licence: "MIT".into(), site: "example.com".into(), by: "Trial".into() });
    assert!(h.sees("Koto is here"));
    h.choose("Not now");
    assert!(!h.sees("Koto is here") && h.app.studio.desks.arrivals.lock().unwrap().len() == 1);
    // Settings, Extensions, and the page of this one.
    (h.app.dialogs.settings, h.app.dialogs.group) = (true, crate::dialogs::EXTENSIONS);
    assert!(h.sees("Start the installer"), "it still waits there");
    h.app.dialogs.extension = Some("free_instruments".into());
    h.choose("Fetch programs, such as instruments. Only you can start them");
    assert!(!may(h).programs, "taken back");
    h.choose("Done");
}

/// What is on trial is shown as it is heard: the sound, the level and an effect. The song keeps its own.
fn what_is_heard_is_shown(h: &mut Hand) {
    use kanade_core::{Author, EffectKind, Instrument, Side, Synth};
    h.app.create();
    h.rest();
    let s = h.shown();
    let (track, fx) = h.app.edit(&s, "Begin", |p| {
        let t = p.add_track("Lead", Source::Instrument(Arc::new(Instrument::Synth(Synth::default()))));
        Ok((t, p.add_effect(t, EffectKind::Saturator { drive_db: 6.0 }, None)?))
    }).unwrap();
    let ada = Author::Agent("Ada".into());
    h.app.studio.propose(s.id, &ada, "Darker", "", |p| {
        p.track_mut(track)?.source = Source::Instrument(Arc::new(kanade_core::Instrument::Sampler { zones: vec![], envelope: Default::default() }));
        p.set_level(track, -7.0)?;
        p.effect_mut(fx)?.kind = EffectKind::Saturator { drive_db: 20.0 }.into();
        Ok(())
    }).unwrap();
    h.rest();
    let s = h.shown();
    h.app.choose(&s, track);
    h.app.view(&s).tab = Some(Page::Sound);
    h.rest();
    let was = h.song();
    let line = "This sound is only proposed. Changes to it go into the idea. Disable it to see the one in your song";
    assert!(h.sees("WAVES") && !h.sees(line) && !h.sees("-7.0 dB"));
    let o = h.app.table(&s).offers[0].clone();
    assert_eq!(o.parts().len(), 3);
    let one = |side| kanade_core::Part::Side(track, side);
    h.app.turn(&s, o.idea.id, &[one(Side::Sound)], true);
    h.rest();
    assert!(h.sees(line) && !h.sees("WAVES"), "the new sound");
    // Its level is not on trial, so it is the song's.
    let there = h.app.side(&s, track, Side::Level);
    assert!(there.idea.is_none());
    h.app.turn(&s, o.idea.id, &[one(Side::Level)], true);
    h.rest();
    let there = h.app.side(&s, track, Side::Level);
    assert!(there.idea == Some(o.idea.id) && there.p.track(track).unwrap().gain_db == -7.0);
    h.app.drag(&there, "gain", "Level", |p| p.set_level(track, -9.0));
    h.rest();
    assert!(h.app.table(&s).song.as_ref().unwrap().track(track).unwrap().gain_db == -9.0 && h.song() == was);
    // The effect, in the mixer.
    h.app.turn(&s, o.idea.id, &[one(Side::Effect(fx))], true);
    let v = h.app.view(&s);
    (v.tab, v.effect) = (Some(Page::Mixer), Some(fx));
    h.rest();
    assert!(h.sees("20.0 dB") && h.sees("-9.0 dB") && h.sees("This effect is only proposed. Changes go into the idea"));
    // Disabled, all is as in the song.
    h.app.turn_all(&s, false);
    h.rest();
    assert!(h.sees("6.0 dB") && !h.sees("20.0 dB") && !h.sees("-9.0 dB"));
    h.app.view(&s).tab = Some(Page::Sound);
    h.rest();
    assert!(h.sees("WAVES") && h.song() == was);
    h.app.studio.keep_changes(s.id, &[]).unwrap();
    h.rest();
}

/// "Drone" is on, but only proposed: it opens like any other track, is heard alone, and changes to it go into its idea.
fn a_proposed_track_opens(h: &mut Hand) {
    let was = h.song();
    let tried = |h: &mut Hand| { let s = h.shown(); h.app.table(&s).song.clone().unwrap() };
    let id = tried(h).tracks.iter().find(|t| t.name == "Drone").unwrap().id;
    let chosen = |h: &mut Hand| { let s = h.shown(); h.app.view(&s).track };
    let before = chosen(h);
    // Its head, in the song.
    let name = h.find("Drone").unwrap();
    assert!(h.app.places[&Page::Playlist].contains(name), "{name:?}");
    h.rest();
    h.click(name);
    h.rest();
    assert_eq!(chosen(h), id);
    assert!(h.sees("Only proposed. What you change here changes the idea, and your song stays as it is until you keep it"));
    // Alone, with the button S, and again with the others.
    let button = |h: &mut Hand| { let all = h.all("S"); let y = name.y; all.into_iter().filter(|p| h.app.places[&Page::Playlist].contains(*p) && p.y > y).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap() };
    let at = button(h);
    h.rest();
    h.click(at);
    h.rest();
    assert!(tried(h).track(id).unwrap().solo && tried(h).tracks.iter().filter(|t| t.solo).count() == 1);
    h.click(at);
    h.rest();
    assert!(!tried(h).track(id).unwrap().solo);
    // It has no notes yet: some are written, in the idea and nowhere else.
    h.choose("Write some");
    h.rest();
    let notes = |h: &mut Hand| { let p = tried(h); p.clips.iter().filter(|c| c.track == id).map(|c| p.pattern(c.pattern().unwrap()).unwrap().notes.len()).sum::<usize>() };
    assert_eq!(notes(h), 0);
    let at = h.on(Page::Roll, 300.0, 220.0);
    h.click(at);
    h.rest();
    assert!(notes(h) == 1 && h.song() == was, "{} notes", notes(h));
    let s = h.shown();
    assert!(h.app.table(&s).on == 3 && h.app.table(&s).note.is_empty(), "it stays enabled");
    // One step back, and forth.
    h.key(egui::Key::Z, Modifiers::COMMAND);
    h.rest();
    assert!(notes(h) == 0 && h.song() == was);
    h.key(egui::Key::Y, Modifiers::COMMAND);
    h.rest();
    assert_eq!(notes(h), 1);
    // Every other part shows it too.
    for (page, text) in [(Page::Sound, "Change sound"), (Page::Mixer, "Sends"), (Page::Nodes, "+ Effect")] {
        let s = h.shown();
        h.app.view(&s).tab = Some(page);
        h.rest();
        assert!(h.sees(text) && chosen(h) == id, "{page:?}");
    }
    // An effect is put on it: that belongs to the idea as well, and is heard.
    let s = h.shown();
    let there = h.app.on(&s, id);
    crate::mixer::add_effect(&mut h.app, &there, id, "Reverb", kanade_core::EffectKind::preset("reverb").unwrap());
    h.rest();
    assert!(tried(h).track(id).unwrap().effects.len() == 1 && h.song() == was);
    // While all is off the song is as it was; afterwards one is back where one was.
    let s = h.shown();
    h.app.turn_all(&s, false);
    h.rest();
    assert!(chosen(h) != id);
    h.app.turn_all(&s, true);
    h.rest();
    assert_eq!(chosen(h), id);
    // A click on its clip, from another track, brings its notes.
    h.app.choose(&s, before);
    h.app.view(&s).tab = Some(Page::Mixer);
    h.rest();
    let (left, scale) = { let v = h.app.view(&s); (v.left, v.scale) };
    let at = pos2(h.app.places[&Page::Playlist].left() + crate::timeline::HEAD + ((1.0 - left) as f32) * scale, name.y + 6.0);
    h.click(at);
    h.click(at);
    h.rest();
    assert!(chosen(h) == id && h.app.places.contains_key(&Page::Roll) && h.song() == was);
    h.app.choose(&s, before);
    h.rest();
}

/// An assistant offers ideas: their changes are switched on and off in the song, talked about, and kept.
fn ideas_are_offered(h: &mut Hand) {
    use kanade_core::{Author, Note};
    h.app.create();
    h.rest();
    let s = h.shown();
    let (studio, ada) = (h.app.studio.clone(), Author::Agent("Ada".into()));
    let (track, pattern) = h.app.edit(&s, "Begin", |p| {
        let t = p.add_track("Lead", Source::Instrument(Arc::new(kanade_core::Instrument::Synth(Default::default()))));
        let q = p.add_pattern("Tune", 4.0);
        p.pattern_mut(q)?.notes = vec![Note::new(0.0, 1.0, 72, 90), Note::new(1.0, 1.0, 74, 90)];
        p.add_clip(t, 0.0, 4.0, kanade_core::Content::Pattern { pattern: q })?;
        Ok((t, q))
    }).unwrap();
    assert!(!h.sees("You hear your song as it is"));
    // However low the rows are, a part bears its name.
    let row = { let s = h.shown(); h.app.view(&s).row };
    for low in [26.0, 46.0, 69.0] {
        let s = h.shown();
        h.app.view(&s).row = low;
        h.rest();
        let song = h.app.places[&Page::Playlist];
        assert!(h.all("Tune").into_iter().any(|p| song.contains(p)), "rows of {low}");
    }
    { let s = h.shown(); h.app.view(&s).row = row; }
    let synth = || Source::Instrument(Arc::new(kanade_core::Instrument::Synth(Default::default())));
    studio.propose(s.id, &ada, "Higher end", "", |p| { let q = p.pattern_mut(pattern)?; q.notes[1].pitch = 79; q.notes.push(Note::new(2.0, 1.0, 81, 90)); Ok(()) }).unwrap();
    studio.propose(s.id, &ada, "Low drone", "Calm", |p| { p.add_track("Drone", synth()); p.track_mut(track)?.mute = true; Ok(()) }).unwrap();
    studio.propose(s.id, &ada, "Alone", "", |p| p.remove_track(track)).unwrap();
    let s = h.shown();
    h.app.choose(&s, track);
    h.app.view(&s).tab = Some(Page::Roll);
    h.rest();
    // The panel is there by itself, with everything off.
    for x in ["Higher end", "Low drone", "Lead: muted", "New track Drone", "Track Lead removed", "You hear your song as it is", "Ask for more ideas", "Keep my song as it is", "Higher end:  +2 -1 notes"] { assert!(h.sees(x), "{x}") }
    let was = h.song();
    let on = |h: &mut Hand| { let s = h.shown(); h.app.table(&s).on };
    assert!(on(h) == 0 && h.app.sketch(&s).is_none());
    // Notes in the piano roll: all of them on, then one of them off with a click, and on again.
    h.choose("Enable");
    let pitches = |h: &mut Hand| { let s = h.shown(); h.app.table(&s).song.as_ref().map(|p| p.pattern(pattern).unwrap().notes.iter().map(|n| n.pitch).collect::<Vec<_>>()) };
    assert_eq!(pitches(h), Some(vec![72, 79, 81]));
    let spot = |h: &mut Hand, start: f64, pitch: u8| { let s = h.shown(); let v = &h.app.view(&s).roll; let (x, y) = (54.0 + ((start - v.left) as f32 + 0.5) * v.scale, 42.0 + 38.0 + (127 - pitch) as f32 * v.row - v.top + v.row / 2.0); h.on(Page::Roll, x, y) };
    let at = spot(h, 1.0, 79);
    h.click(at);
    h.rest();
    assert_eq!(pitches(h), Some(vec![72, 74, 81]));
    assert!(h.sees("Lead, Tune: 2 new notes, 1 note gone (1 of 3 enabled)"));
    h.click(at);
    h.rest();
    assert_eq!(pitches(h), Some(vec![72, 79, 81]));
    // One switch: the one before the text. The track goes silent, but only on trial.
    let switch = |h: &mut Hand, text: &str| { let wide = |h: &mut Hand| h.find(text).unwrap(); let at = wide(h); let left = h.app.places[&Page::Ideas].left(); h.rest(); h.click(pos2(left + 12.0 + 10.0 + 15.0, at.y)); h.rest() };
    switch(h, "Lead: muted");
    assert!(on(h) == 2 && h.sees("Muted") && h.sees("You hear your song with 2 changes enabled"));
    let s = h.shown();
    let k = h.app.sketch(&s).unwrap();
    let tags: Vec<&str> = k.tags[&track].iter().map(|t| t.0.as_str()).collect();
    assert_eq!((tags, k.tracks.len(), k.tags.len()), (vec!["Muted", "+2 -1 notes"], 0, 1));
    switch(h, "New track Drone");
    assert!(on(h) == 3 && h.sees("New track"));
    a_proposed_track_opens(h);
    // Without the track, neither its notes nor its silence make sense.
    switch(h, "Track Lead removed");
    assert!(on(h) == 2 && h.sees("Removed"));
    let s = h.shown();
    assert!(h.app.table(&s).note.contains("because of a clash"));
    // Off to compare, and on again.
    h.choose("Disable all");
    h.rest();
    if on(h) != 0 { let s = h.shown(); h.app.turn_all(&s, false); }
    assert!(on(h) == 0 && !h.sees("Removed"));
    h.choose("Enable them again");
    assert_eq!(on(h), 2);
    assert_eq!(h.song(), was);
    // The mute switch of a track that is only muted on trial ends that.
    switch(h, "Lead: muted");
    assert!(on(h) == 2 && h.sees("Muted"));
    let s = h.shown();
    h.app.mute(&s, track);
    assert!(on(h) == 1 && !h.song().track(track).unwrap().mute);
    // Assistants know what is chosen and what is heard.
    let t = studio.focus_words();
    assert!(t.contains("Lead") && t.contains("New track Drone (1 note) (enabled)"), "{t}");
    h.rest();
    h.rest();
    // Not convinced: a comment goes out, and everything is as before.
    h.choose("Not convinced yet? Say what is missing");
    h.frame(vec![Event::Text("too cold".into())]);
    h.rest();
    h.choose("Send 1 comment");
    let s = h.shown();
    assert!(on(h) == 1 && h.app.table(&s).talk.len() == 1 && h.sees("Ask for more ideas"));
    // Kept, the panel goes, and it is one step back.
    h.choose("Keep 1 change");
    h.rest();
    assert!(h.song().tracks.iter().any(|t| t.name == "Drone") && h.song().track(track).is_ok() && studio.proposals(s.id).is_empty());
    assert!(!h.app.layout.has(Page::Ideas) && !h.sees("You hear your song as it is"));
    let s = h.shown();
    s.song.lock().undo();
    assert_eq!(h.song(), was);
    // Two that are left there for the random part, one of them on.
    for n in ["Two", "Three"] { studio.propose(s.id, &ada, n, "", |p| { let q = p.pattern_mut(pattern)?; q.notes.push(Note::new(3.0, 1.0, if n == "Two" { 60 } else { 84 }, 90)); q.notes.remove(0); p.track_mut(track)?.pan = 0.3; Ok(()) }).unwrap() }
    h.rest();
    let s = h.shown();
    let o = h.app.table(&s).offers[0].clone();
    h.app.turn(&s, o.idea.id, &o.parts(), true);
    h.rest();
}

#[test]
fn a_person_can_make_a_song_and_a_random_one_breaks_nothing() {
    let folder = std::env::temp_dir().join(format!("kanade-window-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // The only test here, so nothing else reads these at the same time.
    unsafe {
        std::env::set_var("KANADE_HOME", &folder);
        if std::env::var_os("KANADE_SILENT").is_none() { std::env::set_var("KANADE_SILENT", "1") }
        std::env::set_var("KANADE_OFFLINE", "1");
        std::env::set_var("KANADE_FL", "none");
        std::env::set_var("KANADE_ASSISTANTS", "none");
    }
    let ctx = Context::default();
    let app = App::new(&ctx, Studio::new(&home()), kanade_core::fail("alone"), vec![]);
    let mut h = Hand { app, ctx, time: 0.0, at: Pos2::ZERO, keys: Modifiers::NONE };
    h.frame(vec![]);
    h.app.create();
    h.rest();

    // "+ Track" and its first choice: a track with a synth, and a part to write in.
    let empty = h.on(Page::Playlist, 276.0, 88.0);
    h.click(h.on(Page::Playlist, 60.0, 73.0));
    h.rest();
    h.click(h.on(Page::Playlist, 60.0, 106.0));
    h.rest();
    let p = h.song();
    assert_eq!((p.rows().count(), p.patterns.len(), p.clips.len()), (1, 1, 1), "choosing a sound makes a track with a part");
    let s = h.shown();
    assert!(h.app.view(&s).pattern == Some(p.patterns[0].id) && h.app.places.contains_key(&Page::Roll), "and opens it");
    let note = |h: &Hand, i: usize| h.on(Page::Roll, 330.0 + 120.0 * i as f32, 170.0);
    for i in 0..3 {
        h.click(note(&h, i));
        h.rest();
    }
    let p = h.song();
    assert_eq!(p.patterns[0].notes.len(), 3, "each click adds a note");
    assert!(p.patterns[0].notes.iter().all(|n| n.pitch == p.patterns[0].notes[0].pitch));
    // Up one octave with the keyboard, then one of them down by hand.
    h.key(egui::Key::A, Modifiers::COMMAND);
    h.key(egui::Key::ArrowUp, Modifiers::SHIFT);
    let q = h.song();
    assert_eq!(q.patterns[0].notes[0].pitch, p.patterns[0].notes[0].pitch + 12, "Shift+Up is one octave");
    h.key(egui::Key::Z, Modifiers::COMMAND);
    assert_eq!(h.song().patterns, p.patterns, "Ctrl+Z takes it back");
    // A right click removes a note.
    h.go(note(&h, 0) + vec2(2.0, 0.0));
    h.press(PointerButton::Secondary, true);
    h.press(PointerButton::Secondary, false);
    assert_eq!(h.song().patterns[0].notes.len(), 2, "a right click removes a note");

    // A click on a ready-made sound plays it beside the song, and changes nothing. Another click stops it.
    let before = h.song();
    h.app.browser.open_groups(&["Keys"]);
    h.rest();
    let first = h.find("Electric piano").expect("it is in the group of keys");
    h.click(first);
    h.wait();
    let piano = h.app.studio.ready_named("Electric piano", false).unwrap();
    assert_eq!(h.app.preview.as_ref().unwrap().path, crate::app::taste_of(&piano));
    let playing = |h: &Hand, want: bool| (0..100).any(|_| { std::thread::sleep(std::time::Duration::from_millis(10)); h.app.preview.as_ref().unwrap().live.status().playing == want });
    assert!(playing(&h, true));
    assert!(Arc::ptr_eq(&before, &h.song()));
    h.rest();
    h.click(first);
    h.wait();
    assert!(playing(&h, false));
    h.choose("Keys");
    assert!(!h.sees("Electric piano"));
    // A collection has a folder for each family of instruments.
    let real = &kanade_studio::sources::all()[0].title;
    h.choose(real);
    assert!(h.sees("Strings") && !h.sees("Solo violin"));
    h.choose("Strings");
    assert!(h.sees("Solo violin"));
    h.choose(real);
    assert!(!h.sees("Solo violin"));
    // From the browser: a new track below all others.
    let first = h.song().clips[0].id;
    let synth = h.on(Page::Browser, 60.0, 89.0);
    let below = h.on(Page::Playlist, 400.0, 0.0);
    h.drag(synth, pos2(below.x, h.app.places[&Page::Playlist].bottom() - 6.0));
    h.rest();
    let p = h.song();
    assert_eq!((p.rows().count(), p.clips.len()), (2, 2), "an instrument dropped below the tracks makes one");

    // Dragging the clip moves it by whole steps, as one entry in the history.
    let clip = p.clip(first).unwrap().clone();
    let s = h.shown();
    let (left, scale) = { let v = h.app.view(&s); (v.left as f32, v.scale) };
    let lane = h.app.places[&Page::Playlist].left() + 190.0;
    let x = lane + (clip.start as f32 - left) * scale + 20.0;
    let y = empty.y;
    h.drag(pos2(x, y), pos2(x + 32.0 * scale, y + 64.0));
    h.rest();
    let p = h.song();
    assert_eq!(p.clip(clip.id).unwrap().track, p.rows().nth(1).unwrap().id, "the clip went to the next track");
    assert_eq!(clip_start(&p, clip.id), clip.start + 32.0);
    h.key(egui::Key::Z, Modifiers::COMMAND);
    assert_eq!(clip_start(&h.song(), clip.id), clip.start, "one Ctrl+Z puts it back");

    // C cuts it where the mouse is, and its left edge can be pulled.
    h.rest();
    h.go(pos2(lane + (8.0 - left) * scale, y));
    h.key(egui::Key::C, Modifiers::NONE);
    let p = h.song();
    assert_eq!((p.clips.len(), p.clip(first).unwrap().length), (3, 8.0), "C cuts");
    h.key(egui::Key::Z, Modifiers::COMMAND);
    h.rest();
    h.drag(pos2(lane + 2.0 - left * scale, y), pos2(lane + 2.0 + (4.0 - left) * scale, y));
    let c = h.song().clip(first).unwrap().clone();
    assert_eq!((c.start, c.length, c.offset), (4.0, 12.0, 4.0), "the left edge hides the beginning");
    h.key(egui::Key::Z, Modifiers::COMMAND);
    h.rest();

    // Shift and a drag choose a part of the track, to comment on.
    h.keys = Modifiers::SHIFT;
    h.drag(pos2(lane + (4.0 - left) * scale, y + 20.0), pos2(lane + (12.0 - left) * scale, y - 20.0));
    h.keys = Modifiers::NONE;
    h.rest();
    let s = h.shown();
    assert_eq!(h.app.view(&s).area, Some((4.0, 12.0, vec![clip.track])));
    // The button stands under the choice when there is no room above.
    h.click(pos2(lane + (4.0 - left) * scale + 30.0, h.on(Page::Playlist, 0.0, 56.0).y + 64.0 + 13.0));
    h.rest();
    h.rest();
    h.frame(vec![Event::Text("Softer here".into())]);
    h.key(egui::Key::Enter, Modifiers::COMMAND);
    let p = h.song();
    assert_eq!(p.comments.len(), 1, "the comment is written");
    let c = &p.comments[0];
    assert_eq!((c.spot.from, c.spot.to, &c.spot.tracks, c.thread[0].text.as_str(), &c.thread[0].agent), (4.0, 12.0, &vec![clip.track], "Softer here", &None));

    // A recording gets a track of its own, where it can be cut and turned round.
    let sound = folder.join("tone.wav");
    std::fs::write(&sound, wav(2.0)).unwrap();
    let s = h.shown();
    crate::timeline::place_recording(&mut h.app, &s, sound, 0.0, usize::MAX);
    h.wait();
    let p = h.song();
    let piece = p.clips.iter().find(|c| c.pattern().is_none()).expect("the recording").clone();
    assert!(p.track(piece.track).unwrap().source == Source::Recordings);
    let s = h.shown();
    crate::timeline::cut(&mut h.app, &s, &[piece.id], 1.0);
    let s = h.shown();
    crate::timeline::turn(&mut h.app, &s, &[piece.id]);
    let p = h.song();
    let c = p.clip(piece.id).unwrap();
    // Two seconds are four beats here: the first beat, turned, skips the three after it.
    assert!((c.length - 1.0).abs() < 1e-6 && (c.offset - 3.0).abs() < 1e-3, "{c:?}");
    h.rest();

    // Space repeats the pattern while one works in the piano roll...
    let s = h.shown();
    h.app.choose(&s, clip.track);
    h.app.view(&s).tab = Some(Page::Roll);
    h.rest();
    s.live.ready();
    let place = h.on(Page::Roll, 400.0, 170.0);
    h.click(place);
    h.key(egui::Key::Space, Modifiers::NONE);
    std::thread::sleep(std::time::Duration::from_millis(400));
    if !s.live.status().device.is_empty() {
        assert!(s.live.status().alone.is_some(), "the pattern plays alone");
        h.key(egui::Key::Space, Modifiers::NONE);
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    h.key(egui::Key::Z, Modifiers::COMMAND);
    // The sound editor: the synth becomes nodes...
    let s = h.shown();
    h.app.layout.take_out(Page::Mixer);
    crate::nodes::open(&mut h.app, &s, clip.track);
    h.rest();
    let r = h.app.places[&Page::Nodes];
    h.click(r.center() + vec2(-206.0, 34.0));
    h.rest();
    h.wait();
    h.rest();
    let patch = |h: &mut Hand| crate::nodes::patch_of(&h.song(), clip.track).map(|x| x.0);
    let before = patch(&mut h).expect("the synth is made of nodes now");
    // ...a double click on the canvas and a word add one...
    let free = r.right_bottom() - vec2(420.0, 70.0);
    h.click(free);
    h.click(free);
    h.frame(vec![]);
    h.frame(vec![Event::Text("hiss".into())]);
    h.key(egui::Key::Enter, Modifiers::NONE);
    h.rest();
    let x = patch(&mut h).unwrap();
    assert_eq!(x.parts.len(), before.parts.len() + 1, "a node more");
    let new = x.parts.last().unwrap().name.clone();
    // ...a wire leads from it to what is heard, where something is already...
    let s = h.shown();
    let (from, to) = (crate::nodes::spot(&h.app, &s, &new, None), crate::nodes::spot(&h.app, &s, "@out", Some("left")));
    h.drag(from, to);
    h.frame(vec![]);
    h.rest();
    // (The question may stand a little higher near the edge of the window.)
    h.click(to + vec2(100.0, 21.0));
    h.rest();
    let x = patch(&mut h).unwrap();
    assert!(x.out.text().contains(&new) && x.out.names().len() > 1, "both are heard: {}", x.out.text());
    // ...pulled off its socket it is gone...
    let s = h.shown();
    let to = crate::nodes::spot(&h.app, &s, "@out", Some("left"));
    h.drag(to, to - vec2(30.0, 90.0));
    h.rest();
    assert!(!patch(&mut h).unwrap().out.names().contains(&new), "{:?}", patch(&mut h).unwrap().out);
    // ...a node moves with the mouse, takes no other along, and goes with Delete. All of it can be taken back.
    let s = h.shown();
    let at = crate::nodes::spot(&h.app, &s, &new, Some(""));
    h.drag(at, at - vec2(60.0, 0.0));
    h.rest();
    let x = patch(&mut h).unwrap();
    assert_eq!(x.places.len(), x.nodes().count() + 2);
    let s = h.shown();
    let now = crate::nodes::spot(&h.app, &s, &new, Some(""));
    assert!((now - at + vec2(60.0, 0.0)).length() < 3.0, "{at} {now}");
    h.key(egui::Key::Delete, Modifiers::NONE);
    assert_eq!(patch(&mut h).unwrap().parts, before.parts);
    h.key(egui::Key::Z, Modifiers::COMMAND);
    assert_eq!(patch(&mut h).unwrap(), x);
    // A frame drawn over everything chooses it. Copied and pasted, all is there twice, and what is heard stays the same.
    let r = h.app.places[&Page::Nodes];
    h.drag(r.min + vec2(4.0, 46.0), r.max - vec2(4.0, 50.0));
    h.rest();
    let nodes = x.nodes().count();
    assert_eq!(h.app.nodes.chosen.len(), nodes + 2, "all of them, with the note and what is heard");
    h.frame(vec![Event::Copy]);
    h.frame(vec![Event::Paste("just words".into())]);
    assert_eq!(patch(&mut h).unwrap(), x, "words are no nodes");
    let text = h.app.nodes.copied.clone().unwrap();
    h.frame(vec![Event::Paste(text.clone())]);
    let y = patch(&mut h).unwrap();
    assert_eq!((y.nodes().count(), &y.out), (nodes * 2, &x.out));
    assert_eq!(h.app.nodes.chosen.len(), nodes, "the new ones are chosen");
    h.key(egui::Key::Z, Modifiers::COMMAND);
    // The same into a second track with this sound, which leaves the first one alone.
    let s = h.shown();
    let second = crate::timeline::copy_track(&mut h.app, &s, clip.track, false).unwrap();
    h.rest();
    h.frame(vec![Event::Paste(text)]);
    let p = h.song();
    let (one, two) = (crate::nodes::patch_of(&p, clip.track).unwrap().0, crate::nodes::patch_of(&p, second).unwrap().0);
    assert_eq!((one, two.nodes().count()), (x, nodes * 2));
    for _ in 0..2 { h.key(egui::Key::Z, Modifiers::COMMAND) }
    assert!(h.song().track(second).is_err());
    let s = h.shown();
    h.app.choose(&s, clip.track);
    h.app.layout = Default::default();
    h.rest();
    // Parts of the window go to windows of their own and come back.
    for t in crate::dock::ALL {
        h.app.layout.take_out(t);
        h.rest();
        h.app.layout.hide(t);
        h.rest();
        assert!(!h.app.places.contains_key(&t));
        h.app.layout.reveal(&h.ctx.clone(), t);
        h.rest();
        assert!(h.app.places.contains_key(&t), "{t:?} comes back");
    }
    h.app.layout = Default::default();
    let s = h.shown();
    h.app.choose(&s, clip.track);
    h.rest();
    // The random part should reach the settings too, but not real folders.
    let empty = h.on(Page::Playlist, 700.0, 88.0);
    h.click(empty);

    // ...and the song otherwise.
    let s = h.shown();
    assert_eq!(s.live.ready(), Vec::<String>::new());
    h.key(egui::Key::Space, Modifiers::NONE);
    std::thread::sleep(std::time::Duration::from_millis(400));
    if !s.live.status().device.is_empty() {
        assert!(s.live.status().playing, "Space plays");
        h.key(egui::Key::Space, Modifiers::NONE);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!s.live.status().playing, "Space stops");
    }

    // The export dialog writes a file.
    h.app.dialogs.start_export(&s);
    h.rest();
    h.rest();
    h.app.dialogs.press_export();
    h.wait();
    let made = std::fs::metadata(folder.join(format!("{}.wav", s.p.name))).expect("the exported file");
    assert!(made.len() > 10_000);
    h.key(egui::Key::Escape, Modifiers::NONE);
    h.rest();
    assert!(!h.app.dialogs.open(), "Escape closes the dialog");

    // Ctrl+S saves.
    h.key(egui::Key::S, Modifiers::COMMAND);
    h.wait();
    assert!(!s.song.lock().is_dirty() && folder.join(format!("{}.kanade", s.p.name)).exists());

    what_is_heard_is_shown(&mut h);
    ideas_are_offered(&mut h);

    // Now anything, anywhere.
    let mut n: u64 = std::env::var("KANADE_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(7);
    println!("seed {n}");
    let mut next = |below: u32| {
        n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((n >> 33) % below as u64) as u32
    };
    let steps: u32 = std::env::var("KANADE_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(1500);
    use egui::Key::*;
    let keys = [Delete, D, C, V, X, A, Z, Y, Q, Space, Home, ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Escape, Enter, N, S, B, E, L, M, Tab, Num1, Num2, F2];
    let mut changes = 0;
    for step in 0..steps {
        let any = pos2(next(1440) as f32, next(900) as f32);
        let near = pos2((h.at.x + next(120) as f32 - 60.0).clamp(0.0, 1439.0), (h.at.y + next(80) as f32 - 40.0).clamp(0.0, 899.0));
        let to = if next(3) == 0 { near } else { any };
        h.keys = [Modifiers::NONE, Modifiers::NONE, Modifiers::NONE, Modifiers::COMMAND, Modifiers::SHIFT, Modifiers::ALT][next(6) as usize];
        match next(20) {
            0..7 => h.click(to),
            7 => { h.click(to); h.click(to) }
            8..13 => h.drag(any, to),
            13 | 14 => { h.go(to); h.press(PointerButton::Secondary, true); h.press(PointerButton::Secondary, false) }
            15 => { h.go(to); let e = Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0.0, next(7) as f32 - 3.0), modifiers: h.keys, phase: TouchPhase::Move, source: MouseWheelSource::Wheel }; h.frame(vec![e]) }
            16 => h.frame(vec![Event::Text(["a", "7", "-1", "é", " "][next(5) as usize].into())]),
            _ => h.key(keys[next(keys.len() as u32) as usize], h.keys),
        }
        h.keys = Modifiers::NONE;
        if next(4) == 0 { h.rest() }
        if next(40) == 0 {
            let tab = crate::dock::ALL[next(crate::dock::ALL.len() as u32) as usize];
            if let Some(s) = h.app.shown() { h.app.view(&s).tab = Some(tab) }
        }
        if h.app.shown().is_none() { h.app.create() }
        if step % 50 == 0 {
            for s in h.app.studio.workspace.songs() {
                let p = s.project();
                changes = changes.max(s.lock().revision());
                check(&p).unwrap_or_else(|e| panic!("step {step} left a broken song: {e}"));
            }
        }
    }
    h.wait();
    println!("{changes} changes, {} songs", h.app.studio.workspace.songs().len());
    h.app.dialogs = Default::default();
    // The mess may have left parts too small to read.
    h.app.layout = Default::default();
    h.app.create();
    h.rest();
    instruments_are_offered(&mut h);
    an_extension_asks_first(&mut h);
    // Every step can be taken back, down to where the song began, and done again.
    for s in h.app.studio.workspace.songs() {
        let mut s = s.lock();
        // The random keys may have left it in the middle of its history.
        while s.redo().is_some() {}
        let end = s.project().clone();
        let mut back = 0;
        while s.undo().is_some() { back += 1 }
        while s.redo().is_some() { back -= 1 }
        assert!(back == 0 && *s.project() == end, "undo and redo return to the same song");
    }
    assert!(h.app.studio.workspace.songs().iter().all(|s| s.project().track(MASTER).is_ok()));
    drop(h);
    let _ = std::fs::remove_dir_all(&folder);
}
