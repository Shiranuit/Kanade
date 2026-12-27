//! What the chosen track sounds like, and the ways to give it a sound.

use std::path::{Path, PathBuf};

use eframe::egui::*;
use kanade_core::theory::note_name;
use kanade_core::{Content, Envelope, Id, Instrument, MASTER, Project, Result, Side, Source, Synth, Track, Wave, Zone};
use kanade_studio::mapping;

use crate::files::FileDialog;
use crate::app::{App, Gift, Shown, Tab};
use crate::dialogs::Rename;
use crate::look::*;
use crate::{mixer, timeline};

/// An empty part for a new track, ready to be written in.
fn first_part(p: &mut Project, track: Id, start: f64) -> Result<(Id, Id)> {
    let name = p.free_name(&p.track(track)?.name.clone());
    let length = p.beats_per_bar as f64 * 4.0;
    let pattern = p.add_pattern(&name, length);
    Ok((pattern, p.add_clip(track, start, length, Content::Pattern { pattern })?))
}

/// Adds a track that plays an instrument, ready to be written for.
pub fn add(app: &mut App, s: &Shown, name: &str, instrument: Instrument) {
    add_at(app, s, name, instrument, 0.0)
}
fn add_at(app: &mut App, s: &Shown, name: &str, instrument: Instrument, start: f64) {
    // These hold many sounds, so one is chosen first.
    let tab = if matches!(instrument, Instrument::Plugin(_) | Instrument::SoundFont { .. }) { Tab::Sound } else { Tab::Roll };
    let made = app.edit(s, &format!("Add {name}"), |p| {
        let track = p.add_instrument(name, instrument);
        Ok((track, first_part(p, track, start)?))
    });
    if let Some((track, (pattern, clip))) = made {
        let v = app.view(s);
        (v.track, v.effect, v.pattern, v.clips, v.tab, v.roll.fitted) = (track, None, Some(pattern), [clip].into(), Some(tab), false);
    }
}

/// Adds a track without an instrument.
pub fn add_empty(app: &mut App, s: &Shown, name: &str, source: Source) {
    let shared = source == Source::Bus;
    if let Some(id) = app.edit(s, "Add a track", |p| Ok(p.add_track(name, source))) {
        let v = app.view(s);
        (v.track, v.effect) = (id, None);
        if shared {
            v.tab = Some(Tab::Mixer);
            app.dialogs.rename = Some(Rename::Track(id, name.into()));
        }
    }
}

/// Gives an instrument to a track that is there, or to a new one.
fn give(app: &mut App, s: &Shown, name: &str, instrument: Instrument, onto: Option<Id>) {
    let Some(track) = onto else { return add(app, s, name, instrument) };
    if app.edit(s, &format!("Change the sound to {name}"), |p| p.set_sound(track, instrument)).is_some() {
        app.choose(s, track);
        app.view(s).tab = Some(Tab::Sound);
        let on = s.p.track(track).map_or("The track", |t| t.name.as_str());
        app.toast(format!("{on} plays with {name} now"), false);
    }
}

/// Something that plays notes was dropped on a track, or below them all.
pub fn take(app: &mut App, s: &Shown, gift: Gift, row: Option<&Track>, start: f64) {
    let (name, i) = match gift {
        Gift::New(name, i) => (name, i),
        Gift::Folder(f) => match recorded(&f) {
            Ok(x) => x,
            Err(e) => return app.toast(e.0, true),
        },
        _ => return,
    };
    match row.filter(|t| t.instrument().is_some()) {
        Some(t) => give(app, s, &name, i, Some(t.id)),
        None => add_at(app, s, &name, i, start),
    }
}

/// Goes to the notes of a track, making a place for them when there is none.
fn write_notes(app: &mut App, s: &Shown, track: Id) {
    let place = match s.p.clips.iter().filter(|c| c.track == track).min_by(|a, b| a.start.total_cmp(&b.start)) {
        Some(c) => c.pattern().map(|q| (q, c.id)),
        None => app.edit(s, "Add a part", |p| first_part(p, track, 0.0)),
    };
    if let Some((pattern, clip)) = place {
        let v = app.view(s);
        (v.pattern, v.clips, v.tab, v.roll.fitted) = (Some(pattern), [clip].into(), Some(Tab::Roll), false);
    }
}

