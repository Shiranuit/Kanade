//! A panel that helps with composing: chords to try, and things in the notes worth a second look.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use eframe::egui::*;
use kanade_core::compose::{self, Advice};
use kanade_core::theory::{self, Chord, Key};
use kanade_core::{Content, Id, Instrument, Note, SongId, Synth};
use kanade_studio::check::{self, Finding, Wish};

use crate::app::{App, Shown, Tab};
use crate::look::*;

#[derive(Default)]
pub struct Helper {
    row: Vec<Chord>,
    mood: usize,
    /// The pattern that is put beside the tune.
    beside: Option<Id>,
    style: usize,
    /// Voices far apart, as in an orchestra.
    open: bool,
    /// Which voice is written: 0 for all, 1 for the highest of four.
    voice: usize,
    /// Place in [`PACES`].
    pace: usize,
    /// For the pattern and version of the song they were made from.
    advice: Option<(Id, u64, Arc<Vec<Advice>>)>,
    /// The last look over the song, and the version it was about.
    found: Option<(SongId, u64, Arc<Vec<Finding>>)>,
    checking: Option<Arc<AtomicU32>>,
}

/// Beats between the notes of a style.
const PACES: [(&str, Option<f64>); 6] = [("Usual pace", None), ("4 notes a beat", Some(0.25)), ("3 notes a beat", Some(1.0 / 3.0)), ("2 notes a beat", Some(0.5)), ("1 note a beat", Some(1.0)), ("1 note in 2 beats", Some(2.0))];
const VOICES: [&str; 5] = ["All voices", "Highest voice only", "Second voice only", "Third voice only", "Lowest voice only"];

/// Looks the whole song over, and shows here what stands out.
pub fn check(app: &mut App, s: &Shown) {
    if app.helper.checking.is_some() { return }
    app.view(s).tab = Some(Tab::Helper);
    let progress = Arc::new(AtomicU32::new(0));
    app.helper.checking = Some(progress.clone());
    let (studio, id, version, ctx) = (app.studio.clone(), s.id, s.song.lock().revision(), app.ctx.clone());
    app.work("Checking the song", move || Ok(check::check(&studio, id, &Wish::default(), |x| { progress.store((x * 1000.0) as u32, Relaxed); ctx.request_repaint(); true })), move |app, found| {
        app.helper.checking = None;
        match found { Ok(list) => app.helper.found = Some((id, version, Arc::new(list))), Err(e) => app.toast(e.0, true) }
    });
}

fn findings(app: &mut App, ui: &mut Ui, s: &Shown) {
    let t = th();
    title(ui, "THE WHOLE SONG");
    if let Some(p) = &app.helper.checking {
        ui.add(ProgressBar::new(p.load(Relaxed) as f32 / 1000.0).fill(t.accent).desired_height(8.0));
        return;
    }
    let found = app.helper.found.as_ref().filter(|f| f.0 == s.id).map(|f| (f.1, f.2.clone()));
    ui.horizontal_wrapped(|ui| {
        if ui.add(Button::new(if found.is_some() { "Check again" } else { "Check the song" }).shortcut_text("F9")).on_hover_text("Plays it silently and looks for faults: too loud, hidden or silent tracks, notes that rub, loops that click").clicked() { check(app, s) }
        if found.as_ref().is_some_and(|f| f.0 != s.song.lock().revision()) { ui.label(RichText::new("The song has changed since").color(t.faint).size(11.5)); }
    });
    let Some((_, list)) = found else { return };
    if list.is_empty() { ui.label(RichText::new("Nothing stands out.").color(GOOD).size(12.0)); }
    for (must, head) in [(true, "Must be fixed"), (false, "Worth a look")] {
        if !list.iter().any(|f| f.must == must) { continue }
        ui.label(RichText::new(head).size(12.0).family(bold()).color(if must { BAD } else { t.text }));
        for f in list.iter().filter(|f| f.must == must) {
            let x = ui.add(Label::new(RichText::new(&f.text).color(if must { WARM } else { t.dim }).size(12.0)).wrap().sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Click to go there. Right-click for more");
            let Some(spot) = &f.spot else { continue };
            if x.clicked() { crate::comments::go(app, s, spot) }
            x.context_menu(|ui| if ui.button("Ask for help in a comment...").on_hover_text("Starts a comment there, for your assistant to read").clicked() {
                crate::comments::start_with(app, s, spot.clone(), &f.text);
                ui.close();
            });
        }
    }
}

/// Sounds chords one after another, without holding up the window.
fn hear(s: &Shown, track: Id, chords: Vec<Chord>, seconds: f64) {
    let live = s.live.clone();
    if live.status().playing { live.stop() }
    std::thread::spawn(move || {
        let Ok(notes) = compose::play_chords(&chords, &compose::Playing { beats: 1.0, velocity: 84, ..Default::default() }) else { return };
        for i in 0..chords.len() {
            let now: Vec<u8> = notes.iter().filter(|n| n.start as usize == i).map(|n| n.pitch).collect();
            now.iter().for_each(|p| live.key(track, *p, Some(0.66)));
            std::thread::sleep(Duration::from_secs_f64(seconds * 0.94));
            now.iter().for_each(|p| live.key(track, *p, None));
            std::thread::sleep(Duration::from_secs_f64(seconds * 0.06));
        }
    });
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).size(10.0).family(bold()).color(th().faint));
}

