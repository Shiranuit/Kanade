//! The list of instruments, and the sound of the chosen one.

use std::path::{Path, PathBuf};

use eframe::egui::*;
use kanade_core::theory::note_name;
use kanade_core::{Channel, Clip, Content, Envelope, Id, Instrument, PluginRef, Project, Result, Synth, Wave, Zone};
use kanade_studio::mapping;

use crate::files::FileDialog;
use crate::app::{App, Gift, Shown, Tab};
use crate::dialogs::Rename;
use crate::look::*;
use crate::mixer;

/// Width of the list.
pub const LIST: f32 = 202.0;
const LINE: f32 = 34.0;

pub fn list(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown) {
    let t = th();
    let mut ui = ui.new_child(UiBuilder::new().max_rect(r).id_salt("list"));
    let area = r.shrink2(vec2(0.0, 2.0));
    ui.set_clip_rect(area);
    let p = ui.painter().clone();
    let whole = (s.p.channels.len() as f32 + 1.0) * LINE;
    let v = app.view(s);
    if ui.rect_contains_pointer(area) { v.list_top -= ui.input(|i| i.smooth_scroll_delta().y) }
    v.list_top = v.list_top.clamp(0.0, (whole - area.height()).max(0.0));
    let (top, now, pattern) = (v.list_top, v.channel, v.pattern);
    if !s.p.channels.iter().any(|c| Some(c.id) == now) { v.channel = s.p.channels.first().map(|c| c.id) }
    let used = pattern.and_then(|q| s.p.pattern(q).ok()).cloned();
    for (i, c) in s.p.channels.iter().enumerate() {
        let q = Rect::from_min_size(pos2(r.left() + 10.0, area.top() + i as f32 * LINE - top), vec2(r.width() - 16.0, LINE - 4.0));
        if !q.intersects(area) { continue; }
        let x = ui.interact(q, ui.scope_id().with(("channel", c.id)), Sense::click_and_drag());
        x.dnd_set_drag_payload(Gift::Instrument(c.id, c.name.clone()));
        let color = col(c.color);
        if now == Some(c.id) { plate(&p, q, 6.0, mix(color, t.bg, 0.72), mix(color, t.bg, 0.77), Some(mix(color, t.bg, 0.5))) } else if x.hovered() { flat(&p, q, 6.0, lift(t.panel, 10)) }
        flat(&p, Rect::from_center_size(q.left_center() + vec2(12.0, 0.0), Vec2::splat(8.0)), 2.5, color);
        let plays = used.as_ref().is_some_and(|q| q.notes.iter().any(|n| n.channel == c.id));
        label(&p, &c.name, q.left_center() + vec2(24.0, 0.0), Align2::LEFT_CENTER, 12.5, now == Some(c.id), if c.mute { t.faint } else if plays || now == Some(c.id) { t.text } else { t.dim }, q.width() - 82.0);
        let at = pos2(q.right() - 50.0, q.center().y - 8.5);
        if switch(&ui, Rect::from_min_size(at, vec2(21.0, 17.0)), ("m", c.id), "M", c.mute, t.accent).clicked() { app.edit(s, "Mute an instrument", |p| { let x = p.channel_mut(c.id)?; x.mute = !x.mute; Ok(()) }); }
        if switch(&ui, Rect::from_min_size(at + vec2(24.0, 0.0), vec2(21.0, 17.0)), ("s", c.id), "S", c.solo, WARM).clicked() { app.edit(s, "Solo an instrument", |p| { let x = p.channel_mut(c.id)?; x.solo = !x.solo; Ok(()) }); }
        if x.clicked() { choose(app, s, c.id) }
        if x.double_clicked() { app.view(s).tab = Some(Tab::Sound) }
        x.context_menu(|ui| {
            if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Channel(c.id, c.name.clone())); ui.close(); }
            if ui.button("Show in the mixer").clicked() { let v = app.view(s); (v.strip, v.tab) = (c.output, Some(Tab::Mixer)); ui.close(); }
            if ui.button("Remove with its notes").clicked() { app.edit(s, "Remove an instrument", |p| p.remove_channel(c.id)); ui.close(); }
        });
    }
    let q = Rect::from_min_size(pos2(r.left() + 10.0, area.top() + s.p.channels.len() as f32 * LINE - top), vec2(r.width() - 16.0, LINE - 6.0));
    let plus = button(&ui, q, "add", "+ Instrument", Kind::Ghost, 12.0);
    Popup::menu(&plus).width(200.0).show(|ui| add_menu(app, ui, s));
    p.vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, lift(t.bg, -6)));
}