/// The ways to get an instrument. `onto` changes the sound of a track that is there; without it, a new track is made.
pub fn choices(app: &mut App, ui: &mut Ui, s: &Shown, onto: Option<Id>) {
    if ui.button("Kanade synth").on_hover_text("Made of simple waves. Good for leads, basses and pads").clicked() { give(app, s, "Synth", Instrument::Synth(Synth::default()), onto) }
    ui.menu_button("Plugins", |ui| plugins(app, ui, s, onto));
    if ui.button("SoundFont...").on_hover_text("A file (.sf2) with many real instruments").clicked() { ask_font(app, onto) }
    if ui.button("Folder of recorded notes...").on_hover_text("Files with notes in their names, such as Koto_D4.wav").clicked() {
        app.work("Choosing", || FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), move |app, f| if let Some(s) = app.shown_with(onto) {
            match recorded(&f) { Ok((name, i)) => give(app, &s, &name, i, onto), Err(e) => app.toast(e.0, true) }
        });
    }
    if ui.button("Drum sounds...").on_hover_text("Choose several files. Each gets its own key, from C2 up").clicked() { ask_drums(app, onto) }
    if onto.is_none() {
        ui.separator();
        if ui.button("Recordings").on_hover_text("For samples and what you record: place, cut and change them").clicked() { add_empty(app, s, "Recordings", Source::Recordings) }
        if ui.button("Shared track").on_hover_text("Collects sound from other tracks, for example for one reverb they all use").clicked() { add_empty(app, s, "Shared", Source::Bus) }
    }
}

pub fn plugins(app: &mut App, ui: &mut Ui, s: &Shown, onto: Option<Id>) {
    ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
        let list = app.browser.plugins();
        if !list.iter().any(|x| x.instrument != Some(false)) { ui.label("No plugin instruments were found"); }
        for x in list.iter().filter(|x| x.instrument != Some(false)) {
            if ui.button(&x.name).clicked() { give(app, s, &x.name, Instrument::Plugin(x.plugin()), onto) }
        }
    });
}
pub fn ask_font(app: &mut App, onto: Option<Id>) {
    app.work("Choosing", || FileDialog::new().add_filter("SoundFont", &["sf2"]).pick_file().ok_or(kanade_core::Error(String::new())), move |app, f| if let Some(s) = app.shown_with(onto) {
        app.browser.read_font(&f);
        let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        give(app, &s, &name, Instrument::SoundFont { path: f, bank: 0, program: 0 }, onto)
    });
}
pub fn ask_drums(app: &mut App, onto: Option<Id>) {
    app.work("Choosing", || FileDialog::new().add_filter("Sound", &mapping::ENDINGS).pick_files().ok_or(kanade_core::Error(String::new())), move |app, f| if let Some(s) = app.shown_with(onto) {
        give(app, &s, "Drums", Instrument::Sampler { zones: mapping::drums(&f, 36), envelope: Envelope::default() }, onto)
    });
}

pub fn add_font(app: &mut App, s: &Shown, path: PathBuf) {
    app.browser.read_font(&path);
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    add(app, s, &name, Instrument::SoundFont { path, bank: 0, program: 0 });
}
/// Makes an instrument of a single recording.
pub fn add_sound(app: &mut App, file: PathBuf) {
    app.work("Finding its note", move || Ok((mapping::from_sound(&file)?, file)), |app, ((zone, sure), file)| {
        let Some(s) = app.shown() else { return };
        let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        app.toast(if sure { format!("{name} sounds like {}", note_name(zone.root.round() as u8, false)) } else { format!("{name} has no clear note, so it plays unchanged on C4") }, false);
        add(app, &s, &name, Instrument::Sampler { zones: vec![zone], envelope: Envelope { attack: 0.002, decay: 0.1, sustain: 1.0, release: 0.3 } });
    });
}

fn recorded(folder: &Path) -> Result<(String, Instrument)> {
    let zones = mapping::from_folder_heard(folder, None)?.0;
    // "Violin Section/susVib" says more than "susVib".
    let part = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = folder.parent().map_or(part(folder), |up| format!("{} {}", part(up), part(folder)));
    Ok((name, Instrument::Sampler { zones, envelope: Envelope { attack: 0.002, decay: 0.1, sustain: 1.0, release: 0.3 } }))
}
pub fn add_folder(app: &mut App, s: &Shown, folder: PathBuf) {
    match recorded(&folder) {
        Ok((name, i)) => add(app, s, &name, i),
        Err(e) => app.toast(e.0, true),
    }
}