fn chip(ui: &mut Ui, text: &str, strong: bool) -> Response {
    let t = th();
    ui.add(Button::new(RichText::new(text).size(12.5)).fill(if strong { mix(t.accent, t.bg, 0.7) } else { lift(t.raised, 8) }).min_size(vec2(34.0, 24.0)))
}

pub fn show(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown) {
    ui.painter().rect_filled(r, 0.0, th().panel);
    let channel = app.player(s);
    let pattern = app.view(s).pattern.and_then(|q| s.p.pattern(q).ok()).cloned();
    let bar = s.p.beats_per_bar as f64;
    let notes: Vec<Note> = pattern.as_ref().map_or(vec![], |q| q.notes.clone());
    // Drums tell no key, so the rest of the song has to.
    let drums = channel.and_then(|t| s.p.track(t).ok()?.instrument()).is_some_and(|i| i.is_drums());
    let guessed = || theory::guess_keys(&if notes.is_empty() || drums { kanade_core::midi::heard(&s.p) } else { notes.clone() }).first().map(|k| k.0);
    let key: Key = s.p.key.or_else(guessed).unwrap_or(Key { root: 0, scale: theory::Scale::Major });
    let flats = key.flats();
    let names = |c: &[Chord]| c.iter().map(|c| c.name(flats)).collect::<Vec<_>>().join("  ");
    let mut c = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 4.0))).id_salt("helper"));
    ScrollArea::vertical().auto_shrink(false).show(&mut c, |ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
        if s.p.key.is_none() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(if notes.is_empty() || drums { "The song has no key yet." } else { "This sounds like" }).color(th().dim).size(12.0));
                if ui.button(format!("Use {}", key.name())).on_hover_text("A key is the family of notes that sound at home together").clicked() { app.edit(s, "Set the key", |p| { p.key = Some(key); Ok(()) }); }
            });
        }

        findings(app, ui, s);

        // --- chords
        title(ui, "CHORDS");
        let moods = compose::moods();
        ui.horizontal_wrapped(|ui| {
            ComboBox::from_id_salt("mood").width(96.0).selected_text(moods[app.helper.mood.min(moods.len() - 1)]).show_ui(ui, |ui| for (i, m) in moods.iter().enumerate() { ui.selectable_value(&mut app.helper.mood, i, *m); });
            if ui.add_enabled(!notes.is_empty(), Button::new("For my melody")).on_hover_text("Finds chords that suit the notes in the piano roll, one for each bar").clicked() && let Some(q) = &pattern {
                app.helper.row = compose::harmonize(&notes, key, q.length, bar);
            }
        });
        for row in compose::rows(key, moods.get(app.helper.mood).copied()) {
            let on = app.helper.row == row.chords;
            let x = ui.add(Button::selectable(on, RichText::new(names(&row.chords)).size(12.5)).min_size(vec2(ui.available_width(), 24.0)).truncate()).on_hover_text(format!("{}\nClick to hear and choose it", row.name));
            if x.clicked() {
                if let Some(c) = channel { hear(s, c, row.chords.clone(), 0.7) }
                app.helper.row = row.chords;
            }
        }

        // --- the chosen row
        title(ui, "YOUR ROW");
        let mut out = None;
        ui.horizontal_wrapped(|ui| {
            if app.helper.row.is_empty() { ui.label(RichText::new("Choose a row above, or begin with one of these:").color(th().dim).size(12.0)); }
            for (i, c) in app.helper.row.clone().iter().enumerate() {
                let x = chip(ui, &c.name(flats), true).on_hover_text("Click to hear it. Right-click to take it out");
                if x.clicked() && let Some(ch) = channel { hear(s, ch, vec![*c], 1.0) }
                if x.secondary_clicked() { out = Some(i) }
            }
        });
        if let Some(i) = out { app.helper.row.remove(i); }
        ui.horizontal_wrapped(|ui| {
            if !app.helper.row.is_empty() { ui.label(RichText::new("then").color(th().faint).size(12.0)); }
            for (c, why) in compose::next(key, &app.helper.row) {
                if chip(ui, &format!("+ {}", c.name(flats)), false).on_hover_text(why).clicked() {
                    app.helper.row.push(c);
                    if let Some(ch) = channel { hear(s, ch, vec![c], 1.0) }
                }
            }
        });
        if !app.helper.row.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Hear it").clicked() && let Some(c) = channel { hear(s, c, app.helper.row.clone(), 0.9) }
                if ui.button("Clear").clicked() { app.helper.row.clear() }
            });
            ComboBox::from_id_salt("style").width(ui.available_width() - 12.0).selected_text(compose::STYLES[app.helper.style].1).show_ui(ui, |ui| for (i, x) in compose::STYLES.iter().enumerate() { ui.selectable_value(&mut app.helper.style, i, x.1); });
            let h = &mut app.helper;
            if h.voice == 0 && !matches!(compose::STYLES[h.style].0, "held" | "bass" | "strum") {
                ComboBox::from_id_salt("pace").width(ui.available_width() - 12.0).selected_text(PACES[h.pace].0).show_ui(ui, |ui| for (i, x) in PACES.iter().enumerate() { ui.selectable_value(&mut h.pace, i, x.0); });
            }
            ComboBox::from_id_salt("voice").width(ui.available_width() - 12.0).selected_text(VOICES[h.voice]).show_ui(ui, |ui| for (i, x) in VOICES.iter().enumerate() { ui.selectable_value(&mut h.voice, i, *x); }).response.on_hover_text("One voice of the chords as a line of long notes. Write the highest for violins, the next for violas and so on: together they are the chords");
            ui.checkbox(&mut h.open, "Spread wide").on_hover_text("The notes of each chord lie far apart, as in an orchestra, instead of under one hand");
            if let Some(c) = channel {
                let name = s.p.track(c).map_or("", |c| c.name.as_str());
                let b = Button::new(RichText::new(format!("Write it for {name}")).color(th().on_accent).family(bold())).fill(th().accent).min_size(vec2(ui.available_width(), 28.0)).truncate();
                if ui.add(b).on_hover_text("Puts the chords into the pattern in the piano roll, one for each bar. Your notes stay").clicked() { write(app, s, false, bar) }
            }
            if ui.add(Button::new("On a track of its own").min_size(vec2(ui.available_width(), 26.0))).on_hover_text("Adds a track that plays the chords with the Kanade synth").clicked() { write(app, s, true, bar) }
        }

        // --- a look over the notes
        title(ui, "A LOOK OVER YOUR NOTES");
        let Some(q) = pattern.filter(|q| !q.notes.is_empty()) else {
            ui.label(RichText::new("Write some notes in the piano roll, and what could be better shows up here.").color(th().dim).size(12.0));
            return;
        };
        let version = s.song.lock().revision();
        let mine = channel.unwrap_or(0);
        if app.helper.advice.as_ref().is_none_or(|a| (a.0, a.1) != (q.id, version)) {
            // Together with what the other tracks play meanwhile, but only what concerns this one.
            let mut all: Vec<(Id, Note)> = q.notes.iter().map(|n| (mine, *n)).collect();
            all.extend(crate::roll::others(app, s, &q));
            let mut list = compose::look_over(&all, s.p.key, q.length, bar, s.p.bpm());
            list.retain(|a| a.notes.is_empty() || a.notes.iter().any(|n| n.0 == mine));
            app.helper.advice = Some((q.id, version, Arc::new(list)));
        }
        let list = app.helper.advice.as_ref().map(|a| a.2.clone()).unwrap_or_default();
        if list.is_empty() { ui.label(RichText::new("Nothing stands out.").color(GOOD).size(12.0)); }
        for a in list.iter().take(30) {
            let ink = if a.taste { th().dim } else { WARM };
            let x = ui.add(Label::new(RichText::new(if a.notes.is_empty() { a.text.clone() } else { format!("Bar {}: {}", (a.beat / bar) as u32 + 1, a.text) }).color(ink).size(12.0)).wrap().sense(Sense::click()));
            if !a.notes.is_empty() && x.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Click to choose these notes in the piano roll").clicked() {
                let v = app.view(s);
                v.tab = Some(Tab::Roll);
                v.roll.left = (a.beat - bar).max(0.0);
                v.roll.chosen = a.notes.iter().filter(|n| n.0 == mine).map(|n| n.1).collect();
            }
        }
        // --- the notes as a line
        let Some(tune) = kanade_core::tune::Tune::of(&q.notes) else { return };
        title(ui, "YOUR TUNE");
        let small = |ui: &mut Ui, text: &str| { ui.add(Label::new(RichText::new(text).color(th().dim).size(12.0)).wrap()); };
        for l in tune.words(flats).lines() { small(ui, &(l[..1].to_uppercase() + &l[1..])) }
        let others: Vec<_> = s.p.patterns.iter().filter(|x| x.id != q.id).collect();
        if others.is_empty() { return }
        let beside = app.helper.beside.and_then(|b| others.iter().find(|x| x.id == b));
        ui.horizontal(|ui| {
            ui.label(RichText::new("Beside").size(12.0));
            ComboBox::from_id_salt("tune beside").width(ui.available_width() - 12.0).truncate().selected_text(beside.map_or("another tune", |x| x.name.as_str())).show_ui(ui, |ui| for x in &others { ui.selectable_value(&mut app.helper.beside, Some(x.id), &x.name); })
        }).response.on_hover_text("Do two themes really differ? Does an idea return? In any key, at any speed");
        if let Some(x) = beside {
            match kanade_core::tune::Tune::of(&x.notes) {
                Some(b) => for l in tune.alike(&b).words().lines() { small(ui, &(l[..1].to_uppercase() + &l[1..])) },
                None => small(ui, "That one has too few notes."),
            }
        }
        ui.add_space(16.0);
    });
}