fn choose(app: &mut App, s: &Shown, id: Id) {
    let v = app.view(s);
    if v.channel != Some(id) { (v.channel, v.roll.fitted) = (Some(id), false) }
}

/// Gives an instrument a place in the song: an empty part on track number `row`, or on a free one.
fn put(p: &mut Project, id: Id, row: Option<usize>, start: f64) -> Result<(Id, Id)> {
    let (name, color) = { let c = p.channel(id)?; (c.name.clone(), c.color) };
    let free = |p: &Project, t: Id| !p.clips.iter().any(|c| c.track == t);
    let found = match row {
        Some(i) => p.tracks.get(i).map(|t| t.id),
        None => p.tracks.iter().map(|t| t.id).find(|t| free(p, *t)),
    };
    let track = found.unwrap_or_else(|| p.add_track(&name));
    if free(p, track) {
        let t = p.track_mut(track)?;
        (t.name, t.color) = (name.clone(), color);
    }
    let same = p.patterns.iter().filter(|q| q.name.starts_with(&name)).count();
    let length = p.beats_per_bar as f64 * 4.0;
    let pattern = p.add_pattern(&if same == 0 { name } else { format!("{name} {}", same + 1) }, length);
    Ok((pattern, p.add_clip(track, start, length, Content::Pattern { pattern })?))
}

fn begin(app: &mut App, s: &Shown, id: Id, (pattern, clip): (Id, Id), tab: Tab) {
    let v = app.view(s);
    (v.channel, v.pattern, v.clips, v.tab, v.roll.fitted) = (Some(id), Some(pattern), [clip].into(), Some(tab), false);
}

/// Adds an instrument, ready to be written for.
pub fn add(app: &mut App, s: &Shown, name: &str, instrument: Instrument) {
    let made = app.edit(s, &format!("Add {name}"), |p| {
        let id = p.add_channel(name, instrument);
        Ok((id, put(p, id, None, 0.0)?))
    });
    if let Some((id, place)) = made { begin(app, s, id, place, Tab::Sound) }
}

/// Something that plays notes was dropped on a track, perhaps onto a clip.
pub fn take(app: &mut App, s: &Shown, gift: Gift, row: usize, start: f64, onto: Option<Id>) {
    let onto = onto.and_then(|c| s.p.clip(c).ok()).and_then(|c| match c.content { Content::Pattern { pattern } => Some((pattern, c.id)), _ => None });
    let (id, name, new) = match gift {
        Gift::Instrument(id, name) => (Some(id), name, None),
        Gift::New(name, i) => (None, name, Some(i)),
        Gift::Folder(f) => match recorded(&f) {
            Ok((name, i)) => (None, name, Some(i)),
            Err(e) => return app.toast(e.0, true),
        },
        _ => return,
    };
    // A new sound is chosen first; one that is there already can be written for at once.
    let tab = if matches!(new, Some(Instrument::Plugin(_) | Instrument::SoundFont { .. })) { Tab::Sound } else { Tab::Roll };
    let made = app.edit(s, &format!("Place {name}"), |p| {
        let id = match (id, new) { (Some(i), _) => i, (None, Some(i)) => p.add_channel(&name, i), _ => return kanade_core::fail("") };
        Ok((id, match onto { Some(x) => x, None => put(p, id, Some(row), start)? }))
    });
    if let Some((id, place)) = made { begin(app, s, id, place, tab) }
}