/// `s` has the sound as it is heard, `song` is the song itself.
pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown, song: &Shown) {
    let t = th();
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, t.panel);
    let track = app.view(s).track;
    let Some(c) = s.p.track(track).ok().filter(|c| c.id != MASTER || s.p.rows().next().is_some()) else {
        label(&p, "Add a track first", rect.center(), Align2::CENTER_CENTER, 14.0, false, t.dim, rect.width());
        return;
    };
    let color = col(c.color);
    flat(&p, Rect::from_center_size(rect.min + vec2(20.0, 21.0), Vec2::splat(9.0)), 2.5, color);
    let name = label(&p, &c.name, rect.min + vec2(32.0, 21.0), Align2::LEFT_CENTER, 15.0, true, t.text, 220.0);
    let body = Rect::from_min_max(rect.min + vec2(12.0, 42.0), rect.max - vec2(12.0, 10.0));
    let head = Rect::from_min_size(body.min, vec2(96.0, body.height()));
    let main = Rect::from_min_max(pos2(head.right() + 10.0, body.top()), body.max);
    plate(&p, head, 9.0, t.raised, lift(t.raised, -5), Some(lift(t.line, -4)));
    // Its level belongs to the song, also while its sound is on trial.
    let (level, side) = (app.side(song, c.id, Side::Level), app.side(song, c.id, Side::Pan));
    let (mut db, mut pan) = (level.p.track(c.id).map_or(c.gain_db, |t| t.gain_db), side.p.track(c.id).map_or(c.pan, |t| t.pan));
    let cell = |i: f32| Rect::from_min_size(head.min + vec2(11.0, 10.0 + i * 92.0), vec2(74.0, 84.0));
    let a = named_knob(ui, ("level", c.id), cell(0.0), "Level", &mut db, &Range::new(-60.0, 12.0, 0.0, write_db), color).changed();
    let b = named_knob(ui, ("cpan", c.id), cell(1.0), "Pan", &mut pan, &PAN, color).changed();
    if a { app.drag(&level, &format!("level {}", c.id), &format!("Set the level of {}", c.name), |p| p.set_level(c.id, db)); }
    if b { app.drag(&side, &format!("pan {}", c.id), "Pan a track", |p| { p.track_mut(c.id)?.pan = pan; Ok(()) }); }
    let Source::Instrument(sound) = &c.source else {
        if c.source == Source::Recordings { return recordings(app, ui, main, c, s) }
        let about = if c.id == MASTER { "The whole song passes through Master. Its effects are in the mixer" } else { "A shared track has no sound of its own. It collects what other tracks send to it, and its effects are in the mixer" };
        label(&p, about, main.center() - vec2(0.0, 20.0), Align2::CENTER_CENTER, 13.0, false, t.dim, main.width());
        if button(ui, Rect::from_center_size(main.center() + vec2(0.0, 16.0), vec2(150.0, 30.0)), "to mixer", "Show in the mixer", Kind::Plain, 12.5).clicked() { app.view(s).tab = Some(Tab::Mixer) }
        return;
    };
    if button(ui, Rect::from_min_size(rect.right_top() + vec2(-142.0, 8.0), vec2(130.0, 26.0)), "write", "Write notes", Kind::Accent, 12.5).on_hover_text("Open the piano roll for this track").clicked() { let there = app.on(song, c.id); write_notes(app, &there, c.id) }
    let change = button(ui, Rect::from_min_size(rect.right_top() + vec2(-280.0, 8.0), vec2(130.0, 26.0)), "change", "Change sound", Kind::Plain, 12.5).on_hover_text("Another instrument for this track. The notes stay");
    Popup::menu(&change).width(220.0).show(|ui| choices(app, ui, s, Some(c.id)));
    if button(ui, Rect::from_min_size(rect.right_top() + vec2(-428.0, 8.0), vec2(140.0, 26.0)), "ear", "What is it like?", Kind::Plain, 12.5).on_hover_text("Kanade tries a few notes and says what a listener would notice: whether it is in tune, wavers, comes late or is uneven").clicked() { crate::ear::listen(app, s, c.id) }
    label(&p, "To hear it, press the piano keys in the piano roll", pos2(name.right() + 20.0, rect.top() + 21.0), Align2::LEFT_CENTER, 12.0, false, t.faint, (rect.right() - 450.0 - name.right()).max(1.0));
    match &**sound {
        Instrument::Synth(x) => synth(app, ui, main, c, x, s),
        Instrument::Patch(x) => patch(app, ui, main, c, x, s),
        Instrument::Sampler { zones, envelope } => sampler(app, ui, main, c, zones, envelope, s),
        Instrument::SoundFont { path, bank, program } => font(app, ui, main, c, (path, *bank, *program), s),
        Instrument::Plugin(x) => {
            plate(&p, main, 9.0, t.raised, lift(t.raised, -5), Some(lift(t.line, -4)));
            mixer::plugin_panel(app, ui, main, c.id, &x.name, true, s);
        }
    }
}