fn write(app: &mut App, s: &Shown, own: bool, bar: f64) {
    let row = app.helper.row.clone();
    let voice = (app.helper.voice > 0).then_some(app.helper.voice);
    let how = compose::Playing { style: compose::STYLES[app.helper.style].0, beats: bar, velocity: 80, open: app.helper.open, voice, voices: voice.map(|_| 4), every: PACES[app.helper.pace].1, ..Default::default() };
    let now = app.view(s).pattern.filter(|q| !own && s.p.pattern(*q).is_ok());
    let on = app.player(s).filter(|_| !own);
    // Beside what one is working on.
    let start = app.view(s).pattern.and_then(|q| s.p.clips.iter().find(|c| c.pattern() == Some(q))).map_or(0.0, |c| c.start);
    let done = app.edit(s, "Write chords", |p| {
        let notes = compose::play_chords(&row, &how)?;
        let length = row.len() as f64 * bar;
        let track = match on { Some(t) => t, None => p.add_instrument("Chords", Instrument::Synth(Synth::default())) };
        let pattern = match now {
            Some(q) => q,
            None => {
                let name = p.free_name(&p.track(track)?.name.clone());
                let q = p.add_pattern(&name, length);
                p.add_clip(track, start, length, Content::Pattern { pattern: q })?;
                q
            }
        };
        let q = p.pattern_mut(pattern)?;
        let whole = q.length;
        q.notes.extend(notes);
        q.sort();
        if length > whole {
            q.length = length;
            p.clips.iter_mut().filter(|c| c.length == whole && c.pattern() == Some(pattern)).for_each(|c| c.length = length);
        }
        Ok((track, pattern))
    });
    if let Some((track, pattern)) = done {
        let v = app.view(s);
        (v.track, v.pattern, v.tab, v.roll.fitted) = (track, Some(pattern), Some(Tab::Roll), false);
    }
}