/// Goes to the notes of an instrument, making a place for them when there is none.
fn write_notes(app: &mut App, s: &Shown, c: &Channel) {
    let holds = |x: &&kanade_core::Clip| match x.content {
        Content::Pattern { pattern } => s.p.pattern(pattern).is_ok_and(|q| if q.notes.is_empty() { s.p.track(x.track).is_ok_and(|t| t.name == c.name) } else { q.notes.iter().any(|n| n.channel == c.id) }),
        _ => false,
    };
    let place = match s.p.clips.iter().find(holds) {
        Some(Clip { id, content: Content::Pattern { pattern }, .. }) => Some((*pattern, *id)),
        _ => app.edit(s, &format!("Place {}", c.name), |p| put(p, c.id, None, 0.0)),
    };
    if let Some(x) = place { begin(app, s, c.id, x, Tab::Roll) }
}

fn add_menu(app: &mut App, ui: &mut Ui, s: &Shown) {
    if ui.button("Kanade synth").clicked() { add(app, s, "Synth", Instrument::Synth(Synth::default())) }
    if ui.button("SoundFont...").clicked() {
        app.work("Choosing", || FileDialog::new().add_filter("SoundFont", &["sf2"]).pick_file().ok_or(kanade_core::Error(String::new())), |app, f| if let Some(s) = app.shown() { add_font(app, &s, f) });
    }
    if ui.button("Folder of recorded notes...").on_hover_text("Files with notes in their names, such as Koto_D4.wav").clicked() {
        app.work("Choosing", || FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), |app, f| if let Some(s) = app.shown() { add_folder(app, &s, f) });
    }
    if ui.button("Drum sounds...").on_hover_text("Each file gets its own key, from C2 up").clicked() {
        app.work("Choosing", || FileDialog::new().add_filter("Sound", &mapping::ENDINGS).pick_files().ok_or(kanade_core::Error(String::new())), |app, f| if let Some(s) = app.shown() {
            add(app, &s, "Drums", Instrument::Sampler { zones: mapping::drums(&f, 36), envelope: Envelope::default() });
        });
    }
    ui.menu_button("Plugins", |ui| ScrollArea::vertical().max_height(420.0).show(ui, |ui| for x in app.browser.plugins().iter().filter(|x| x.instrument != Some(false)) {
        if ui.button(&x.name).clicked() { add(app, s, &x.name, plugin(&x.name, &x.path)) }
    }));
}