/// One recording of a track up close: its shape, how it is played, and effects of its own.
fn recordings(app: &mut App, ui: &mut Ui, r: Rect, track: &Track, s: &Shown) {
    let t = th();
    let color = col(track.color);
    let piece = app.view(s).piece.and_then(|c| s.p.clip(c).ok()).filter(|c| c.track == track.id);
    let Some(c) = piece else {
        let g = group(ui, r, "RECORDINGS");
        label(ui.painter(), "Drag sounds from the browser onto this track, or press the red button above to record", g.center() - vec2(0.0, 16.0), Align2::CENTER_CENTER, 13.0, false, t.dim, g.width());
        if button(ui, Rect::from_center_size(g.center() + vec2(0.0, 18.0), vec2(170.0, 30.0)), "place", "Choose a sound file...", Kind::Accent, 12.5).clicked() { timeline::ask_recording(app, track.id, 0.0) }
        return;
    };
    let Content::Audio { path, seconds, gain_db, fade_in, fade_out, semitones, reverse, .. } = &c.content else { return };
    let wide = (r.width() * 0.42).clamp(330.0, 520.0);
    let (a, b) = r.split_left_right_at_x(r.right() - wide);
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let g = group(ui, Rect::from_min_max(a.min, a.max - vec2(10.0, 0.0)), &format!("{name}  ({seconds:.1} s)"));
    let p = ui.painter().clone();

    // --- the whole file, with what is heard of it lit up
    let wave = Rect::from_min_max(g.min, pos2(g.right(), (g.bottom() - 92.0).max(g.top() + 30.0)));
    plate(&p, wave, 6.0, t.well, t.well, Some(lift(t.line, -14)));
    let speed = 2f64.powf(*semitones as f64 / 12.0);
    let begin = s.clock.seconds(c.start - c.offset);
    let part = |beat: f64| (s.clock.seconds(beat) - begin) * speed / seconds;
    let x_of = |f: f64| wave.left() + (f as f32).clamp(0.0, 1.0) * wave.width();
    let (from, to) = (part(c.start), part(c.end()));
    if let Some(peaks) = app.wave(path).filter(|k| !k.is_empty()) {
        let half = wave.height() / 2.0 - 6.0;
        for x in 0..wave.width() as usize {
            let at = |x: usize| { let i = (x as f32 / wave.width() * peaks.len() as f32) as usize; (if *reverse { peaks.len().saturating_sub(i + 1) } else { i }).min(peaks.len() - 1) };
            let (i, j) = (at(x).min(at(x + 1)), at(x).max(at(x + 1)));
            let (lo, hi) = peaks[i..=j].iter().fold((0f32, 0f32), |m, v| (m.0.min(v.0), m.1.max(v.1)));
            let f = x as f64 / wave.width() as f64;
            let ink = if f >= from && f <= to { color } else { mix(color, t.bg, 0.72) };
            p.vline(wave.left() + x as f32 + 0.5, wave.center().y - hi * half - 0.5..=wave.center().y - lo * half + 0.5, Stroke::new(1.0, ink));
        }
    }
    for f in [from, to] { p.vline(x_of(f), wave.y_range(), Stroke::new(1.5, t.text)); }
    let now = part(s.status.beat);
    if s.status.playing && now >= from && now <= to { p.vline(x_of(now), wave.y_range(), Stroke::new(1.5, Color32::from_rgb(255, 244, 232))); }
    // A click sets a mark, at which it can be cut.
    let key = ui.scope_id().with(("cut mark", c.id));
    let click = ui.interact(wave, ui.scope_id().with("wave"), Sense::click_and_drag()).on_hover_cursor(CursorIcon::Text);
    if let (true, Some(at)) = (click.clicked() || click.dragged(), click.interact_pointer_pos()) { ui.data_mut(|d| d.insert_temp(key, ((at.x - wave.left()) / wave.width()) as f64)); }
    let mark = ui.data(|d| d.get_temp::<f64>(key)).filter(|m| *m > from + 1e-4 && *m < to - 1e-4);
    match mark {
        Some(m) => {
            p.vline(x_of(m), wave.y_range(), Stroke::new(1.5, WARM));
            let q = Rect::from_min_size(pos2((x_of(m) + 6.0).min(wave.right() - 74.0), wave.top() + 6.0), vec2(68.0, 22.0));
            if button(ui, q, "cut", "Cut here", Kind::Accent, 11.5).clicked() {
                let beat = s.clock.beat(begin + m * seconds / speed);
                timeline::cut(app, s, &[c.id], beat);
            }
        }
        None => { click.on_hover_text_at_pointer("Click where you want to cut it"); }
    }

    // --- how it is played
    let (mut db, mut turn, mut fi, mut fo) = (*gain_db, *semitones, *fade_in as f32, *fade_out as f32);
    fn steps(v: f32) -> String { format!("{:+.0} semitones", v.round()) }
    fn beats(v: f32) -> String { format!("{v:.2} beats") }
    let most = c.length as f32;
    let cell = |i: f32| Rect::from_min_size(pos2(g.left() + i * 82.0, g.bottom() - 84.0), vec2(78.0, 84.0));
    let mut changed = named_knob(ui, ("piece level", c.id), cell(0.0), "Level", &mut db, &Range::new(-36.0, 12.0, 0.0, write_db), color).changed();
    changed |= named_knob(ui, ("piece pitch", c.id), cell(1.0), "Pitch", &mut turn, &Range::new(-24.0, 24.0, 0.0, steps), color).changed();
    changed |= named_knob(ui, ("piece in", c.id), cell(2.0), "Fade in", &mut fi, &Range::new(0.0, most, 0.0, beats), color).changed();
    changed |= named_knob(ui, ("piece out", c.id), cell(3.0), "Fade out", &mut fo, &Range::new(0.0, most, 0.0, beats), color).changed();
    if changed {
        app.drag(s, &format!("audio {}", c.id), "Change a recording", |p| {
            if let Content::Audio { gain_db, fade_in, fade_out, semitones, .. } = &mut p.clip_mut(c.id)?.content { (*gain_db, *semitones, *fade_in, *fade_out) = (db, turn.round(), fi.max(0.0) as f64, fo.max(0.0) as f64) }
            Ok(())
        });
    }
    let last = cell(4.0);
    if last.left() + 100.0 < g.right()
        && switch(ui, Rect::from_min_size(last.min + vec2(4.0, 28.0), vec2(96.0, 24.0)), ("reverse", c.id), "Backwards", *reverse, color).on_hover_text("Play it from its end to its beginning").clicked() { timeline::turn(app, s, &[c.id]) }
    let owner = mixer::Owner { id: c.id, name: "This piece".into(), color, effects: c.effects(), only: &[], tried: &[], gone: &[], known: true, track: None };
    mixer::effects(app, ui, b, &owner, s);
}

