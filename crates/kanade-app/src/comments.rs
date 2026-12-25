//! Remarks about places in the song, for people and assistants to answer.

use eframe::egui::*;
use kanade_core::theory::note_name;
use kanade_core::{Author, Comment, Id, Project, Spot};

use crate::app::{App, Shown, Tab};
use crate::look::*;

/// A comment that is being written.
pub struct Draft {
    spot: Spot,
    text: String,
    /// The text field has not been drawn yet.
    fresh: bool,
}

/// Opens the panel with a new comment on a place.
pub fn start_with(app: &mut App, s: &Shown, spot: Spot, text: &str) {
    app.view(s).draft = Some(Draft { spot, text: text.into(), fresh: true });
    app.view(s).tab = Some(Tab::Comments);
}
pub fn start(app: &mut App, s: &Shown, spot: Spot) {
    let v = app.view(s);
    let text = v.draft.take().map(|d| d.text).unwrap_or_default();
    (v.draft, v.tab) = (Some(Draft { spot, text, fresh: true }), Some(Tab::Comments));
}

/// Where it is, in words a person uses.
fn place(p: &Project, x: &Spot) -> String {
    let bar = p.beats_per_bar as f64;
    let (a, b) = ((x.from / bar + 1e-6).floor() as u32 + 1, (x.to / bar - 1e-6).floor().max(0.0) as u32 + 1);
    let bars = if a >= b { format!("bar {a}") } else { format!("bars {a} to {b}") };
    let flats = p.key.is_some_and(|k| k.flats());
    let keys = x.keys.map_or(String::new(), |(a, b)| if a == b { format!(", {}", note_name(a, flats)) } else { format!(", {} to {}", note_name(a, flats), note_name(b, flats)) });
    let mut names: Vec<&str> = x.tracks.iter().filter_map(|t| p.track(*t).ok()).map(|t| t.name.as_str()).collect();
    if let Some(q) = x.pattern.and_then(|q| p.pattern(q).ok()) { names = vec![&q.name] }
    let more = names.len().saturating_sub(3);
    names.truncate(3);
    format!("{}{}, {bars}{keys}", if names.is_empty() { "Whole song".into() } else { names.join(", ") }, if more > 0 { format!(" and {more} more") } else { String::new() })
}

pub fn ago(at: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    match now.saturating_sub(at) {
        0..60 => "now".into(),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s @ 3600..86400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

fn thread(ui: &mut Ui, c: &Comment) {
    let t = th();
    for r in &c.thread {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(r.agent.as_deref().unwrap_or("You")).family(bold()).size(12.0).color(if r.agent.is_some() { GOOD } else { t.accent }));
            ui.label(RichText::new(ago(r.at)).size(10.5).color(t.faint));
        });
        ui.add(Label::new(RichText::new(&r.text).size(12.5).color(t.text)).wrap());
    }
}

/// A small mark on the song. Shows the thread while the mouse is on it, and opens it with a click.
/// `taken` holds the marks drawn before, so that none covers another. Says whether the mouse is on it.
pub fn mark(app: &mut App, ui: &Ui, p: &Painter, mut at: Pos2, c: &Comment, taken: &mut Vec<Pos2>, s: &Shown) -> bool {
    while taken.iter().any(|q| (q.x - at.x).abs() < 17.0 && (q.y - at.y).abs() < 14.0) { at.x += 18.0 }
    taken.push(at);
    let r = Rect::from_center_size(at, vec2(16.0, 12.0));
    if !p.clip_rect().intersects(r) { return false }
    let x = ui.interact(r.expand(2.0).intersect(p.clip_rect()), ui.scope_id().with(("comment", c.id)), Sense::click());
    // Green once an assistant has said the last word.
    let color = if c.thread.last().is_some_and(|r| r.agent.is_some()) { GOOD } else { th().accent };
    let color = if x.hovered() || app.view(s).thread == Some(c.id) { lift(color, 30) } else { color };
    shadow(p, r, 4.0, 5, 1, 120);
    triangle(p, [r.left_bottom() + vec2(3.0, -1.0), r.left_bottom() + vec2(8.0, -1.0), r.left_bottom() + vec2(3.0, 4.0)], color);
    flat(p, r, 4.0, color);
    for i in 0..3 { dot(p, r.center() + vec2(i as f32 * 4.0 - 4.0, 0.0), 1.1, Color32::from_rgb(20, 17, 17)) }
    if x.clicked() { open(app, s, c.id) }
    let on = x.hovered();
    x.on_hover_ui(|ui| {
        ui.set_max_width(280.0);
        ui.label(RichText::new(place(&s.p, &c.spot)).size(11.0).color(th().dim));
        thread(ui, c);
        ui.label(RichText::new("Click to answer").size(10.5).color(th().faint));
    });
    on
}

pub fn open(app: &mut App, s: &Shown, id: Id) {
    let v = app.view(s);
    (v.thread, v.tab, v.find_thread) = (Some(id), Some(Tab::Comments), true);
    v.answer.clear();
}