pub fn plugin_ref(name: &str, path: &Path) -> PluginRef {
    PluginRef { path: path.to_owned(), class: String::new(), name: name.to_owned(), state: Default::default() }
}
pub fn plugin(name: &str, path: &Path) -> Instrument {
    Instrument::Plugin(plugin_ref(name, path))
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
    let zones = mapping::from_folder(folder, 0)?;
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

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown) {
    let t = th();
    ui.painter().rect_filled(rect, 0.0, t.panel);
    let body = Rect::from_min_max(rect.min + vec2(0.0, 42.0), rect.max);
    let (side, body) = body.split_left_right_at_x(body.left() + LIST);
    list(app, ui, side, s);
    let Some(c) = app.view(s).channel.and_then(|c| s.p.channel(c).ok()).cloned() else {
        label(ui.painter(), "Add an instrument", body.center(), Align2::CENTER_CENTER, 14.0, false, t.dim, body.width());
        return;
    };
    if button(ui, Rect::from_min_size(rect.right_top() + vec2(-142.0, 8.0), vec2(130.0, 26.0)), "write", "Write notes", Kind::Accent, 12.5).on_hover_text("Open the piano roll for this instrument").clicked() { write_notes(app, s, &c) }
    label(ui.painter(), &c.name, pos2(body.left() + 12.0, rect.top() + 21.0), Align2::LEFT_CENTER, 15.0, true, t.text, 220.0);
    label(ui.painter(), "Choose how it sounds here. To hear it, press the piano keys in the piano roll", pos2(body.left() + 240.0, rect.top() + 21.0), Align2::LEFT_CENTER, 12.0, false, t.faint, (body.width() - 400.0).max(1.0));
    let body = Rect::from_min_max(body.min + vec2(12.0, 0.0), body.max - vec2(12.0, 10.0));
    let head = Rect::from_min_size(body.min, vec2(96.0, body.height()));
    let main = Rect::from_min_max(pos2(head.right() + 10.0, body.top()), body.max);
    let p = ui.painter().clone();
    let color = col(c.color);
    plate(&p, head, 9.0, t.raised, lift(t.raised, -5), Some(lift(t.line, -4)));
    let (mut db, mut pan) = (c.gain_db, c.pan);
    let cell = |i: f32| Rect::from_min_size(head.min + vec2(11.0, 10.0 + i * 92.0), vec2(74.0, 84.0));
    let a = named_knob(ui, ("level", c.id), cell(0.0), "Level", &mut db, &Range::new(-60.0, 12.0, 0.0, write_db), color).changed();
    let b = named_knob(ui, ("cpan", c.id), cell(1.0), "Pan", &mut pan, &PAN, color).changed();
    if a || b { app.drag(s, &format!("channel {}", c.id), &format!("Set the level of {}", c.name), |p| { let x = p.channel_mut(c.id)?; (x.gain_db, x.pan) = (db, pan); Ok(()) }); }
    let out = s.p.mixer_track(c.output).map_or("?", |m| m.name.as_str());
    if head.height() > 214.0 {
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(pos2(head.left() + 8.0, head.top() + 192.0), vec2(80.0, 24.0))), |ui| {
            ComboBox::from_id_salt("out").width(80.0).selected_text(out).truncate().show_ui(ui, |ui| for m in &s.p.mixer {
                if ui.selectable_label(m.id == c.output, &m.name).clicked() { app.edit(s, "Change where an instrument plays", |p| { p.channel_mut(c.id)?.output = m.id; Ok(()) }); }
            }).response.on_hover_text("Mixer track");
        });
    }
    match &*c.instrument {
        Instrument::Synth(x) => synth(app, ui, main, &c, x, s),
        Instrument::Sampler { zones, envelope } => sampler(app, ui, main, &c, zones, envelope, s),
        Instrument::SoundFont { path, bank, program } => font(app, ui, main, &c, (path, *bank, *program), s),
        Instrument::Plugin(x) => {
            plate(&p, main, 9.0, t.raised, lift(t.raised, -5), Some(lift(t.line, -4)));
            mixer::plugin_panel(app, ui, main, c.id, &x.name, true, s);
        }
    }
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

fn synth(app: &mut App, ui: &mut Ui, r: Rect, c: &Channel, now: &Synth, s: &Shown) {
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
    if changed { app.drag(s, &format!("sound {}", c.id), &format!("Change the sound of {}", c.name), |p| { p.channel_mut(c.id)?.instrument = Instrument::Synth(x).into(); Ok(()) }); }
}

fn sampler(app: &mut App, ui: &mut Ui, r: Rect, c: &Channel, zones: &[Zone], env: &Envelope, s: &Shown) {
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
            if let Instrument::Sampler { envelope, .. } = std::sync::Arc::make_mut(&mut p.channel_mut(c.id)?.instrument) { *envelope = e }
            Ok(())
        });
    }
}

fn font(app: &mut App, ui: &mut Ui, r: Rect, c: &Channel, (path, bank, program): (&PathBuf, u8, u8), s: &Shown) {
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
                        let x = p.channel_mut(c.id)?;
                        x.instrument = Instrument::SoundFont { path: path.clone(), bank: b, program: n }.into();
                        Ok(())
                    });
                }
            }
        }));
    });
}