fn group(ui: &Ui, r: Rect, name: &str) -> Rect {
    let t = th();
    plate(ui.painter(), r, 9.0, t.raised, lift(t.raised, -5), Some(lift(t.line, -4)));
    label(ui.painter(), name, r.min + vec2(12.0, 14.0), Align2::LEFT_CENTER, 10.5, true, t.faint, r.width() - 16.0);
    Rect::from_min_max(r.min + vec2(8.0, 26.0), r.max - vec2(8.0, 6.0))
}

/// Draws the envelope as a shape above its four knobs.
fn envelope(ui: &mut Ui, r: Rect, id: &str, e: &mut Envelope, color: Color32) -> bool {
    let t = th();
    let mut changed = false;
    let knobs = Rect::from_min_max(pos2(r.left(), (r.bottom() - 84.0).max(r.top())), r.max);
    let g = Rect::from_min_max(r.min, pos2(r.right(), knobs.top() - 6.0));
    if g.height() > 24.0 {
        let p = ui.painter();
        plate(p, g, 6.0, t.well, t.well, Some(lift(t.line, -14)));
        let g = g.shrink(6.0);
        let w = |s: f32| s.max(0.0).cbrt() * g.width() * 0.17;
        let (a, d, r2) = (w(e.attack), w(e.decay), w(e.release));
        let y = |v: f32| g.bottom() - v * g.height();
        let hold = (g.width() * 0.2).min((g.width() - a - d - r2).max(0.0));
        let points = [(0.0, 0.0), (a, 1.0), (a + d, e.sustain), (a + d + hold, e.sustain), (a + d + hold + r2, 0.0)].map(|(x, v)| pos2(g.left() + x.min(g.width()), y(v)));
        let mut m = Mesh::default();
        for (i, q) in points.iter().enumerate() {
            // Shaded by height alone, so the triangles do not show.
            m.colored_vertex(*q, alpha(color, 16 + ((g.bottom() - q.y) / g.height() * 74.0) as u8));
            m.colored_vertex(pos2(q.x, g.bottom()), alpha(color, 16));
            if i > 0 { let n = i as u32 * 2; m.add_triangle(n - 2, n - 1, n); m.add_triangle(n - 1, n + 1, n); }
        }
        p.add(Shape::mesh(m));
        p.line(points.to_vec(), Stroke::new(1.8, color));
    }
    let time = |start| Range::log(0.0, 10.0, start, write_seconds);
    let w = r.width() / 4.0;
    for (i, (name, v, range)) in [("Attack", &mut e.attack, time(0.005)), ("Decay", &mut e.decay, time(0.3)), ("Sustain", &mut e.sustain, Range::new(0.0, 1.0, 0.75, write_part)), ("Release", &mut e.release, time(0.25))].into_iter().enumerate() {
        changed |= named_knob(ui, (id, i), Rect::from_min_size(knobs.min + vec2(i as f32 * w, 0.0), vec2(w, 84.0)), name, v, &range, color).changed();
    }
    changed
}