/// Brings the place a comment is about into view.
pub fn go(app: &mut App, s: &Shown, x: &Spot) {
    if let Some(q) = x.pattern {
        if let Some(t) = s.p.clips.iter().find(|c| c.pattern() == Some(q)).map(|c| c.track) { app.choose(s, t) }
        let v = app.view(s);
        (v.pattern, v.tab, v.roll.fitted) = (Some(q), Some(Tab::Roll), false);
        return;
    }
    if let Some(t) = x.tracks.first() { app.choose(s, *t) }
    let v = app.view(s);
    v.left = (x.from - 4.0).max(0.0);
    v.area = Some((x.from, x.to, x.tracks.clone()));
    v.tab = Some(Tab::Playlist);
}

pub fn show(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown) {
    let t = th();
    ui.painter().rect_filled(r, 0.0, t.panel);
    let mut inner = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 6.0))).id_salt("comments"));
    ScrollArea::vertical().auto_shrink(false).show(&mut inner, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let card = |on: bool| Frame::new().fill(if on { lift(t.raised, 8) } else { t.raised }).stroke(Stroke::new(1.0, if on { mix(t.accent, t.bg, 0.4) } else { t.line })).corner_radius(8).inner_margin(10);
        let send = |ui: &Ui, e: &Response| e.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
        let strong = |text: &str| Button::new(RichText::new(text).color(t.on_accent).family(bold())).fill(t.accent);

        // --- a new one
        if let Some(mut d) = app.view(s).draft.take() {
            let (mut add, mut drop) = (false, false);
            card(true).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(place(&s.p, &d.spot)).size(12.0).color(t.dim));
                let e = ui.add(TextEdit::multiline(&mut d.text).hint_text("What should change here?").desired_rows(2).desired_width(f32::INFINITY).return_key(KeyboardShortcut::new(Modifiers::NONE, Key::Enter)));
                if std::mem::take(&mut d.fresh) { e.request_focus() }
                add |= send(ui, &e);
                ui.horizontal(|ui| {
                    add |= ui.add(strong("Comment")).on_hover_text("Ctrl+Enter").clicked();
                    drop = ui.button("Cancel").clicked();
                });
            });
            if add && !d.text.trim().is_empty() {
                let (spot, text) = (d.spot.clone(), d.text.clone());
                if let Some(id) = app.edit(s, "Comment", |p| { let id = p.add_comment(spot)?; p.answer(id, &Author::User, &text)?; Ok(id) }) {
                    app.view(s).thread = Some(id);
                } else {
                    app.view(s).draft = Some(d);
                }
            } else if !drop {
                app.view(s).draft = Some(d);
            }
        } else if ui.add(Button::new("+ About the whole song").truncate()).clicked() {
            start(app, s, Spot { tracks: vec![], pattern: None, from: 0.0, to: s.p.end().max(s.p.beats_per_bar as f64), keys: None });
        }

        // --- those that are there
        let (done, all) = (s.p.comments.iter().filter(|c| c.done).count(), app.view(s).all_threads);
        let mut list: Vec<&Comment> = s.p.comments.iter().filter(|c| all || !c.done).collect();
        list.sort_by(|a, b| a.done.cmp(&b.done).then(a.spot.from.total_cmp(&b.spot.from)));
        if list.is_empty() && app.view(s).draft.is_none() {
            ui.add_space(6.0);
            ui.add(Label::new(RichText::new("Shift+drag over a part of a track to choose it, then press Comment. In the piano roll, choose notes and press Comment.\n\nYour assistant can read and answer comments. Tell it: \"Look at my comments in Kanade.\"").color(t.dim).size(12.0)).wrap());
        }
        for c in list {
            let chosen = app.view(s).thread == Some(c.id);
            let x = card(chosen).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let title = RichText::new(format!("{}{}", if c.done { "Done: " } else { "" }, place(&s.p, &c.spot))).size(11.5).color(t.dim);
                if ui.add(Label::new(title).truncate().sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Go there").clicked() { go(app, s, &c.spot) }
                thread(ui, c);
                let mut answer = false;
                if chosen {
                    let mut text = std::mem::take(&mut app.view(s).answer);
                    let e = ui.add(TextEdit::multiline(&mut text).hint_text("Answer").desired_rows(1).desired_width(f32::INFINITY));
                    answer = send(ui, &e);
                    app.view(s).answer = text;
                }
                ui.horizontal_wrapped(|ui| {
                    if !chosen && ui.small_button("Answer").clicked() { let v = app.view(s); v.thread = Some(c.id); v.answer.clear(); }
                    if chosen { answer |= ui.add(strong("Answer").small()).on_hover_text("Ctrl+Enter").clicked() }
                    if ui.small_button(if c.done { "Open again" } else { "Done" }).clicked() { app.edit(s, if c.done { "Open a comment again" } else { "Mark a comment as done" }, |p| { let x = p.comment_mut(c.id)?; x.done = !x.done; Ok(()) }); }
                    if ui.small_button("Remove").clicked() { app.edit(s, "Remove a comment", |p| { p.comments.retain(|x| x.id != c.id); Ok(()) }); }
                });
                let text = app.view(s).answer.clone();
                if answer && !text.trim().is_empty() && app.edit(s, "Answer a comment", |p| p.answer(c.id, &Author::User, &text)).is_some() { app.view(s).answer.clear() }
            });
            if chosen && std::mem::take(&mut app.view(s).find_thread) { x.response.scroll_to_me(Some(Align::Center)) }
        }
        if done > 0 { ui.checkbox(&mut app.view(s).all_threads, format!("Show the {done} that are done")); }
        ui.add_space(12.0);
    });
}