fn synth(app: &mut App, ui: &mut Ui, r: Rect, c: &Track, now: &Synth, s: &Shown) {
    fn cents(v: f32) -> String { format!("{v:.0} cents") }
    fn steps(v: f32) -> String { format!("{v:+.1} st") }
    fn octaves(v: f32) -> String { format!("{v:+.1} oct") }
    fn count(v: f32) -> String { format!("{:.0}", v.round()) }
    let t = th();
    let color = col(c.color);
    let mut x = now.clone();
    let mut changed = false;
    let w = (r.width() - 20.0) / 3.0;
    let part = |i: f32| Rect::from_min_size(r.min + vec2(i * (w + 10.0), 0.0), vec2(w, r.height()));
    let a = group(ui, part(0.0), "WAVES");
    let across = (a.width() / 4.0).min(92.0);
    let cell = |b: Rect, i: usize, n: usize| Rect::from_min_size(b.min + vec2((i % n) as f32 * across, (i / n) as f32 * 88.0), vec2(across - 2.0, 84.0));
    let waves = [Wave::Sine, Wave::Triangle, Wave::Saw, Wave::Square];
    for (row, wave) in [&mut x.wave, &mut x.second_wave].into_iter().enumerate() {
        for (i, k) in waves.into_iter().enumerate() {
            let q = Rect::from_min_size(a.min + vec2(i as f32 * 38.0 + row as f32 * (a.width() / 2.0).max(158.0).min(a.width() - 150.0), 0.0), vec2(34.0, 24.0));
            let on = *wave == k;
            let b = ui.interact(q, ui.scope_id().with(("wave", row, i)), Sense::click()).on_hover_text(format!("{k:?}, {} wave", if row == 0 { "first" } else { "second" }));
            plate(ui.painter(), q, 5.0, if on { mix(color, t.bg, 0.62) } else { t.well }, if on { mix(color, t.bg, 0.68) } else { t.well }, Some(if on { color } else { lift(t.line, if b.hovered() { 14 } else { -10 }) }));
            let g = q.shrink2(vec2(7.0, 7.0));
            let points: Vec<Pos2> = (0..=24).map(|j| {
                let f = j as f32 / 24.0;
                let v = match k { Wave::Sine => (f * std::f32::consts::TAU).sin(), Wave::Triangle => 1.0 - 4.0 * ((f + 0.25).fract() - 0.5).abs(), Wave::Saw => 1.0 - 2.0 * f, Wave::Square => if f < 0.5 { 1.0 } else { -1.0 } };
                pos2(g.left() + f * g.width(), g.center().y - v * g.height() / 2.0)
            }).collect();
            ui.painter().line(points, Stroke::new(1.5, if on { t.text } else { t.dim }));
            if b.clicked() { *wave = k; changed = true; }
        }
    }
    let b = Rect::from_min_max(a.min + vec2(0.0, 34.0), a.max);
    let mut voices = x.voices as f32;
    for (i, (name, v, range)) in [
        ("Blend", &mut x.blend, Range::new(0.0, 1.0, 0.25, write_part)),
        ("2nd pitch", &mut x.second_pitch, Range::new(-24.0, 24.0, 0.0, steps)),
        ("Voices", &mut voices, Range::new(1.0, 8.0, 3.0, count)),
        ("Spread", &mut x.detune, Range::new(0.0, 100.0, 14.0, cents)),
        ("Noise", &mut x.noise, Range::new(0.0, 1.0, 0.0, write_part)),
        ("Glide", &mut x.glide, Range::log(0.0, 2.0, 0.0, write_seconds)),
    ].into_iter().enumerate() {
        changed |= named_knob(ui, ("osc", i), cell(b, i, 4), name, v, &range, color).changed();
    }
    x.voices = voices.round() as u8;
    let f = group(ui, part(1.0), "FILTER");
    for (i, (name, v, range)) in [("Cutoff", &mut x.cutoff_hz, Range::log(30.0, 20000.0, 1800.0, write_hz)), ("Resonance", &mut x.resonance, Range::new(0.0, 1.0, 0.15, write_part)), ("Movement", &mut x.filter_octaves, Range::new(-6.0, 6.0, 1.5, octaves))].into_iter().enumerate() {
        changed |= named_knob(ui, ("filter", i), cell(f, i, 4), name, v, &range, color).changed();
    }
    changed |= envelope(ui, Rect::from_min_max(f.min + vec2(0.0, 90.0), f.max), "filter env", &mut x.filter, color);
    let l = group(ui, part(2.0), "LOUDNESS");
    changed |= envelope(ui, l, "amp env", &mut x.amp, color);
    if changed { app.drag(s, &format!("sound {}", c.id), &format!("Change the sound of {}", c.name), |p| { *p.sound_mut(c.id)? = Instrument::Synth(x); Ok(()) }); }
}

fn sampler(app: &mut App, ui: &mut Ui, r: Rect, c: &Track, zones: &[Zone], env: &Envelope, s: &Shown) {
    let t = th();
    let color = col(c.color);
    let (a, b) = r.split_left_right_at_x(r.right() - 330.0);
    let g = group(ui, Rect::from_min_max(a.min, a.max - vec2(10.0, 0.0)), &format!("{} RECORDINGS", zones.len()));
    let p = ui.painter().clone();
    let g = g.shrink2(vec2(4.0, 2.0));
    let keys = Rect::from_min_max(pos2(g.left(), g.bottom() - 26.0), g.max);
    let map = Rect::from_min_max(g.min, pos2(g.right(), keys.top() - 2.0));
    plate(&p, map, 4.0, t.well, t.well, None);
    let x = |k: f32| g.left() + (k - 12.0) / 108.0 * g.width();
    let y = |v: f32| map.bottom() - v / 128.0 * map.height();
    let hover = ui.input(|i| i.pointer.hover_pos()).filter(|h| map.contains(*h) || keys.contains(*h));
    let mut shown = None;
    for z in zones {
        let q = Rect::from_min_max(pos2(x(z.low_key as f32), y(z.high_velocity as f32 + 1.0)), pos2(x(z.high_key as f32 + 1.0), y(z.low_velocity as f32))).intersect(map).shrink(0.5);
        let on = hover.is_some_and(|h| q.contains(h));
        if on { shown = Some(z) }
        p.rect(q, 2.0, mix(color, t.bg, if on { 0.35 } else { 0.68 }), Stroke::new(1.0, mix(color, t.bg, 0.4)), StrokeKind::Inside);
    }
    let click = ui.interact(map.union(keys), ui.scope_id().with("map"), Sense::click_and_drag());
    let held = if click.is_pointer_button_down_on() { hover.map(|h| ((h.x - g.left()) / g.width() * 108.0 + 12.0) as u8) } else { None };
    for k in 12..120u8 {
        let q = Rect::from_min_max(pos2(x(k as f32), keys.top()), pos2(x(k as f32 + 1.0) - 0.6, keys.bottom()));
        let dark = matches!(k % 12, 1 | 3 | 6 | 8 | 10);
        p.rect_filled(q, 0.0, if held == Some(k) { color } else if dark { Color32::from_rgb(38, 37, 40) } else { Color32::from_rgb(206, 203, 198) });
    }
    // Names stand above the map, where no key covers them.
    for k in (12..120u8).step_by(12) {
        p.vline(x(k as f32), map.y_range(), Stroke::new(1.0, alpha(t.text, 22)));
        label(&p, note_name(k, false), pos2(x(k as f32) + 4.0, map.top() + 8.0), Align2::LEFT_CENTER, 9.0, false, alpha(t.text, 150), 30.0);
    }
    let mem = ui.scope_id().with("held");
    let before: Option<u8> = ui.data(|d| d.get_temp::<Option<u8>>(mem)).flatten();
    if before != held {
        if let Some(k) = before { s.live.key(c.id, k, None) }
        if let Some(k) = held { s.live.key(c.id, k, Some(0.8)) }
        ui.data_mut(|d| d.insert_temp(mem, held));
    }
    if let Some(z) = shown {
        click.on_hover_text_at_pointer(format!("{}\nrecorded at {}", z.path.file_name().unwrap_or_default().to_string_lossy(), note_name(z.root as u8, false)));
    }
    let l = group(ui, b, "LOUDNESS");
    let mut e = *env;
    if envelope(ui, l, "sampler env", &mut e, color) {
        app.drag(s, &format!("sound {}", c.id), &format!("Change the sound of {}", c.name), |p| {
            if let Instrument::Sampler { envelope, .. } = p.sound_mut(c.id)? { *envelope = e }
            Ok(())
        });
    }
}

/// A sound made of small parts: its knobs, and what it is made of.
fn patch(app: &mut App, ui: &mut Ui, r: Rect, c: &Track, now: &kanade_core::Patch, s: &Shown) {
    let t = th();
    let (a, b) = r.split_left_right_at_x(r.left() + r.width() * 0.6);
    let g = group(ui, a.with_max_x(a.right() - 5.0), &now.name);
    let mut x = now.clone();
    let mut changed = false;
    let across = ((g.width() / 92.0) as usize).max(1);
    for (i, (name, value, range)) in mixer::patch_knobs(&mut x).into_iter().enumerate() {
        let cell = Rect::from_min_size(g.min + vec2((i % across) as f32 * 92.0, (i / across) as f32 * 88.0), vec2(90.0, 84.0));
        if cell.bottom() > g.bottom() + 8.0 { break }
        changed |= named_knob(ui, ("patch", c.id, i), cell, name, value, &range, col(c.color)).changed();
    }
    if now.knobs.is_empty() { label(ui.painter(), "It has no knobs", g.center(), Align2::CENTER_CENTER, 12.5, false, t.dim, g.width()); }
    if changed { app.drag(s, &format!("sound {}", c.id), &format!("Change the sound of {}", c.name), |p| { *p.sound_mut(c.id)? = Instrument::Patch(x); Ok(()) }); }
    let g = group(ui, b.with_min_x(b.left() + 5.0), "MADE OF");
    ui.scope_builder(UiBuilder::new().max_rect(g), |ui| {
        if ui.button("Open the sound editor").on_hover_text("Shows its nodes and wires (F4)").clicked() { crate::nodes::open(app, s, c.id) }
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| for q in &now.parts {
            let v = serde_json::to_value(&q.kind).unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&q.name).size(12.0).family(bold()));
                ui.label(RichText::new(v["part"].as_str().unwrap_or("")).size(12.0).color(t.dim));
            });
        });
    });
}

fn font(app: &mut App, ui: &mut Ui, r: Rect, c: &Track, (path, bank, program): (&PathBuf, u8, u8), s: &Shown) {
    let t = th();
    let g = group(ui, r, &path.file_name().unwrap_or_default().to_string_lossy());
    app.browser.read_font(path);
    let Some(list) = app.browser.font(path) else {
        label(ui.painter(), "Reading...", g.center(), Align2::CENTER_CENTER, 13.0, false, t.dim, g.width());
        return;
    };
    let id = ui.scope_id().with("font search");
    let mut find: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    ui.scope_builder(UiBuilder::new().max_rect(g), |ui| {
        if ui.add(TextEdit::singleline(&mut find).hint_text("Search sounds").desired_width(220.0)).changed() { ui.data_mut(|d| d.insert_temp(id, find.clone())); }
        let words: Vec<String> = find.to_lowercase().split_whitespace().map(str::to_owned).collect();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for (b, n, name) in list.iter().filter(|x| words.iter().all(|w| x.2.to_lowercase().contains(w))) {
                let on = *b == bank as i32 && *n == program as i32;
                if ui.add_sized([172.0, 24.0], Button::selectable(on, name).truncate()).on_hover_text(format!("{b}:{n}")).clicked() {
                    let (b, n) = (*b as u8, *n as u8);
                    app.edit(s, &format!("Choose {name}"), |p| {
                        *p.sound_mut(c.id)? = Instrument::SoundFont { path: path.clone(), bank: b, program: n };
                        Ok(())
                    });
                }
            }
        }));
    });
}
